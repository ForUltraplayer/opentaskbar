#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(
    clippy::assigning_clones,
    clippy::bool_to_int_with_if,
    clippy::duration_suboptimal_units,
    clippy::redundant_closure_for_method_calls,
    clippy::semicolon_if_nothing_returned
)]
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::SystemTime;

use crate::poll_deadlines::{PollDue, PollSource};
use crate::*;

/// Minimum elapsed time before the same wireless device can emit another low-battery alert.
pub(crate) const WIRELESS_LOW_ALERT_COOLDOWN: Duration = Duration::from_secs(30 * 60);

/// Evaluates low-battery alerts for live wireless devices using grouped canonical IDs,
/// per-device overrides (`-1` muted, `10/20/30` threshold, `0`/absent inherits global),
/// charging suppression (`!dev.charging`), hysteresis (`threshold + 5`), and cooldown.
pub(crate) fn evaluate_wireless_low_battery_alerts(
    devices: &[telemetry::BluetoothBatteryDevice],
    ignored: &[String],
    global_threshold: u32,
    device_alerts: &std::collections::BTreeMap<String, i32>,
    notified: &mut HashMap<String, Instant>,
    now: Instant,
) -> Vec<(String, String, u32)> {
    let mut alerts = Vec::new();
    let mut seen_keys = HashSet::new();
    for dev in devices {
        if bt_is_ignored(ignored, dev) || !dev.is_live() {
            continue;
        }
        let key = opentaskbar_platform::wireless_battery::physical_key(&dev.id);
        if !seen_keys.insert(key.clone()) {
            continue;
        }
        let override_val = device_alerts
            .iter()
            .find(|(k, _)| {
                opentaskbar_platform::wireless_battery::physical_key(k) == key
                    || k.trim().eq_ignore_ascii_case(&dev.id)
            })
            .map(|(_, &v)| v);
        let effective = match override_val {
            Some(-1) => 0,
            Some(v) if v > 0 => v as u32,
            _ => global_threshold,
        };
        if effective == 0 || dev.charging {
            notified.remove(&key);
            continue;
        }
        if dev.percent <= effective {
            let cooled_down = notified.get(&key).is_none_or(|&last| {
                now.saturating_duration_since(last) >= WIRELESS_LOW_ALERT_COOLDOWN
            });
            if cooled_down {
                notified.insert(key.clone(), now);
                alerts.push((key, dev.name.clone(), dev.percent));
            }
        } else if dev.percent > effective.saturating_add(5) {
            notified.remove(&key);
        }
    }
    alerts
}

// The process GPU column is only displayed in the open Stats flyout.
pub(super) fn sample_process_gpu_if_visible(
    flyout_open: bool,
    sample: impl FnOnce() -> Option<HashMap<u32, f32>>,
) -> Option<HashMap<u32, f32>> {
    flyout_open.then(sample).flatten()
}

/// Builds the current chip spec of a widget id (see
/// [`WidgetRuntime::background_refresh`]).
pub type ChipSpecSource<'a> = dyn Fn(&str) -> WidgetChipSpec + 'a;

/// `StopwatchWidget` centisecond display: `mm:ss.cc`.
pub fn format_mm_ss_cs(total_secs: u64, centis: u32) -> String {
    format!(
        "{:02}:{:02}.{:02}",
        total_secs / 60,
        total_secs % 60,
        centis % 100
    )
}

/// The single wireless poll cadence (the same 15..=300 s range the settings validator and
/// the platform aggregator use).
pub fn wireless_poll_secs(settings: &DockSettings) -> u64 {
    setting_i64(
        settings,
        "WirelessBatteryPollSeconds",
        i64::from(settings.wireless_battery_poll_seconds),
    )
    .clamp(15, 300) as u64
}

/// Which wireless refresh the poll clock allows now, as `Some(force)`.
///
/// A pending device-change / GATT notification is served first (a forced poll
/// bypasses the aggregate reuse window) so one probe satisfies both the event
/// and the periodic fallback instead of polling twice back to back.
pub fn wireless_poll_action(
    elapsed: Option<Duration>,
    poll_secs: u64,
    event_pending: bool,
) -> Option<bool> {
    if event_pending {
        return Some(true);
    }
    elapsed
        .is_none_or(|e| e >= Duration::from_secs(poll_secs))
        .then_some(false)
}

/// Delay before the next weather attempt for one city. With a reading the refresher's
/// 30-minute cadence applies; without one the retries space out from 2 to 4 minutes, so a
/// connection that comes back unnoticed never leaves the chip empty for long.
fn weather_retry_delay(had_data: bool, misses: &mut u32) -> Duration {
    const NO_DATA_SECS: [u64; 2] = [120, 240];
    if had_data {
        *misses = 0;
        return Duration::from_secs(30 * 60);
    }
    let delay = NO_DATA_SECS[(*misses as usize).min(NO_DATA_SECS.len() - 1)];
    *misses = misses.saturating_add(1);
    Duration::from_secs(delay)
}

/// `IgnoredWirelessDevices` match by stable physical id (or legacy plain name).
pub fn bt_is_ignored(ignored: &[String], device: &BluetoothBatteryDevice) -> bool {
    ignored
        .iter()
        .any(|entry| device.matches_ignore_entry(entry))
}

pub fn notify_wireless_flyout(live_update: &Mutex<Option<flyout::LiveUpdateHandle>>) {
    if let Ok(slot) = live_update.lock()
        && let Some(handle) = slot.as_ref()
    {
        handle.notify();
    }
}

/// Atomic queue coordinating the single background wireless battery worker.
///
/// Holding `in_flight` and `pending: Option<(DockSettings, bool)>` under one mutex prevents
/// both lost-wakeup races and stale `DockSettings` clones when Listen-Only, ignore, or alias
/// settings change mid-poll.
#[derive(Default)]
pub struct WirelessRefreshQueue {
    pub in_flight: bool,
    pub pending: Option<(DockSettings, bool)>,
}

/// Releases the wireless worker's `in_flight` claim and the cache `loading` flag on panic
/// unwind.
pub struct WirelessRefreshGuard {
    pub(crate) queue: Arc<Mutex<WirelessRefreshQueue>>,
    pub(crate) cache: Arc<Mutex<telemetry::BluetoothBatteryCache>>,
    pub(crate) completed: bool,
}

impl Drop for WirelessRefreshGuard {
    fn drop(&mut self) {
        if !self.completed {
            let mut q = self
                .queue
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            q.in_flight = false;
            q.pending = None;
            drop(q);
            if let Ok(mut cache) = self.cache.lock() {
                cache.loading = false;
            }
        }
    }
}

/// Releases a boolean single-flight claim on worker exit, including panic
/// unwind, for the stats top-process
/// sweep and the SystemInfo read whose `*_loading`/`in_flight` flags would
/// otherwise wedge forever after one panic.
pub struct BoolFlightGuard {
    pub in_flight: Arc<AtomicBool>,
}

impl Drop for BoolFlightGuard {
    fn drop(&mut self) {
        self.in_flight.store(false, Ordering::Release);
    }
}

pub fn wireless_kind_to_bt(kind: wireless_battery::WirelessDeviceKind) -> BluetoothDeviceKind {
    match kind {
        wireless_battery::WirelessDeviceKind::Mouse => BluetoothDeviceKind::Mouse,
        wireless_battery::WirelessDeviceKind::Keyboard => BluetoothDeviceKind::Keyboard,
        wireless_battery::WirelessDeviceKind::Headphones => BluetoothDeviceKind::Headphones,
        wireless_battery::WirelessDeviceKind::Gamepad => BluetoothDeviceKind::Gamepad,
        wireless_battery::WirelessDeviceKind::Other => BluetoothDeviceKind::Generic,
    }
}

/// One aggregated reading -> one widget row, with level, spare level, sample time,
/// staleness and link state taken from the same sample. Unknown levels yield `None`
/// unless a live base station reports a fresh spare battery while the primary headset
/// is switched off (`!is_connected && !stale && secondary_level.is_some()`).
pub fn wireless_reading_to_row(
    reading: wireless_battery::WirelessReading,
) -> Option<BluetoothBatteryDevice> {
    let secondary_level = reading
        .secondary_level
        .map(|spare| (spare * 100.0).round().clamp(0.0, 100.0) as u8);
    let percent = match reading.level_percent_opt() {
        Some(level) => u32::from(level),
        None if !reading.is_connected && !reading.stale && secondary_level.is_some() => 0,
        None => return None,
    };
    Some(BluetoothBatteryDevice {
        kind: wireless_kind_to_bt(reading.device_kind),
        percent,
        source_label: reading.source.label().to_owned(),
        charging: reading.is_charging && reading.is_connected && !reading.stale,
        stale: reading.stale,
        connected: reading.is_connected && !reading.stale,
        sampled_at: Some(reading.sampled_at),
        secondary_level,
        id: reading.id,
        name: reading.name,
    })
}

/// Returns `true` only when the PnP fallback is permitted and needed: native
/// providers returned no visible rows, native Bluetooth did not observe candidates that were
/// merely hidden by `IgnoredWirelessDevices`, and `"bluetooth"` is not disabled.
pub fn should_run_pnp_fallback(
    settings: &DockSettings,
    rows_empty: bool,
    had_native_bluetooth: bool,
) -> bool {
    rows_empty && !had_native_bluetooth && wireless_battery::allows_bluetooth_fallback(settings)
}

/// Applies `IgnoredWirelessDevices` and `WirelessDeviceAliases` to PnP fallback rows.
pub fn filter_pnp_fallback_rows(
    settings: &DockSettings,
    rows: Vec<BluetoothBatteryDevice>,
) -> Vec<BluetoothBatteryDevice> {
    let ignored = setting_string_list(settings, "IgnoredWirelessDevices");
    let agg_settings = wireless_battery::AggregatorSettings::from(settings);
    rows.into_iter()
        .filter(|d| {
            !bt_is_ignored(&ignored, d) && !agg_settings.is_ignored_id_or_name(&d.id, &d.name)
        })
        .map(|mut d| {
            d.name = agg_settings.display_name_id_or_name(&d.id, &d.name);
            d
        })
        .collect()
}

/// Whole wheel detents (`120` units each) in `remainder + delta`; the rest is carried over,
/// and a direction reversal drops it.
pub(crate) fn wheel_detents(remainder: &mut i32, delta: i32) -> i32 {
    if remainder.signum() * delta.signum() < 0 {
        *remainder = 0;
    }
    let total = remainder.saturating_add(delta);
    *remainder = total % 120;
    total / 120
}

/// Rows shown from one native pass: only devices verified as connected now, so a mouse
/// switched to its cable or a headset turned off disappears instead of lingering as
/// last-known. Also reports whether the pass found no device at all, which (unlike a pass
/// with only disconnected devices) may still warrant the PnP fallback.
pub fn connected_wireless_rows(
    readings: Vec<wireless_battery::WirelessReading>,
) -> (Vec<BluetoothBatteryDevice>, bool) {
    let rows: Vec<BluetoothBatteryDevice> = readings
        .into_iter()
        .filter_map(wireless_reading_to_row)
        .collect();
    let none_found = rows.is_empty();
    (
        rows.into_iter()
            .filter(|row| row.is_live() || row.has_live_spare())
            .collect(),
        none_found,
    )
}

/// One refresh pass tagged with `generation`: native providers first, then the PnP
/// fallback only when they reported nothing, native Bluetooth did not merely filter out ignored
/// devices, and Bluetooth is not disabled. A failed fallback keeps the previous rows but marks
/// them stale; nothing older than an applied generation can overwrite it.
pub fn run_wireless_refresh(
    settings: &DockSettings,
    force: bool,
    cache: &Arc<Mutex<telemetry::BluetoothBatteryCache>>,
    generation: u64,
) {
    let outcome = wireless_battery::read_all_with_settings_forced_outcome(settings, force);
    let (rows, native_rows_empty) = connected_wireless_rows(outcome.readings);
    let snapshot =
        if should_run_pnp_fallback(settings, native_rows_empty, outcome.had_native_bluetooth) {
            telemetry::query_bluetooth_battery_pnp()
                .map(|pnp_rows| filter_pnp_fallback_rows(settings, pnp_rows))
        } else {
            Ok(rows)
        };
    if let Ok(mut guard) = cache.lock() {
        match snapshot {
            Ok(rows) => {
                if telemetry::apply_bluetooth_snapshot(&mut guard, generation, rows) {
                    let accepted = guard.devices.clone();
                    drop(guard);
                    crate::wireless_battery_flyout::record_wireless_history_rows(&accepted);
                }
            }
            Err(_) => {
                telemetry::apply_bluetooth_error(&mut guard, generation);
            }
        }
    }
}

/// `SystemStatsWidget` thermal bands: 70 °C warning, 85 °C critical.
pub fn thermal_band(temp_c: u32) -> u8 {
    if temp_c >= 85 {
        2
    } else if temp_c >= 70 {
        1
    } else {
        0
    }
}

pub fn gpu_metrics_visible(samples: u32, misses: u32) -> bool {
    misses < 5 && samples >= 2
}

/// Bits of [`WidgetRuntime::release_mask`]: one per widget whose retained buffers are dropped
/// as soon as the user turns that widget off in Settings.
const REL_WEATHER: u64 = 1;
const REL_BLUETOOTH_BATTERY: u64 = 1 << 1;
const REL_STATS: u64 = 1 << 2;
const REL_NETSPEED: u64 = 1 << 3;
const REL_STORAGE: u64 = 1 << 4;
const REL_MEDIA: u64 = 1 << 5;
const REL_AUDIO: u64 = 1 << 6;
const REL_KEYBOARD: u64 = 1 << 7;
const REL_AI_USAGE: u64 = 1 << 8;
const REL_PRAYER: u64 = 1 << 9;
const REL_TWITCH: u64 = 1 << 23;
const REL_CURRENCY: u64 = 1 << 10;
const REL_CRYPTO: u64 = 1 << 11;
const REL_STOCK_MARKET: u64 = 1 << 12;
const REL_GIT_STATUS: u64 = 1 << 13;
const REL_GITHUB_ACTIVITY: u64 = 1 << 14;
const REL_EMAIL: u64 = 1 << 15;
const REL_ANALYTICS: u64 = 1 << 16;
const REL_BRIGHTNESS: u64 = 1 << 17;
const REL_SOCIAL_YOUTUBE: u64 = 1 << 18;
const REL_MARKETS: u64 = 1 << 19;
const REL_KICK: u64 = 1 << 22;
const REL_SCREEN_TIME: u64 = 1 << 24;
const REL_SOCIAL_TWITCH: u64 = 1 << 28;
const REL_SOCIAL_KICK: u64 = 1 << 29;
const REL_SOCIAL_INSTAGRAM: u64 = 1 << 30;
const REL_SOCIAL_X: u64 = 1 << 31;
const REL_POWER_MODE: u64 = 1 << 32;

/// Cadence of the live telemetry groups (sensors, feeds): the dock's visible widget
/// timer period. The 1 s `POLL_TTL` remains the floor for hover/click/animation
/// refreshes, which never poll more often than this.
const LIVE_POLL_TTL: Duration = Duration::from_secs(2);
/// Media session fallback poll. SMTC events update the session asynchronously and the
/// media timeline is synchronized on every tick regardless.
const MEDIA_POLL_TTL: Duration = Duration::from_secs(2);
/// While a media session plays, the session poll keeps its 1 s cadence.
const MEDIA_PLAYING_POLL_TTL: Duration = Duration::from_secs(1);
/// Night-light and radio state read by the quick settings flyout.
const QUICK_SETTINGS_POLL_TTL: Duration = Duration::from_secs(2);
/// DDC/CI brightness probes are slow on external monitors and back off on failure.
const BRIGHTNESS_POLL_TTL: Duration = Duration::from_secs(30);
/// Wireless battery change-event check; the device poll itself backs off to
/// `wireless_poll_secs` internally.
const BLUETOOTH_EVENT_POLL_TTL: Duration = Duration::from_secs(2);

fn scale_width_for_density(id: &str, settings: &DockSettings, density: f32, width: f32) -> f32 {
    let canonical = canonical_widget_id(id);
    let has_semantic_compact_width =
        matches!(canonical, "weather" | "prayer" | "netspeed" | "storage")
            && opentaskbar_core::settings::resolve_widget_density(settings, canonical)
                == WidgetDensityMode::Compact;
    let effective_density = if has_semantic_compact_width && density < 1.0 {
        1.0
    } else {
        density
    };
    let width = width * effective_density;
    if canonical == "stopwatch" {
        width.max(STOPWATCH_MIN_WIDTH_DIPS)
    } else if canonical == "brightness" && !settings.brightness_show_percent() {
        width.max(48.0)
    } else {
        width
    }
}

impl WidgetRuntime {
    /// Monotonic seconds on the media timeline clock.
    pub fn now_secs(&self) -> f64 {
        self.timeline_epoch.elapsed().as_secs_f64()
    }

    /// Re-queries the power mode / plan snapshot upon receiving a live OS power notification.
    /// Never called on periodic timer ticks (zero polling).
    pub fn refresh_power_mode(&mut self) -> bool {
        let changed = self
            .power_mode
            .lock()
            .map(|mut ctrl| ctrl.refresh())
            .unwrap_or(false);
        if changed {
            self.tooltip_text = None;
        }
        if let Ok(slot) = self.power_mode_live_update.lock()
            && let Some(handle) = slot.as_ref()
        {
            handle.notify();
        }
        changed
    }

    /// Thread-safe callback waking any open Power Mode flyout from OS notification threads
    /// or reentrant `WM_POWERBROADCAST` delivery without borrowing `&mut DockState`.
    #[must_use]
    pub fn power_mode_live_notify_cb(&self) -> Arc<dyn Fn() + Send + Sync> {
        let live_update = Arc::clone(&self.power_mode_live_update);
        Arc::new(move || {
            if let Ok(slot) = live_update.lock()
                && let Some(handle) = slot.as_ref()
            {
                handle.notify();
            }
        })
    }

    /// Returns the revision-cached adaptive ambient palette for the active SMTC cover artwork.
    pub fn media_ambient_palette(&self) -> Option<media_ambient::AmbientPalette> {
        let (revision, cover_pixels) = self.media_session.lock().ok().map_or((0, None), |guard| {
            (guard.artwork_revision, guard.cover_pixels.clone())
        });
        let mut cache = self
            .media_palette
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache.resolve(revision, cover_pixels.as_deref())
    }

    /// Re-anchors `self.media_timeline` from the latest SMTC snapshot. Cheap (mutex + pure
    /// math, no COM/I/O) so it can run on every `tick()` even between 1 s polls.
    fn sync_media_timeline(&mut self) -> bool {
        let mut playing = false;
        // A different (or empty) provider identity while a drag is live means it switched away
        // underneath the pointer; abandon the drag instead of seeking another item.
        self.clear_stale_media_drag();
        if let Ok(guard) = self.media_session.lock() {
            playing = guard.playing;
            if !guard.title.is_empty() {
                self.media_last_present = Some(Instant::now());
                let identity = guard.session_identity();
                if !self.last_media_session_identity.is_empty()
                    && self.last_media_session_identity != identity
                {
                    self.media_seek.reset();
                }
                self.last_media_session_identity = identity;
            }
            let now = self.now_secs();
            let sample = media_ext::timeline_from_snapshot(&guard, self.timeline_epoch);
            let rate = guard.effective_playback_rate();
            self.media_timeline.update(sample, rate, now, now);
        }
        playing
    }

    /// Cheap title-presence check without cloning the full media snapshot.
    pub fn has_media_title(&self) -> bool {
        self.media_session
            .lock()
            .is_ok_and(|guard| !guard.title.is_empty())
    }

    /// SMTC snapshot with the extrapolated fractional and integer playback positions applied.
    /// While the user drags the media timeline the pointer-owned position wins, so a 1 Hz
    /// provider refresh can never move the thumb away from the pointer.
    pub fn media_snapshot(&self) -> telemetry::MediaSessionSnapshot {
        let mut snap = self
            .media_session
            .lock()
            .ok()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        let now = self.now_secs();
        let pos_f64 = media_ext::displayed_position_with_drag(
            &self.media_timeline,
            &snap,
            self.media_drag.as_ref(),
            now,
        );
        snap.position_secs_f64 = pos_f64;
        snap.position_secs = pos_f64.floor().max(0.0) as u64;
        snap
    }

    /// Starts a pointer-owned seek drag at `ratio` when the current item supports seeking.
    /// Returns `false` (and leaves no drag) for live streams or players without seek support.
    pub fn begin_media_drag(&mut self, ratio: f32) -> bool {
        let (can_seek, duration, identity) = self
            .media_session
            .lock()
            .ok()
            .map(|g| {
                (
                    g.can_seek && g.timeline_status.is_ready(),
                    g.effective_duration_secs_f64(),
                    g.session_identity(),
                )
            })
            .unwrap_or_default();
        self.cancel_media_drag();
        if !can_seek || duration <= 0.0 || !ratio.is_finite() {
            return false;
        }
        let drag = MediaDrag::new(ratio, duration, &identity);
        let now = self.now_secs();
        self.media_timeline.begin_drag_hold(drag.position_secs, now);
        self.media_drag = Some(drag);
        true
    }

    /// Ends the active drag at the final pointer `ratio` (if known) and sends one coalesced seek.
    pub fn finish_media_drag(&mut self, ratio: Option<f32>) {
        if self.media_drag.is_none() {
            return;
        }
        if let Some(ratio) = ratio.filter(|r| r.is_finite()) {
            self.update_media_drag(ratio);
        }
        if let Some(target) = self.release_media_drag() {
            self.seek_media_coalesced(target);
        }
        telemetry::schedule_fast_media_refresh(&self.media_session);
    }

    /// Whether a playing or paused item was present within the grace period, so a track change
    /// (briefly empty metadata) does not collapse and re-open the chip.
    pub fn media_recently_present(&self) -> bool {
        const MEDIA_IDLE_GRACE: Duration = Duration::from_secs(5);
        self.media_last_present
            .is_some_and(|seen| seen.elapsed() < MEDIA_IDLE_GRACE)
    }

    /// Marks a new pointer position for the active drag (no seek is sent; the UI owns it).
    pub fn update_media_drag(&mut self, ratio: f32) {
        if let Some(drag) = self.media_drag.as_mut() {
            drag.update(ratio);
        }
    }

    /// Ends the drag: anchors the released position on the timeline (so a stale provider echo
    /// cannot rewind it) and returns the final seek target the caller must send.
    pub fn release_media_drag(&mut self) -> Option<f64> {
        let drag = self.media_drag.take()?;
        self.media_timeline.end_drag_hold();
        let now = self.now_secs();
        if !drag.duration_secs.is_finite() || drag.duration_secs <= 0.0 {
            return None;
        }
        media_ext::confirm_seek(&mut self.media_timeline, drag.position_secs, now);
        Some(drag.position_secs)
    }

    /// True when the live provider has no media or moved to another track/session, so a drag in
    /// progress no longer refers to it.
    fn media_drag_is_stale(&self) -> bool {
        self.media_session.lock().is_ok_and(|guard| {
            let identity = guard.session_identity();
            guard.title.is_empty()
                || self.media_drag.is_some_and(|drag| {
                    !drag.matches(&identity) && !self.media_timeline.matches_identity(&identity)
                })
        })
    }

    /// Abandons the drag without seeking (capture loss, new track, widget disabled).
    pub fn cancel_media_drag(&mut self) {
        if self.media_drag.take().is_some() {
            self.media_timeline.end_drag_hold();
        }
    }

    /// Clears a drag whose track/session went away (no seek is sent).
    pub fn clear_stale_media_drag(&mut self) {
        if self.media_drag_is_stale() {
            self.cancel_media_drag();
        }
    }

    /// Coalesced seek queue: dispatches at most one background seek and keeps the newest
    /// target pending. Returns `true` when a worker started.
    pub fn seek_media_coalesced(&mut self, target_secs: f64) -> bool {
        let now = Instant::now();
        if self.media_seek.stalled(now)
            && let Some(next) = self.media_seek.complete(now)
        {
            telemetry::request_media_seek(next);
            return true;
        }
        match self.media_seek.request(target_secs, now) {
            Some(target) => telemetry::request_media_seek(target),
            None => false,
        }
    }

    /// Releases the in-flight seek slot from the 1 Hz tick so a request that raced a release
    /// can never wait longer than one tick. Issues the accumulated latest target if any.
    pub fn drain_media_seek(&mut self) -> bool {
        let now = Instant::now();
        if !self.media_seek.in_flight() || !self.media_seek.stalled(now) {
            return false;
        }
        match self.media_seek.complete(now) {
            Some(next) => telemetry::request_media_seek(next),
            None => false,
        }
    }

    #[cfg(test)]
    /// Animation-only tick. The battery wave phase is derived from `battery_anim_start` inside
    /// `chip_spec`, so this advances no sensor, no timer and leaves the snapshot untouched.
    pub fn animation_tick(&mut self, _settings: &DockSettings) -> bool {
        false
    }

    /// Advances timers with fractional-second accumulation. The stopwatch owns its own
    /// accumulator so paused centiseconds stay frozen instead of drifting with background ticks;
    /// countdown completion plays the native chime and shows a localized toast.
    pub fn advance_timers(&mut self, settings: &DockSettings, elapsed_secs: f64) {
        if !elapsed_secs.is_finite() || elapsed_secs <= 0.0 {
            return;
        }
        let now = Instant::now();
        let (snapshot, whole_secs, countdown_finished) =
            self.timer_sync
                .advance(self.timers_snapshot(), elapsed_secs, now);
        self.apply_timers(snapshot);
        if countdown_finished {
            play_break_chime();
            let _ = toast::show_info_toast(loc::t(loc::Key::CountdownFinished));
        }
        // Shared focus/break session: crossing a phase boundary plays the Asterisk chime.
        if settings.is_widget_enabled("focus") || self.focus.snapshot().running {
            let totals = |runtime: &Self| {
                runtime
                    .focus
                    .with(|s| (s.sessions_completed, s.focus_minutes_total))
                    .unwrap_or_default()
            };
            let before = totals(self);
            let event = self.focus.advance(whole_secs, now);
            let after = totals(self);
            match event {
                FocusEvent::PhaseEnded(FocusPhase::Focus) | FocusEvent::CycleCompleted => {
                    play_break_chime()
                }
                _ => {}
            }
            // Only time that ran out here counts; a skipped phase ends elsewhere.
            let sessions = after.0.saturating_sub(before.0);
            if sessions > 0 {
                crate::insights::focus::record_finished_sessions(
                    self,
                    settings,
                    sessions,
                    after.1.saturating_sub(before.1),
                );
            }
            self.sync_focus_mirrors();
        }
    }

    /// This runtime's stopwatch/countdown mirrors as one snapshot.
    fn timers_snapshot(&self) -> TimersSnapshot {
        TimersSnapshot {
            stopwatch_running: self.stopwatch_running,
            stopwatch_secs: self.stopwatch_secs,
            stopwatch_debt_secs: self.stopwatch_debt_secs,
            stopwatch_cs: self.stopwatch_cs,
            stopwatch_laps: self.stopwatch_laps.clone(),
            countdown_running: self.countdown_running,
            countdown_total_secs: self.countdown_total_secs,
            countdown_remaining_secs: self.countdown_remaining_secs,
            countdown_duration_draft: self.countdown_duration_draft.clone(),
            countdown_duration_invalid: self.countdown_duration_invalid,
            tick_debt_secs: self.tick_debt_secs,
        }
    }

    /// Writes the agreed stopwatch/countdown snapshot back into the mirror fields.
    pub(crate) fn apply_timers(&mut self, snapshot: TimersSnapshot) {
        self.stopwatch_running = snapshot.stopwatch_running;
        self.stopwatch_secs = snapshot.stopwatch_secs;
        self.stopwatch_debt_secs = snapshot.stopwatch_debt_secs;
        self.stopwatch_cs = snapshot.stopwatch_cs;
        self.stopwatch_laps = snapshot.stopwatch_laps;
        self.countdown_running = snapshot.countdown_running;
        self.countdown_total_secs = snapshot.countdown_total_secs;
        self.countdown_remaining_secs = snapshot.countdown_remaining_secs;
        self.countdown_duration_draft = snapshot.countdown_duration_draft;
        self.countdown_duration_invalid = snapshot.countdown_duration_invalid;
        self.tick_debt_secs = snapshot.tick_debt_secs;
    }

    /// Lightweight timer-only advance (stopwatch, countdown, focus) with zero disk/COM/network
    /// I/O. Invoked at the start of `tick()` and live flyout `LiveEvent::Update` handlers so
    /// open Stopwatch/Countdown/Focus flyouts advance smoothly in real time.
    pub fn tick_timers(&mut self, settings: &DockSettings) {
        self.sync_countdown_default(settings);
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_tick).as_secs_f64();
        self.last_tick = now;
        self.advance_timers(settings, elapsed);
        if self.awake.tick(settings, now) {
            self.tooltip_text = None;
        }
    }

    /// Dispatches a media transport command (`VK_MEDIA_PLAY_PAUSE`, `VK_MEDIA_PREV_TRACK`,
    /// `VK_MEDIA_NEXT_TRACK`) with optimistic instant Play/Pause icon feedback (0 ms) and fast
    /// coalesced follow-up SMTC refreshes (~200 ms and ~600 ms) so track changes appear rapidly.
    pub fn dispatch_media_command(&mut self, vk: u16) {
        telemetry::send_media_vk(vk);
        if vk == VK_MEDIA_PLAY_PAUSE {
            let now_instant = Instant::now();
            let now_secs = self.now_secs();
            let mut flipped_playing: Option<bool> = None;
            if let Ok(mut guard) = self.media_session.lock()
                && !guard.title.is_empty()
            {
                let next_playing = !guard.playing;
                guard.playing = next_playing;
                guard.optimistic_playing = Some((next_playing, now_instant));
                guard.empty_poll_streak = 0;
                let sample = media_ext::timeline_from_snapshot(&guard, self.timeline_epoch);
                let rate = guard.effective_playback_rate();
                self.media_timeline.update(sample, rate, now_secs, now_secs);
                flipped_playing = Some(next_playing);
            }
            if let Some(next_playing) = flipped_playing {
                CHIP_MEDIA_HINT.with_borrow_mut(|hint| hint.playing = next_playing);
            }
        }
        telemetry::schedule_fast_media_refresh(&self.media_session);
    }

    pub fn sync_focus_mirrors(&mut self) {
        let s = self.focus.snapshot();
        self.focus_running = s.running;
        self.focus_preset_mins = s.focus_minutes;
        self.focus_remaining_secs = s.remaining_secs;
        self.focus_completed = s.sessions_completed as u32;
    }

    /// Lazy subsystem count (0 when every optional subsystem is disabled).
    pub fn lazy_subsystems_allocated(&self) -> usize {
        usize::from(self.lyrics.is_some())
    }

    /// The lyrics cache: the process-wide one for dock runtimes, a private one for previews.
    fn ensure_lyrics(&mut self) -> Arc<Mutex<lyrics::LyricsCache>> {
        let shared = self.shared_lyrics.clone();
        Arc::clone(self.lyrics.get_or_insert_with(|| {
            shared.unwrap_or_else(|| Arc::new(Mutex::new(lyrics::LyricsCache::new())))
        }))
    }

    /// Pauses decorative remote polling while the dock is completely hidden.
    pub fn set_remote_fetch_paused(&mut self, paused: bool) {
        self.remote_fetch_paused = paused;
    }

    /// Lazily instantiates or drops optional subsystems based on `settings`, keeping idle RAM
    /// and background thread count at zero while disabled.
    pub fn sync_lazy_subsystems(&mut self, settings: &DockSettings) {
        if settings.media_lyrics_enabled() {
            let _ = self.ensure_lyrics();
        } else if let Some(cache) = self.lyrics.take()
            && let Ok(mut cache) = cache.lock()
        {
            cache.clear();
        }
        if !settings.is_widget_enabled("media") {
            self.cancel_media_drag();
        }
        // The chip renders every frame without disk I/O, so read the notes here once.
        if settings.is_widget_enabled(sticky_notes::WIDGET_ID) {
            self.sticky_notes.load();
        }
    }

    /// Compare raw toggles before rescanning all release-managed widget IDs.
    fn widget_toggles_fingerprint(settings: &DockSettings) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for id in &settings.enabled_widgets {
            for byte in id.as_bytes() {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
            hash ^= 0xff;
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        hash ^ (u64::from(settings.show_clock_widget)
            | (u64::from(settings.show_system_stats_widget) << 1)
            | (u64::from(settings.focus_mode) << 2))
    }

    /// Enable-bitmask of every widget whose retained state is release-managed.
    fn release_mask_for(settings: &DockSettings) -> u64 {
        let mut mask = 0;
        for (bit, id) in [
            (REL_WEATHER, "weather"),
            (REL_BLUETOOTH_BATTERY, "bluetoothbattery"),
            (REL_STATS, "stats"),
            (REL_NETSPEED, "netspeed"),
            (REL_STORAGE, "storage"),
            (REL_MEDIA, "media"),
            (REL_AUDIO, "audio"),
            (REL_KEYBOARD, "keyboard"),
            (REL_PRAYER, "prayer"),
            (REL_TWITCH, "twitch"),
            (REL_CURRENCY, "currency"),
            (REL_CRYPTO, "crypto"),
            (REL_STOCK_MARKET, "stockmarket"),
            (REL_GIT_STATUS, "gitstatus"),
            (REL_GITHUB_ACTIVITY, "githubactivity"),
            (REL_EMAIL, "email"),
            (REL_BRIGHTNESS, "brightness"),
            (REL_POWER_MODE, "powermode"),
            (REL_SOCIAL_YOUTUBE, "social_youtube"),
            (REL_SOCIAL_TWITCH, "social_twitch"),
            (REL_SOCIAL_KICK, "social_kick"),
            (REL_SOCIAL_INSTAGRAM, "social_instagram"),
            (REL_SOCIAL_X, "social_x"),
            (REL_MARKETS, "markets"),
            (REL_KICK, "kick"),
            (REL_SCREEN_TIME, "screentime"),
        ] {
            if settings.is_widget_enabled(id) {
                mask |= bit;
            }
        }
        if super::stock_market::island_stock_list_enabled(settings) {
            mask |= REL_STOCK_MARKET;
        }
        // The provider chips share one grouped bit, so the per-provider lookups only run
        // when at least one provider is enabled.
        if telemetry::AI_PROVIDERS
            .iter()
            .any(|ai| settings.is_widget_enabled(ai.id))
        {
            mask |= REL_AI_USAGE;
        }
        if telemetry::ANALYTICS_PROVIDERS
            .iter()
            .any(|provider| settings.is_widget_enabled(provider.id))
        {
            mask |= REL_ANALYTICS;
        }
        mask
    }

    /// Releases the retained buffers of every widget the user just turned off: weather readings,
    /// Bluetooth rows, Stats top-process rows plus their flyout icons, AI usage payloads, chip
    /// caches and custom-widget sidecar processes.
    ///
    /// [`Self::tick`] calls this whenever the widget toggles fingerprint changes, so a settings
    /// reload releases on the very tick that applies it (not on the next restart), while an
    /// unchanged configuration costs one integer compare per frame and no allocation.
    pub fn release_disabled_widget_state(&mut self, settings: &DockSettings) {
        if settings.focus_mode {
            // Focus Mode deactivates every widget without the user turning any of them off.
            // Releasing here would throw away data that is about to be shown again, so forget
            // the previous mask and re-evaluate once Focus Mode ends.
            self.release_mask = None;
            return;
        }
        // Removing or disabling Keep Awake must never leave an invisible session holding
        // the PC awake.
        if self.awake.is_active() && !settings.is_widget_enabled("awake") {
            self.awake.deactivate();
        }
        let mask = Self::release_mask_for(settings);
        let Some(previous) = self.release_mask.replace(mask) else {
            // First pass: no widget has polled yet, so there is nothing to release.
            return;
        };
        // Custom widgets have no fixed id list, so their toggles are checked on every pass;
        // `release_disabled` returns immediately while no sidecar has ever run.
        custom_widgets::release_disabled(settings);
        let released = previous & !mask;
        if released == 0 {
            return;
        }
        if released & REL_WEATHER != 0 {
            *self
                .weather
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) =
                telemetry::WeatherCache::default();
            self.weather_last_city = String::new();
            self.weather_fail_count = 0;
            self.weather_retry_at = None;
            self.weather_extra
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clear();
            self.weather_extra_retry.clear();
            self.weather_extra_fails = std::collections::HashMap::new();
            self.weather_width = weather_width_dips(false);
        }
        if released & REL_CURRENCY != 0 {
            let mut cache = self
                .currency
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            telemetry::clear_currency_cache(&mut cache);
            drop(cache);
            self.currency_pairs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .retain_ids(&[]);
        }
        if released & REL_CRYPTO != 0 {
            let mut cache = self
                .crypto
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            telemetry::clear_crypto_cache(&mut cache);
        }
        if released & REL_STOCK_MARKET != 0 {
            let mut cache = self
                .stock_market
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            telemetry::clear_stock_market_cache(&mut cache);
            drop(cache);
            self.stock_market_extra
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clear();
        }
        if released & REL_GIT_STATUS != 0 {
            let mut cache = self
                .git_status
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            telemetry::clear_git_status_cache(&mut cache);
            drop(cache);
            for extra in &self.git_status_extra {
                telemetry::clear_git_status_cache(
                    &mut extra
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner),
                );
            }
        }
        if released & REL_GITHUB_ACTIVITY != 0 {
            let mut cache = self
                .github_activity
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            telemetry::clear_github_activity_cache(&mut cache);
            drop(cache);
            for extra in &self.github_activity_extra {
                telemetry::clear_github_activity_cache(
                    &mut extra
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner),
                );
            }
            telemetry::clear_recent_github_responses();
            self.github_activity_alert_repository = None;
            self.github_activity_alert_account = None;
            self.github_activity_alert_credential_revision = None;
            self.github_activity_alert_review_count = None;
        }
        if released & REL_EMAIL != 0 {
            let mut cache = self
                .email_activity
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            telemetry::clear_email_activity_cache(&mut cache);
        }
        if released & REL_BLUETOOTH_BATTERY != 0 {
            *self
                .bt_battery
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) =
                telemetry::BluetoothBatteryCache::default();
            if let Ok(mut cached) = self.bt_summary_pairs.lock() {
                *cached = None;
            }
            if let Ok(mut cached) = self.bt_chip_devices.lock() {
                *cached = None;
            }
            self.notified_low_bt.clear();
            *self
                .last_wb_poll
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
            self.bt_width = bluetooth_width_dips(0);
            // The platform-level rows, tombstones, and Bluetooth event watchers belong to
            // the same widget; drop them so a disabled chip retains nothing.
            wireless_battery::clear_ble_notify_state();
            let mut rows = wireless_battery::lock_cache();
            rows.clear();
            rows.shrink_to_fit();
            drop(rows);
            let mut tombstones = wireless_battery::lock_tombstones();
            tombstones.clear();
            tombstones.shrink_to_fit();
        }
        if released & REL_STATS != 0 {
            if self.stats_shared {
                // The slots belong to the process-wide hub: clear them in place so a
                // second dock keeps sharing the sweep after Stats is re-enabled.
                if let Ok(mut top) = self.stats_top.lock() {
                    top.clear();
                    top.shrink_to_fit();
                }
                if let Ok(mut cpu) = self.stats_top_cpu.lock() {
                    cpu.clear();
                    cpu.shrink_to_fit();
                }
                if let Ok(mut baseline) = self.stats_cpu_baseline.lock() {
                    *baseline = None;
                }
                *self
                    .last_stats_top
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            } else {
                // Detach every result slot so a pending sweep can only populate its old buffers.
                self.stats_top = Arc::default();
                self.stats_top_cpu = Arc::default();
                self.stats_cpu_baseline = Arc::default();
                self.last_stats_top = Arc::new(Mutex::new(None));
            }
            self.stats_island_seen = None;
            // Sparkline histories plus their CPU baseline; the next sample reads 0 %
            // instead of a stale delta.
            self.stats.reset();
            icon_cache::release_process_icon_cache();
            self.cpu_pct = 0;
            self.ram_pct = 0;
            self.stats_uptime = String::new();
            self.gpu_pct = 0;
            self.gpu_temp_c = None;
            self.gpu_engine_name = String::new();
            self.gpu_misses = 0;
            self.gpu_samples = 0;
            self.gpu_thermal_state = 0;
            self.gpu_thermal_enter = 0;
            self.gpu_thermal_exit = 0;
        }
        if released & REL_NETSPEED != 0 {
            self.net_down_history = VecDeque::new();
            self.net_up_history = VecDeque::new();
            self.net_monitor.release();
        }
        if released & REL_STORAGE != 0 {
            set_chip_storage_ratios(HashMap::new());
            self.storage_width = storage_width_dips(0, false);
        }
        if released & REL_MEDIA != 0 {
            // Media artwork and the track path live in the shared chip hint.
            set_chip_media_hint(MediaChipHint::default());
            media_ext::clear_cover_art_cache();
            if let Ok(mut cache) = self.media_palette.lock() {
                cache.clear();
            }
        }
        if released & REL_AUDIO != 0 {
            self.audio_detail_cache = None;
        }
        if released & REL_KEYBOARD != 0 {
            self.keyboard_layouts_cache = None;
        }
        if released & REL_PRAYER != 0 {
            if let Some(prayer) = std::sync::LazyLock::get(&self.prayer) {
                let mut guard = prayer
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.release();
                // Bump the generation so a transaction that is still in flight for the
                // old selection can never commit into the fresh state.
                guard.generation = guard.generation.wrapping_add(1);
                guard.reset_reminder_baseline();
            }
            if let Some(slot) = std::sync::LazyLock::get(&self.prayer_live_update)
                && let Ok(mut slot) = slot.lock()
            {
                *slot = None;
            }
            if let Some(extra) = std::sync::LazyLock::get(&self.prayer_extra)
                && let Ok(mut map) = extra.lock()
            {
                map.clear();
            }
            self.prayer_extra_retry.clear();
            self.prayer_last_key = None;
            self.pending_prayer_reminder = None;
            self.prayer_retry_at = None;
            self.prayer_width = prayer_width_dips(false);
        }
        if released & REL_TWITCH != 0 {
            *self
                .twitch
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) =
                telemetry::TwitchCache::default();
        }
        if released & REL_BRIGHTNESS != 0 {
            self.brightness.shutdown();
            if let Ok(mut slot) = self.brightness_live_update.lock() {
                *slot = None;
            }
            self.brightness_wheel_remainder = 0;
            *self
                .last_brightness_poll
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
            self.brightness_width = brightness_width_dips(true);
        }
        if released & REL_SCREEN_TIME != 0 {
            // Invalidate pending icon work on every dock, including secondary displays.
            self.screen_time_icons = Arc::default();
            // Only the hook owner can release the shared tracker.
            if let Ok(mut slot) = self.screen_time_live_update.lock() {
                *slot = None;
            }
            self.screen_time_last_check = None;
            *self
                .screen_time_chip
                .get_mut()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                screen_time::ChipCache::default();
            opentaskbar_platform::screen_time::release_identity_cache();
        }
        if released & REL_POWER_MODE != 0 {
            if let Ok(mut ctrl) = self.power_mode.lock() {
                ctrl.clear_cached();
            }
            if let Ok(mut slot) = self.power_mode_live_update.lock() {
                *slot = None;
            }
        }
        if released & REL_MARKETS != 0 {
            {
                let mut guard = self
                    .markets
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.release();
            }
            if let Some(slot) = std::sync::LazyLock::get(&self.markets_live_update)
                && let Ok(mut slot) = slot.lock()
            {
                *slot = None;
            }
        }
        if released & REL_KICK != 0 {
            if let Ok(mut slot) = self.kick_live_update.lock() {
                *slot = None;
            }
            *self
                .kick
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                telemetry::KickCache::default();
        }
        if released & REL_AI_USAGE != 0 {
            if let Ok(mut cache) = self.ai_usage.lock() {
                cache.providers = HashMap::new();
            }
            if let Ok(mut full) = self.ai_full.lock() {
                full.clear();
                full.shrink_to_fit();
            }
            if let Ok(mut in_flight) = self.ai_full_in_flight.lock() {
                // Bump the generation so a full-detail worker started before
                // the disable drops its result instead of resurrecting the
                // cleared cache entry (and cannot release a newer claim).
                in_flight.invalidate();
            }
            if let Ok(mut retry_at) = self.ai_full_retry_at.lock() {
                retry_at.clear();
                retry_at.shrink_to_fit();
            }
            let mut cache = self.ai_detected_cache.borrow_mut();
            cache.clear();
            cache.shrink_to_fit();
        }
        if released & REL_ANALYTICS != 0 {
            if let Ok(mut cache) = self.analytics.lock() {
                cache.release();
            }
            if let Ok(mut slot) = self.analytics_live_update.lock() {
                *slot = None;
            }
        }
        if released & REL_SOCIAL_YOUTUBE != 0
            && let Ok(mut guard) = self.social.lock()
        {
            let next_gen = guard.youtube.generation.wrapping_add(1);
            guard.youtube = telemetry::SocialWidgetSnapshot {
                generation: next_gen,
                ..Default::default()
            };
            guard.youtube_baseline = None;
        }
        for (bit, platform) in [
            (REL_SOCIAL_TWITCH, telemetry::SocialFollowerPlatform::Twitch),
            (REL_SOCIAL_KICK, telemetry::SocialFollowerPlatform::Kick),
            (
                REL_SOCIAL_INSTAGRAM,
                telemetry::SocialFollowerPlatform::Instagram,
            ),
            (REL_SOCIAL_X, telemetry::SocialFollowerPlatform::X),
        ] {
            if released & bit != 0
                && let Ok(mut guard) = self.social.lock()
            {
                let slot = match platform {
                    telemetry::SocialFollowerPlatform::Twitch => &mut guard.twitch,
                    telemetry::SocialFollowerPlatform::Kick => &mut guard.kick,
                    telemetry::SocialFollowerPlatform::Instagram => &mut guard.instagram,
                    telemetry::SocialFollowerPlatform::X => &mut guard.x,
                    telemetry::SocialFollowerPlatform::YouTube => continue,
                };
                let next_gen = slot.generation.wrapping_add(1);
                *slot = telemetry::SocialWidgetSnapshot {
                    generation: next_gen,
                    ..Default::default()
                };
            }
        }
    }

    /// Live 4-bar audio peak waveform for the Dynamic Island media pill.
    pub fn media_waveform_bars(&self, settings: &DockSettings) -> [u8; 4] {
        media_ext::sample_audio_waveform_bars(
            settings.media_waveform_enabled() && self.is_media_playing(),
        )
    }

    /// Current synced lyric line at the active media timeline position, if enabled and cached.
    pub fn current_lyric_line(&mut self, settings: &DockSettings) -> Option<String> {
        if !settings.media_lyrics_enabled() {
            if let Some(cache) = self.lyrics.take()
                && let Ok(mut cache) = cache.lock()
            {
                cache.clear();
            }
            return None;
        }
        let snap = self.media_snapshot();
        if snap.title.trim().is_empty() {
            return None;
        }
        let pos_secs = if self.media_timeline.duration() > 0.0 {
            self.media_timeline.position_at(self.now_secs())
        } else {
            snap.effective_position_secs_f64()
        };
        let dur_f64 = snap.effective_duration_secs_f64();
        let duration_secs = (dur_f64 > 0.0).then_some(dur_f64.round() as u64);
        let cache = self.ensure_lyrics();
        let mut cache = cache.lock().ok()?;
        let synced = cache.poll_for_track(true, &snap.title, &snap.artist, duration_secs)?;
        let line = synced
            .line_at_secs(pos_secs)
            .map(|(_, line)| line.text.clone());
        drop(cache);
        line
    }

    /// Cached `(device_name, percent)` pairs for Dynamic Island Bluetooth HUDs. Retained
    /// last-known rows are labelled as cached instead of being shown as live. Gated by the
    /// telemetry revision so the 400 ms visibility tick reuses the built Vec while the
    /// wireless battery readings are unchanged.
    pub fn wireless_battery_summary_pairs(&self) -> Vec<(String, u8)> {
        let revision = self
            .bt_battery
            .lock()
            .ok()
            .map_or(0, |cache| cache.revision);
        if let Ok(cached) = self.bt_summary_pairs.lock()
            && let Some((cached_revision, pairs)) = cached.as_ref()
            && *cached_revision == revision
        {
            return pairs.clone();
        }
        let pairs: Vec<(String, u8)> = self
            .bt_battery
            .lock()
            .ok()
            .map(|cache| {
                cache
                    .devices
                    .iter()
                    .map(|dev| {
                        let name = if dev.is_live() {
                            dev.name.clone()
                        } else {
                            loc::t(loc::Key::WirelessBatteryStale.arg(&dev.name))
                        };
                        (name, dev.percent.min(100) as u8)
                    })
                    .collect()
            })
            .unwrap_or_default();
        if let Ok(mut cached) = self.bt_summary_pairs.lock() {
            *cached = Some((revision, pairs.clone()));
        }
        pairs
    }

    /// Cached `(volume_pct, muted)` snapshot for Dynamic Island Volume HUDs.
    pub fn audio_volume_snapshot(&self) -> Option<(u8, bool)> {
        Some((self.audio_vol.min(100) as u8, self.audio_muted))
    }

    /// Whether an SMTC media session is currently playing.
    pub fn is_media_playing(&self) -> bool {
        self.media_session
            .lock()
            .is_ok_and(|snap| snap.playing && !snap.title.is_empty())
    }

    /// Whether the Media widget is enabled, playing, and has a valid bounded timeline that
    /// needs periodic progress/clock redraws (driven at 4 Hz instead of the 2 s idle widget timer).
    pub fn has_active_media_progress(&self, settings: &DockSettings) -> bool {
        !settings.focus_mode
            && settings.is_widget_enabled("media")
            && self.is_media_playing()
            && self.media_timeline.duration() > 0.0
    }

    /// Starts a one-shot background read of [`system_info::SystemInfo`] so
    /// DXGI adapter enumeration never blocks the UI thread or wakes a dGPU synchronously.
    pub fn ensure_system_info_async(&self) {
        if self.system_info.lock().is_ok_and(|guard| guard.is_some()) {
            return;
        }
        if self
            .system_info_loading
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let slot = Arc::clone(&self.system_info);
        let loading = Arc::clone(&self.system_info_loading);
        let live_update = Arc::clone(&self.stats_live_update);
        let spawned = std::thread::Builder::new()
            .name("otb-sysinfo".to_owned())
            .spawn(move || {
                let _flight = BoolFlightGuard {
                    in_flight: Arc::clone(&loading),
                };
                let info = super::system_info::SystemInfo::read();
                if let Ok(mut guard) = slot.lock() {
                    *guard = Some(info);
                }
                if let Ok(guard) = live_update.lock()
                    && let Some(handle) = guard.as_ref()
                {
                    handle.notify();
                }
            })
            .is_ok();
        if !spawned {
            // The CAS claim above must be handed back, otherwise the missing
            // worker wedges every later ensure call.
            self.system_info_loading.store(false, Ordering::Release);
        }
    }

    /// Samples every System Stats reading and its chart history. Runs on the
    /// widget poll and on each live tick of the open stats flyout, which keeps
    /// the poll from running.
    pub fn sample_stats(&mut self, settings: &DockSettings, now: Instant) {
        let show_cpu = settings.stats_meters & 1 != 0;
        let show_ram = settings.stats_meters & 2 != 0;
        let show_gpu = settings.stats_meters & 16 != 0;
        let show_gpu_temp = settings.stats_meters & 32 != 0;
        let sample_gpu = show_gpu
            || show_gpu_temp
            || settings
                .insight_enabled(opentaskbar_core::settings::WidgetInsight::StatsTemperature);
        (self.cpu_pct, self.ram_pct) = self.stats.sample();
        telemetry::update_system_uptime_string(&mut self.stats_uptime);
        self.sample_top_processes_async(now);
        if sample_gpu
            && let Some((pct, temp)) =
                telemetry::sample_gpu_temp_and_engine(&mut self.gpu_engine_name)
        {
            self.gpu_pct = pct;
            self.gpu_temp_c = temp;
            self.stats.push_gpu_history(pct as f32 / 100.0);
            self.gpu_samples = self.gpu_samples.saturating_add(1);
            self.gpu_misses = 0;
        } else if sample_gpu {
            self.gpu_misses = self.gpu_misses.saturating_add(1);
            if self.gpu_misses >= 5 {
                self.gpu_samples = 0;
                self.gpu_temp_c = None;
                self.gpu_pct = 0;
                self.stats.push_gpu_history(0.0);
            }
        }
        self.update_gpu_thermal(self.gpu_temp_c);
        let gpu_ready = gpu_metrics_visible(self.gpu_samples, self.gpu_misses);
        let cols = u8::from(show_cpu)
            + u8::from(show_ram)
            + u8::from(show_gpu && gpu_ready)
            + u8::from(show_gpu_temp && self.gpu_temp_c.is_some());
        self.stats_col_count = cols.max(1);
    }

    /// Delivers due calendar reminders as native Windows toast notifications.
    pub fn show_due_reminders(&mut self, settings: &DockSettings) {
        for due in self
            .reminders
            .poll_background(SystemTime::now(), reminders::LocalMoment::now)
        {
            let text = due.toast_text(settings.clock_24_hour);
            if !toast::show_info_toast(&text) {
                opentaskbar_core::log::warn("A reminder toast could not be shown");
            }
        }
    }

    /// The dock's once-a-second refresh while a widget flyout holds this
    /// runtime: polls as the dock's own timer would, then hands every chip's
    /// fresh spec to `refresh_all`. The flyout of `open_id` keeps sampling its
    /// own readings, so the poll leaves those out.
    pub fn background_refresh(
        &mut self,
        open_id: &str,
        settings: &DockSettings,
        is_dark: bool,
        refresh_all: &mut dyn FnMut(&ChipSpecSource<'_>),
    ) {
        self.flyout_samples_widget = match open_id {
            "stats" => Some("stats"),
            "netspeed" => Some("netspeed"),
            _ => None,
        };
        self.tick(settings);
        self.flyout_samples_widget = None;
        self.poll_open_insights(open_id, settings);
        let runtime = &*self;
        refresh_all(&|id| runtime.chip_spec(id, settings, is_dark));
    }

    /// Back-off collected on a worse connection says nothing about the service, so any
    /// improvement (link up, portal signed in, VPN connected) retries at once.
    fn note_weather_connectivity(&mut self, reachability: Option<u8>, route: Option<u32>) {
        let level_up = reachability.is_some_and(|current| {
            self.weather_reachability
                .replace(current)
                .is_some_and(|before| current > before)
        });
        // A route that appeared or moved to another interface; losing the route is not one.
        let new_route =
            self.weather_route_sampled && route.is_some() && route != self.weather_route;
        self.weather_route = route;
        self.weather_route_sampled = true;
        if level_up || new_route {
            if self.weather_fail_count > 0 {
                self.weather_fail_count = 0;
                self.weather_retry_at = None;
            }
            for (key, _) in self.weather_extra_fails.drain() {
                self.weather_extra_retry.remove(&key);
            }
        }
    }

    /// Refreshes the poll snapshot. Sampling is per input and TTL-gated: the poll
    /// gate is 1 s while the snapshot TTL is longer, so hover/click bursts and an
    /// open flyout reuse one drive/keyboard reading.
    fn refresh_poll_snapshot(&mut self, need_drives: bool, need_keyboard: bool, now: Instant) {
        let mut snapshot = self
            .poll_snapshot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        snapshot.refresh_shared_for(need_drives, need_keyboard, now);
        // Demand-gating applies to a private snapshot only: the process-wide hub
        // must keep samples that another dock still reads.
        if !self.poll_snapshot_shared {
            snapshot.release_unused(need_drives, need_keyboard);
        }
    }

    /// Refreshes only the keyboard/IME entry in the poll snapshot without
    /// demand-gating (and thus never clearing) cached drive readings on a
    /// private snapshot. Returns whether the displayed code changed.
    fn refresh_keyboard_snapshot(&mut self, now: Instant) -> bool {
        self.refresh_keyboard_snapshot_with(now, |snapshot, now| {
            snapshot.refresh_shared_for(false, true, now);
        })
    }

    fn refresh_keyboard_snapshot_with(
        &mut self,
        now: Instant,
        sample: impl FnOnce(&mut WidgetPollSnapshot, Instant),
    ) -> bool {
        let mut snapshot = self
            .poll_snapshot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous = snapshot.keyboard_code.clone();
        sample(&mut snapshot, now);
        snapshot.keyboard_code != previous
    }

    /// Whether the keyboard poll should use the fast IME cadence (150 ms and
    /// exact timer arming): true only when the keyboard widget is enabled and
    /// the active layout is Japanese.
    fn keyboard_fast_poll_active(&self, settings: &DockSettings) -> bool {
        settings.is_widget_enabled("keyboard")
            && telemetry::is_japanese_keyboard_code(&self.poll_snapshot().keyboard_code)
    }

    /// Delay until the earliest poll deadline, for the dock's widget timer. Returns
    /// `None` when every deadline already passed (the current tick handles those)
    /// or when nothing is scheduled.
    pub fn next_poll_delay(&self, now: Instant) -> Option<Duration> {
        self.poll_deadlines.next_delay(now)
    }

    /// Whether the next poll deadline is an active fast Japanese IME sample.
    pub fn next_poll_is_keyboard(&self, now: Instant, settings: &DockSettings) -> bool {
        self.keyboard_fast_poll_active(settings) && self.poll_deadlines.next_is_keyboard(now)
    }

    /// Keyboard-only sample for animation frames: refreshes the IME code
    /// when its deadline passed and re-arms it, without running the heavy
    /// provider graph, clearing cached drives, or consuming other sources'
    /// deadlines. Returns whether the displayed code changed.
    pub fn tick_keyboard_only(&mut self, settings: &DockSettings) -> bool {
        let now = Instant::now();
        self.tick_keyboard_only_at(settings, now, |snapshot, now| {
            snapshot.refresh_shared_for(false, true, now);
        })
    }

    fn tick_keyboard_only_at(
        &mut self,
        settings: &DockSettings,
        now: Instant,
        sample: impl FnOnce(&mut WidgetPollSnapshot, Instant),
    ) -> bool {
        if !settings.is_widget_enabled("keyboard") {
            return false;
        }
        if !self.poll_deadlines.due(now).contains(PollSource::Keyboard) {
            return false;
        }
        let changed = self.refresh_keyboard_snapshot_with(now, sample);
        let next_ttl = if self.keyboard_fast_poll_active(settings) {
            widget_snapshot::KEYBOARD_POLL_TTL
        } else {
            LIVE_POLL_TTL
        };
        self.poll_deadlines
            .note(PollSource::Keyboard, now + next_ttl);
        changed
    }

    /// Marks every poll source due for the next tick. A settings reload is a
    /// deliberate full rebuild and must not wait for a source's deadline (a retry
    /// deadline would otherwise skip the block that reconciles with the new settings).
    pub fn poll_now(&mut self) {
        self.force_poll = true;
    }

    /// Deadline of one source, computed from the current retry state so a cleared
    /// retry (settings reload, connectivity recovery) is never delayed by a stale
    /// deadline.
    fn next_poll_deadline(&self, source: PollSource, now: Instant) -> Instant {
        match source {
            PollSource::Sensors | PollSource::Feeds => now + LIVE_POLL_TTL,
            PollSource::Media => now + self.media_poll_ttl(),
            PollSource::QuickSettings => now + QUICK_SETTINGS_POLL_TTL,
            PollSource::Brightness => now + BRIGHTNESS_POLL_TTL,
            PollSource::Keyboard => now + widget_snapshot::KEYBOARD_POLL_TTL,
            PollSource::Bluetooth => now + BLUETOOTH_EVENT_POLL_TTL,
            PollSource::Weather => self
                .weather_retry_at
                .into_iter()
                .chain(self.weather_extra_retry.values().copied())
                .min()
                .unwrap_or(now + LIVE_POLL_TTL),
            PollSource::Prayer => {
                let mut at = self.prayer_retry_at.unwrap_or(now + LIVE_POLL_TTL);
                if let Some(secs) = telemetry::now_unix_sec() {
                    at = at.min(now + Duration::from_secs((60 - secs % 60) as u64));
                }
                if let Some(extra) = self.prayer_extra_retry.values().min() {
                    at = at.min(*extra);
                }
                at
            }
        }
    }

    /// Re-arms the state-dependent sources before deciding what is due.
    ///
    /// Only ever moves a deadline *earlier*: a retry instant that was cleared or
    /// set (settings reload, connectivity recovery, a failed fetch) must not be
    /// delayed by a stale deadline, but a source without a pending retry keeps
    /// the deadline [`Self::advance_poll_deadlines`] set after its last run -
    /// re-arming it here would push it past `now` before [`PollDeadlines::due`]
    /// is asked, so the source would never run at all.
    fn sync_poll_deadlines(&mut self, now: Instant) {
        for source in [
            PollSource::Weather,
            PollSource::Prayer,
            PollSource::Bluetooth,
        ] {
            let at = self.next_poll_deadline(source, now);
            self.poll_deadlines.note_min(source, at);
        }
    }

    /// Re-arms every source that ran in this tick.
    fn advance_poll_deadlines(&mut self, due: PollDue, now: Instant, settings: &DockSettings) {
        for source in PollSource::ALL {
            if due.contains(source) {
                // Fast IME cadence applies only when the keyboard widget is
                // enabled and a Japanese layout is active.
                let at = if source == PollSource::Keyboard
                    && !self.keyboard_fast_poll_active(settings)
                {
                    now + LIVE_POLL_TTL
                } else {
                    self.next_poll_deadline(source, now)
                };
                self.poll_deadlines.note(source, at);
            }
        }
    }

    fn media_poll_ttl(&self) -> Duration {
        let playing = self
            .media_session
            .lock()
            .is_ok_and(|session| session.playing && !session.title.is_empty());
        if playing {
            MEDIA_PLAYING_POLL_TTL
        } else {
            MEDIA_POLL_TTL
        }
    }

    /// Cached expensive chip inputs (drives / keyboard layout). Readers lock
    /// only for the short field read; the poll gate refreshes it.
    pub fn poll_snapshot(&self) -> std::sync::MutexGuard<'_, WidgetPollSnapshot> {
        self.poll_snapshot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whether a decorative remote source may fetch: connectivity allows it and the dock is
    /// not completely hidden.
    #[must_use]
    pub(crate) fn decorative_fetch_allowed(remote_allowed: bool, hidden: bool) -> bool {
        remote_allowed && !hidden
    }

    pub fn tick(&mut self, settings: &DockSettings) {
        self.tick_inner(settings, true, false);
    }

    /// Animation-frame variant of [`Self::tick`]: advances timers, chip widths and the
    /// media timeline, but never runs the heavy telemetry poll. Animation ticks (media
    /// progress, hover, the battery wave) must not shorten the poll interval.
    pub fn tick_animation(&mut self, settings: &DockSettings) {
        self.tick_inner(settings, false, false);
    }

    /// Fully hidden dock: the heavy refresh still runs so data is fresh on reveal,
    /// but probes that only feed invisible chips (wireless HID/BLE bursts) are skipped.
    pub fn tick_hidden(&mut self, settings: &DockSettings) {
        self.tick_inner(settings, true, true);
    }

    fn tick_inner(&mut self, settings: &DockSettings, heavy: bool, hidden: bool) {
        if self.is_preview() {
            // Isolated preview runtimes never poll hardware, network, COM,
            // reminders, developer feeds, custom widgets, or screen time.
            let _ = (settings, heavy, hidden);
            return;
        }
        // Requests started from here are scheduled polls, which may wait while offline.
        let _background = opentaskbar_platform::connectivity::background_scope(true);
        self.tick_timers(settings);
        let now = self.last_tick;
        let startup_elapsed = now.saturating_duration_since(self.startup_at);

        let media_enabled = settings.is_widget_enabled("media");
        let need_media = media_enabled
            || (settings.is_widget_enabled(telemetry::SOCIAL_YOUTUBE_ID)
                && telemetry::social_is_configured(
                    telemetry::SOCIAL_YOUTUBE_ID,
                    &settings.youtube_channel_id,
                ));
        // Keep `media_timeline` synchronized with async SMTC event updates even
        // between 1 s poll ticks so `media_snapshot()` never observes an identity lag.
        // Only this part must run on every tick (animation frames included); the
        // housekeeping and provider blocks below are poll work.
        if need_media {
            self.sync_media_timeline();
            self.drain_media_seek();
        }

        // `refresh_widgets` also runs on hover/click and animation ticks; each poll
        // group below runs only when its own deadline passed, and the dock arms one
        // widget timer for the earliest deadline instead of a fixed 2 s tick.
        self.sync_poll_deadlines(now);
        let due = if !heavy {
            // Animation frames repaint from current state; the heavy poll stays on
            // the widget timer.
            PollDue::default()
        } else if std::mem::take(&mut self.force_poll) {
            PollDue::all()
        } else {
            self.poll_deadlines.due(now)
        };
        if !due.any() {
            return;
        }
        // IME-only tick: refresh just the keyboard code and re-arm, without
        // running the whole provider graph or clearing cached drives.
        if due == PollDue::only(PollSource::Keyboard) {
            if settings.is_widget_enabled("keyboard") {
                self.refresh_keyboard_snapshot(now);
            }
            self.advance_poll_deadlines(due, now, settings);
            return;
        }

        self.show_due_reminders(settings);
        self.sync_lazy_subsystems(settings);

        let need_drives = settings.is_widget_enabled("storage");
        let need_keyboard = settings.is_widget_enabled("keyboard");
        // A shared hub keeps samples another dock still reads; a private snapshot
        // is demand-gated immediately.
        if !self.poll_snapshot_shared {
            self.poll_snapshot()
                .release_unused(need_drives, need_keyboard);
        }
        if !need_keyboard {
            self.keyboard_override = None;
        }
        if !need_media {
            telemetry::clear_media_session(&self.media_session);
            self.media_timeline = MediaTimeline::default();
            self.media_seek.reset();
            self.last_media_session_identity.clear();
            self.cancel_media_drag();
        }
        if !media_enabled || !settings.media_waveform_enabled() {
            media_ext::release_audio_meter_cache();
        }

        // Keep dynamic settings-driven chip widths current even between sensor poll ticks.
        self.clock_width = clock_width_dips(settings);
        self.weather_width = weather_width_dips_for(settings);
        let prayer_compact = setting_bool(settings, "PrayerCompactMode", false)
            || opentaskbar_core::settings::resolve_widget_density(settings, "prayer")
                == WidgetDensityMode::Compact;
        let prayer_hours = setting_bool(settings, telemetry::PRAYER_COUNTDOWN_HOURS_SETTING, false);
        self.prayer_width = prayer_width_dips_for(prayer_compact, prayer_hours);
        self.brightness_width = brightness_width_dips(settings.brightness_show_percent());
        self.netspeed_width = netspeed_width_dips_for_settings(settings);
        let storage_primary_only = setting_bool(settings, "StorageCompactMode", false);
        let storage_density_compact =
            opentaskbar_core::settings::resolve_widget_density(settings, "storage")
                == WidgetDensityMode::Compact;
        let storage_all_count = self.poll_snapshot().fixed_drives().len();
        let storage_shown_count =
            if settings.normalized_storage_drive_filter().is_some() || storage_primary_only {
                storage_all_count.min(1)
            } else {
                storage_all_count.min(3)
            };
        self.storage_width = storage_width_dips_for_appearance(
            settings.storage_appearance,
            storage_shown_count,
            storage_all_count,
            storage_primary_only,
            storage_density_compact,
        );
        if settings.is_widget_enabled("focus") {
            self.focus.with_mut(|s| s.sync_from_settings(settings));
            self.sync_focus_mirrors();
        }

        // Apply a settings reload that turned widgets off: drop their caches, artwork `Arc`s and
        // large allocations on this tick instead of keeping them resident until the next
        // restart. The fingerprint compare is allocation-free, so animation frames pay nothing.
        let fingerprint = Self::widget_toggles_fingerprint(settings);
        if self.release_fingerprint != Some(fingerprint) {
            self.release_fingerprint = Some(fingerprint);
            self.release_disabled_widget_state(settings);
        }

        // Developer feeds poll every 5 min; keeping the periodic check on the Feeds
        // deadline avoids locking `FEEDS` on hover, click, and animation ticks.
        if due.contains(PollSource::Feeds) {
            super::developer::poll(settings, false);
            if settings.is_widget_enabled("quicknotes")
                || settings.is_widget_enabled("todo")
                || settings.is_widget_enabled("filedrop")
                || settings.is_widget_enabled("clipboardhistory")
            {
                self.load_local_widget_store();
            } else if let Ok(mut store) = self.local_widget_store.lock() {
                store.unload();
            }
        }
        // Do not hand confirmed-offline automatic polls to workers. This keeps their caches and
        // retry state untouched, so the first online tick follows the normal scheduler. The
        // query is lazy because local-only ticks must not sample the routing table. The hidden
        // dock's refresh also defers every remote fetch to the reveal poll.
        let defer_remote_fetch = self.defer_remote_fetch;
        let remote_fetch_allowed = std::cell::OnceCell::new();
        let allow_remote_fetch = || {
            !defer_remote_fetch
                && *remote_fetch_allowed
                    .get_or_init(|| !opentaskbar_platform::connectivity::is_offline())
        };
        // A completely hidden dock skips sources with no alert semantics: nothing is on
        // screen, and the reveal path refreshes immediately. Alert-bearing sources keep
        // polling so their notifications stay timely.
        let remote_fetch_paused = self.remote_fetch_paused;
        let allow_decorative_fetch =
            || Self::decorative_fetch_allowed(allow_remote_fetch(), remote_fetch_paused);
        if self.poll_snapshot_shared && settings.is_widget_enabled("clock") {
            telemetry::holidays::poll(settings.calendar, false, allow_decorative_fetch);
        }
        // Single cached read of the expensive chip inputs. Every renderer below (including the
        // 144 Hz animation path) reads this snapshot instead of touching the disk / locale APIs.
        if due.contains(PollSource::Sensors) {
            self.refresh_poll_snapshot(need_drives, need_keyboard, now);
            if need_keyboard {
                let _ = self.cached_keyboard_layouts();
            }
            let storage_all_count = self.poll_snapshot().fixed_drives().len();
            let storage_shown_count =
                if settings.normalized_storage_drive_filter().is_some() || storage_primary_only {
                    storage_all_count.min(1)
                } else {
                    storage_all_count.min(3)
                };
            self.storage_width = storage_width_dips_for_appearance(
                settings.storage_appearance,
                storage_shown_count,
                storage_all_count,
                storage_primary_only,
                storage_density_compact,
            );
        }

        // User widgets are polled on the Feeds deadline; each sidecar applies its
        // own `pollSeconds` throttle and does its I/O on a bounded request worker.
        if due.contains(PollSource::Feeds) {
            for widget in custom_widgets::descriptors_arc().iter() {
                if settings.is_widget_enabled(widget.id.as_ref()) {
                    custom_widgets::poll_widget(widget.id.as_ref(), settings);
                }
            }
        }

        if due.contains(PollSource::Sensors)
            && settings.is_widget_enabled("stats")
            && self.flyout_samples_widget != Some("stats")
        {
            self.sample_stats(settings, now);
        }
        if due.contains(PollSource::Sensors)
            && (settings.is_widget_enabled("audio")
                || settings.is_widget_enabled("media")
                || settings.is_widget_enabled("quicksettings"))
        {
            let audio = telemetry::audio_snapshot(telemetry::AudioFetch::State, None);
            (self.audio_vol, self.audio_muted) = audio.audio;
        }
        if due.contains(PollSource::Brightness) && settings.is_widget_enabled("brightness") {
            let mut last_poll = self
                .last_brightness_poll
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if last_poll.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(30)) {
                *last_poll = Some(now);
                drop(last_poll);
                self.brightness
                    .refresh_async(false, Some(self.brightness_live_notify_cb()));
            }
        }
        if due.contains(PollSource::Sensors) && settings.is_widget_enabled("screentime") {
            self.tick_screen_time(settings, now);
        }
        if due.contains(PollSource::Media) && need_media {
            telemetry::refresh_media_session(&self.media_session, false);
            let playing = self.sync_media_timeline();
            if !playing {
                media_ext::release_audio_meter_cache();
            }
            if media_enabled && settings.media_lyrics_enabled() {
                let _ = self.current_lyric_line(settings);
            }
        }
        if due.contains(PollSource::Sensors)
            && settings.is_widget_enabled("netspeed")
            && self.flyout_samples_widget != Some("netspeed")
        {
            self.sample_net_speed_with_interval(Duration::from_secs(
                settings.net_speed_poll_interval_seconds(),
            ));
            self.net_monitor.sync(
                now,
                setting_bool(settings, NET_SPEED_PER_APP_SETTING, false),
            );
        }
        if due.contains(PollSource::Sensors) {
            self.poll_insights(
                settings,
                crate::insights::PollContext {
                    now,
                    remote_allowed: allow_decorative_fetch(),
                },
            );
        }
        if due.contains(PollSource::Weather) && settings.is_widget_enabled("weather") {
            if self.weather_fail_count > 0 || !self.weather_extra_fails.is_empty() {
                self.note_weather_connectivity(
                    opentaskbar_platform::connectivity::reachability(),
                    opentaskbar_platform::connectivity::route_interface(),
                );
            }
            // A new district counts as a new location too, so it is fetched at
            // once instead of after the 2-30 minute retry interval.
            let location = telemetry::weather_request_key(
                &settings.weather_city,
                settings.weather_place.as_ref(),
            );
            if !self.weather_last_city.eq_ignore_ascii_case(&location) {
                self.weather_last_city = location;
                self.weather_retry_at = None;
                self.weather_fail_count = 0;
            }
            let can_fetch = self.weather_retry_at.is_none_or(|at| now >= at);
            if can_fetch && allow_decorative_fetch() {
                let had_data = self.weather.lock().is_ok_and(|g| !g.temp_c.is_empty());
                telemetry::refresh_weather(
                    &self.weather,
                    &settings.weather_city,
                    settings.weather_place.as_ref(),
                    false,
                );
                self.weather_retry_at =
                    Some(now + weather_retry_delay(had_data, &mut self.weather_fail_count));
            }
            // Extra cities: same per-location retry shape, bounded by the cap.
            let extras = settings.weather_extra_cities();
            if extras.is_empty() {
                self.weather_extra
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clear();
                self.weather_extra_retry.clear();
                self.weather_extra_fails.clear();
            } else {
                let wanted: std::collections::HashSet<String> =
                    extras.iter().map(|c| c.to_lowercase()).collect();
                self.weather_extra
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .retain(|key, _| wanted.contains(key));
                self.weather_extra_retry
                    .retain(|key, _| wanted.contains(key));
                self.weather_extra_fails
                    .retain(|key, _| wanted.contains(key));
                let mut batch: Vec<(String, Arc<Mutex<telemetry::WeatherCache>>)> = Vec::new();
                for city in extras {
                    let key = city.to_lowercase();
                    let due = self
                        .weather_extra_retry
                        .get(&key)
                        .is_none_or(|at| now >= *at);
                    if due && allow_decorative_fetch() {
                        let cache = self.weather_cache_for_city(settings, &city);
                        let had_data = cache.lock().is_ok_and(|g| !g.temp_c.is_empty());
                        let mut fails = self.weather_extra_fails.remove(&key).unwrap_or(0);
                        let delay = weather_retry_delay(had_data, &mut fails);
                        if fails > 0 {
                            self.weather_extra_fails.insert(key.clone(), fails);
                        }
                        self.weather_extra_retry.insert(key, now + delay);
                        batch.push((city, cache));
                    }
                }
                // One worker and one forecast request serve every extra city.
                if !batch.is_empty() {
                    telemetry::refresh_weather_extra_batch(&batch);
                }
            }
        }
        if due.contains(PollSource::Feeds)
            && settings.is_widget_enabled("twitch")
            && allow_remote_fetch()
        {
            // `refresh_twitch` is a no-op while unconfigured, cooling down, or inside the
            // three-minute interval, so an idle enabled widget performs no network at all.
            telemetry::refresh_twitch(&self.twitch, &twitch_channels(settings), false);
        }
        if due.contains(PollSource::Feeds)
            && settings.is_widget_enabled("currency")
            && allow_decorative_fetch()
            && startup_phase_open("currency", startup_elapsed)
        {
            self.refresh_currency_pairs(settings, false);
        }
        if due.contains(PollSource::Feeds) && settings.is_widget_enabled("crypto") {
            let force = self.take_day_change_request();
            if force || allow_decorative_fetch() {
                // A forced fetch answers a card the user opened.
                let _scope = opentaskbar_platform::connectivity::background_scope(!force);
                telemetry::refresh_crypto(
                    &self.crypto,
                    &settings.crypto_watchlist(),
                    &settings.crypto_quote(),
                    settings.crypto_refresh_minutes(),
                    settings.crypto_period_hours(),
                    force,
                    self.dock_card_widget == Some("crypto")
                        || crate::island_quotes::island_quote_enabled(settings, "crypto"),
                );
            }
        }
        if due.contains(PollSource::Feeds)
            && (settings.is_widget_enabled("stockmarket")
                || super::stock_market::island_stock_list_enabled(settings))
            && allow_decorative_fetch()
            && startup_phase_open("stockmarket", startup_elapsed)
        {
            self.refresh_stock_market_symbols(settings, false);
        }
        if due.contains(PollSource::Feeds) && settings.is_widget_enabled("gitstatus") {
            self.poll_git_status(settings, false);
        }
        if due.contains(PollSource::Feeds)
            && settings.is_widget_enabled("githubactivity")
            && allow_remote_fetch()
            && startup_phase_open("githubactivity", startup_elapsed)
        {
            self.poll_github_activity(settings, false);
            self.poll_github_activity_review_alerts(settings);
        }
        if due.contains(PollSource::Feeds)
            && settings.is_widget_enabled("email")
            && allow_remote_fetch()
            && startup_phase_open("email", startup_elapsed)
        {
            telemetry::refresh_email_activity(
                &self.email_activity,
                &settings.email_client_id(),
                &settings.google_email_client_id(),
                settings.email_credential_revision(),
                settings.email_refresh_minutes(),
                false,
            );
        }
        if due.contains(PollSource::Feeds)
            && settings.is_widget_enabled("kick")
            && allow_remote_fetch()
        {
            // `refresh_kick_with_notify` is a no-op while unconfigured, cooling down, or
            // inside the three-minute interval, so an idle enabled widget performs no network.
            let live_slot = Arc::clone(&self.kick_live_update);
            telemetry::refresh_kick_with_notify(
                &self.kick,
                &kick_channels(settings),
                false,
                Some(move || {
                    if let Ok(slot) = live_slot.lock()
                        && let Some(handle) = slot.as_ref()
                    {
                        handle.notify();
                    }
                }),
            );
        }
        if due.contains(PollSource::Prayer)
            && let Some(key) = self.prayer_key(settings)
            && let Some(now_sec) = telemetry::now_unix_sec()
        {
            let key_fingerprint = key.fingerprint();
            if self.prayer_last_key.as_deref() != Some(key_fingerprint.as_str()) {
                // Location or method change: invalidate any in-flight worker for the old
                // selection, reload the matching disk cache and re-arm the reminders.
                self.prayer_last_key = Some(key_fingerprint);
                self.pending_prayer_reminder = None;
                // Read the cache before taking the mutex: the worker commits through
                // the same lock, so a cold disk read must not hold it.
                let cached =
                    telemetry::PrayerRuntime::read_disk_cache(telemetry::PrayerStore::Legacy, &key);
                let mut guard = self
                    .prayer
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.generation = guard.generation.wrapping_add(1);
                guard.release();
                guard.apply_disk_cache(cached);
                self.prayer_retry_at = None;
                guard.reset_reminder_baseline();
            }
            let mut guard = self
                .prayer
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if guard.reminder_lead
                != settings
                    .prayer_reminder_enabled
                    .then_some(settings.prayer_reminder_lead_minutes)
            {
                guard.reset_reminder_baseline();
                guard.reminder_lead = settings
                    .prayer_reminder_enabled
                    .then_some(settings.prayer_reminder_lead_minutes);
            }
            if guard.display_minute_due(now_sec) {
                // Before tomorrow's Fajr the current period is yesterday's Isha: keep its
                // instant so the pre-Fajr progress track has a real denominator.
                if let Some(cache) = guard.cache.as_ref().filter(|c| c.is_valid()) {
                    let fajr1 = cache.days[1].u[telemetry::PrayerPeriod::Fajr.index()];
                    if now_sec.div_euclid(60) >= cache.days[0].u[5]
                        && now_sec.div_euclid(60) < fajr1
                    {
                        guard.prior_isha_utc_min =
                            Some(cache.days[0].u[telemetry::PrayerPeriod::Isha.index()]);
                    }
                }
                // Automatic retrieval budget: one transaction while no valid pair can
                // serve the next event (startup or both days exhausted), with the same
                // 2-minute back-off as Weather while offline. The worker's attempt stamps
                // keep the real network cost at one fetch per new city date.
                let refresh = !guard.in_flight
                    && self.prayer_retry_at.is_none_or(|at| now >= at)
                    && guard.cache.as_ref().is_none_or(|cache| {
                        telemetry::prayer_city_today(Some(&cache.tz), now_sec, cache.isha_offset())
                            .is_none_or(|today| today != cache.days[0].d)
                    });
                // Reminder delivery: the first observation only initializes the crossing
                // baseline, and each event is consumed exactly once even when the island
                // cannot show it (Focus Mode or disabled island).
                if settings.prayer_reminder_enabled
                    && guard.consume_reminder_baseline()
                    && let Some(cache) = guard.cache.as_ref().filter(|c| c.is_valid())
                    && let Some((period, event_utc_sec)) = telemetry::prayer_reminder_due(
                        cache,
                        now_sec,
                        settings.prayer_reminder_lead_minutes,
                        guard.last_reminder,
                    )
                {
                    let offset_min = cache.days.iter().find_map(|day| {
                        let (utc_min, offset) = day.event(period);
                        (utc_min * 60 == event_utc_sec).then_some(offset)
                    });
                    self.pending_prayer_reminder = Some(telemetry::PendingPrayerReminder {
                        period,
                        event_utc_sec,
                        offset_min: offset_min.or_else(|| cache.isha_offset()).unwrap_or(0),
                        lead_minutes: settings.prayer_reminder_lead_minutes,
                    });
                    guard.last_reminder = Some((event_utc_sec, period));
                }
                drop(guard);
                if refresh && allow_remote_fetch() {
                    telemetry::request_prayer_refresh(
                        &self.prayer,
                        key,
                        false,
                        &self.prayer_live_update,
                    );
                    self.prayer_retry_at = Some(now + std::time::Duration::from_secs(120));
                }
            }
        }
        // Extra prayer locations: each polls its own runtime, failures stay local.
        if due.contains(PollSource::Prayer)
            && settings.is_widget_enabled("prayer")
            && let Some(now_sec) = telemetry::now_unix_sec()
        {
            let extras = settings.prayer_extra_locations();
            if extras.is_empty() {
                if let Some(cache) = std::sync::LazyLock::get(&self.prayer_extra) {
                    cache
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .clear();
                }
                self.prayer_extra_retry.clear();
            } else {
                let mut wanted = std::collections::HashSet::new();
                for (country, city) in extras {
                    let key = telemetry::PrayerRefreshKey::new(
                        &country,
                        &city,
                        settings.prayer_method_id(),
                    );
                    let fingerprint = key.fingerprint();
                    wanted.insert(fingerprint.clone());
                    let runtime = self.prayer_extra_runtime(&key);
                    let due = self
                        .prayer_extra_retry
                        .get(&fingerprint)
                        .is_none_or(|at| now >= *at);
                    let needs = due && {
                        let guard = runtime
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        !guard.in_flight
                            && guard.cache.as_ref().is_none_or(|cache| {
                                telemetry::prayer_city_today(
                                    Some(&cache.tz),
                                    now_sec,
                                    cache.isha_offset(),
                                )
                                .is_none_or(|today| today != cache.days[0].d)
                            })
                    };
                    if needs && allow_remote_fetch() {
                        telemetry::request_prayer_refresh(
                            &runtime,
                            key,
                            false,
                            &self.prayer_live_update,
                        );
                        self.prayer_extra_retry
                            .insert(fingerprint, now + std::time::Duration::from_secs(120));
                    }
                }
                self.prayer_extra
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .retain(|key, _| wanted.contains(key));
                self.prayer_extra_retry
                    .retain(|key, _| wanted.contains(key));
            }
        }
        if due.contains(PollSource::Prayer)
            && self.prayer_last_key.is_some()
            && settings.prayer_location().is_none()
        {
            let mut guard = self
                .prayer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.release();
            guard.generation = guard.generation.wrapping_add(1);
            drop(guard);
            self.prayer_last_key = None;
            self.pending_prayer_reminder = None;
        }
        if due.contains(PollSource::Feeds)
            && settings.is_widget_enabled("markets")
            && allow_decorative_fetch()
        {
            let symbols = settings.markets_symbols();
            telemetry::request_markets_refresh(
                &self.markets,
                &symbols,
                false,
                &self.markets_live_update,
            );
        }
        if due.contains(PollSource::Bluetooth) && settings.is_widget_enabled("bluetoothbattery") {
            // Wireless HID/GATT probes can take up to PROVIDER_TIMEOUT (1.2 s), so keep polling
            // strictly off the UI thread. This tick is the single refresh clock: the worker
            // always performs a real poll (the platform aggregate reuse window is bypassed).
            // The poll timestamp is process-wide so two docks do not each poll every interval.
            // A fully hidden dock shows no chip, so it skips the burst and leaves the
            // timestamp stale: the reveal tick polls at once, and device changes still
            // set their pending flag (consumed by the next visible tick).
            let poll_secs = wireless_poll_secs(settings);
            let mut last_poll = self
                .last_wb_poll
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let elapsed = last_poll.map(|t| now.saturating_duration_since(t));
            let refresh = if hidden {
                // The hidden dock skips the probe burst; the reveal polls immediately.
                None
            } else {
                // A pending device/GATT notification is only consumed once it can act
                // (the 2 s floor keeps notification bursts from probing continuously).
                let event_pending = elapsed.is_none_or(|e| e >= Duration::from_secs(2))
                    && wireless_battery::take_bluetooth_change_pending();
                wireless_poll_action(elapsed, poll_secs, event_pending)
            };
            if refresh.is_some() {
                *last_poll = Some(now);
            }
            drop(last_poll);
            if let Some(force) = refresh {
                self.spawn_wireless_refresh(settings, force);
            }
            let devices = self.bluetooth_chip_devices(settings);
            let appearance = settings.wireless_battery_appearance.resolved();
            let tier = opentaskbar_ui::chip_spec::WirelessBatterySizeTier::from_shelf_dips(
                opentaskbar_ui::layout::size_profile(settings).shelf,
            );
            self.bt_width =
                opentaskbar_ui::chip_spec::bluetooth_chip_width_dips(appearance, tier, &devices);
            let ignored = setting_string_list(settings, "IgnoredWirelessDevices");

            let global_threshold = setting_i64(
                settings,
                "WirelessBatteryLowThreshold",
                i64::from(settings.wireless_battery_low_threshold.max(0)),
            )
            .max(0) as u32;
            if let Ok(cache) = self.bt_battery.lock() {
                let alerts = evaluate_wireless_low_battery_alerts(
                    &cache.devices,
                    &ignored,
                    global_threshold,
                    &settings.wireless_battery_device_alerts,
                    &mut self.notified_low_bt,
                    now,
                );
                for (_, name, percent) in alerts {
                    let msg = loc::t(
                        loc::Key::WirelessBatteryLowToast.args(&[&name, &percent.to_string()]),
                    );
                    let _ = toast::show_info_toast(&msg);
                }
            }
        }
        if due.contains(PollSource::QuickSettings)
            && settings.is_widget_enabled("quicksettings")
            && self
                .last_night_light_check
                .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(2))
        {
            self.last_night_light_check = Some(now);
            self.night_light_on = telemetry::read_night_light().unwrap_or(self.night_light_on);
            // C4: platform::radio::{state,set}, WinRT Radio control.
            self.wifi_on = opentaskbar_platform::radio::state("wifi");
            self.bluetooth_on = opentaskbar_platform::radio::state("bluetooth");
            // Reconcile a previous toggle: access denied has no refresh at all, a failed write
            // leaves a refresh but the state does not match the requested target (reference ChangeResult).
            if let Some(target) = self.wifi_target.take()
                && self.wifi_on != target
            {
                self.radio_failed = true;
                self.radio_denied = opentaskbar_platform::radio::last_refresh().is_none();
            }
            if let Some(target) = self.bluetooth_target.take()
                && self.bluetooth_on != target
            {
                self.radio_failed = true;
                self.radio_denied = opentaskbar_platform::radio::last_refresh().is_none();
            }
            self.radio_loading = false;
        }
        if due.contains(PollSource::Sensors) {
            if settings.is_widget_enabled("battery") {
                let b = self.battery_info();
                self.battery_charging = b.has_battery && b.charging;
            } else {
                self.battery_charging = false;
            }
        }
        for ai in telemetry::AI_PROVIDERS {
            if due.contains(PollSource::Feeds)
                && settings.is_widget_enabled(ai.id)
                && allow_remote_fetch()
                && startup_phase_open(ai.id, startup_elapsed)
            {
                telemetry::refresh_ai_provider(&self.ai_usage, ai.id, false);
                // Full detail is expensive and only consumed by the expanded island card:
                // keep the cheap summary poll above, fetch the payload while it is shown.
                if self.ai_full_refresh_wanted(ai.id, now) {
                    self.refresh_ai_full(ai.id);
                }
            }
        }
        for provider in telemetry::ANALYTICS_PROVIDERS {
            if due.contains(PollSource::Feeds)
                && settings.is_widget_enabled(provider.id)
                && allow_remote_fetch()
            {
                self.refresh_analytics_provider(provider.id, settings, false);
            }
        }
        if due.contains(PollSource::Feeds)
            && settings.is_widget_enabled(telemetry::SOCIAL_YOUTUBE_ID)
            && allow_remote_fetch()
        {
            telemetry::refresh_youtube(&self.social, &settings.youtube_channel_id, false);
        }
        for (platform, handle) in [
            (
                telemetry::SocialFollowerPlatform::Twitch,
                settings.social_twitch_handle.as_str(),
            ),
            (
                telemetry::SocialFollowerPlatform::Kick,
                settings.social_kick_handle.as_str(),
            ),
            (
                telemetry::SocialFollowerPlatform::Instagram,
                settings.social_instagram_handle.as_str(),
            ),
            (
                telemetry::SocialFollowerPlatform::X,
                settings.social_x_handle.as_str(),
            ),
        ] {
            if due.contains(PollSource::Feeds)
                && settings.is_widget_enabled(platform.widget_id())
                && allow_remote_fetch()
            {
                telemetry::refresh_social_follower(&self.social, platform, handle, false);
            }
        }
        self.advance_poll_deadlines(due, now, settings);
    }

    /// A dock tick while the dock is fully hidden: timers, reminders, provider
    /// schedules and the island hand-off keep advancing, but no remote fetch is
    /// started. The reveal path polls right away instead.
    pub fn tick_while_hidden(&mut self, settings: &DockSettings) {
        self.defer_remote_fetch = true;
        // Same hidden flag as [`Self::tick_hidden`], so probes that only feed
        // invisible chips are skipped on the production hidden path too.
        self.tick_inner(settings, true, true);
        self.defer_remote_fetch = false;
    }

    /// Triggers an opt-in background refresh for one Developer analytics widget and wakes
    /// any open live flyout on completion. Sends zero network traffic while unconfigured.
    pub fn refresh_analytics_provider(
        &self,
        provider_id: &str,
        settings: &DockSettings,
        force: bool,
    ) -> bool {
        let live_update = Arc::clone(&self.analytics_live_update);
        telemetry::refresh_analytics_provider_with(
            &self.analytics,
            provider_id,
            settings,
            force,
            move || {
                if let Ok(slot) = live_update.lock()
                    && let Some(handle) = slot.as_ref()
                {
                    handle.notify();
                }
            },
        )
    }

    /// Fetches the analytics flyout's selected period in the background when it is stale.
    pub fn refresh_analytics_period(
        &self,
        provider_id: &str,
        period: telemetry::AnalyticsPeriod,
        settings: &DockSettings,
        force: bool,
    ) -> bool {
        let live_update = Arc::clone(&self.analytics_live_update);
        telemetry::refresh_analytics_period_with(
            &self.analytics,
            provider_id,
            period,
            settings,
            force,
            move || {
                if let Ok(slot) = live_update.lock()
                    && let Some(handle) = slot.as_ref()
                {
                    handle.notify();
                }
            },
        )
    }

    /// Time since the battery charging wave started, which drives its phase.
    pub fn battery_wave_elapsed(&self) -> Duration {
        self.battery_anim_start.elapsed()
    }

    /// Returns `true` when any dock widget needs a 15 FPS animation tick (e.g. reference Battery charging wave).
    pub fn needs_animation_tick(&self, settings: &DockSettings) -> bool {
        self.needs_animation_tick_with_os(
            settings,
            opentaskbar_platform::win32_helpers::client_area_animations_enabled(),
        )
    }

    /// Pure variant of [`Self::needs_animation_tick`] taking the OS reduced-motion preference explicitly.
    pub fn needs_animation_tick_with_os(
        &self,
        settings: &DockSettings,
        os_animations: bool,
    ) -> bool {
        resolve_motion_policy(
            settings.animations_enabled,
            settings.focus_mode,
            os_animations,
        )
        .allows_motion()
            && settings.is_widget_enabled("battery")
            // Only the original battery chip draws the wave.
            && settings.chip_look("battery").is_original()
            && self.battery_charging
    }

    pub fn cycle_keyboard_layout(&mut self, forward: bool) {
        if let Some(code) = telemetry::cycle_keyboard_layout(forward, self.keyboard_target_hwnd) {
            self.keyboard_override = Some((code, Instant::now()));
        }
    }

    pub fn current_keyboard_code(&self) -> String {
        if let Some((ref code, at)) = self.keyboard_override
            && at.elapsed().as_millis() < 450
        {
            return code.clone();
        }
        // Cached by `tick` behind the 1 s poll gate; a freshly booted runtime falls back once.
        let cached = self.poll_snapshot().keyboard_code.clone();
        if cached.is_empty() {
            if self.is_preview() {
                "–".to_owned()
            } else {
                active_keyboard_code()
            }
        } else {
            cached
        }
    }

    /// Default width of an island page. The island always paints the original clock and
    /// media chips, so their dock appearance must not size it.
    pub fn island_width_dips(&self, id: &str, settings: &DockSettings) -> f32 {
        match canonical_widget_id(id) {
            "clock" => crate::registry::clock_width_dips_for(
                settings,
                opentaskbar_core::settings::ClockAppearance::Original,
            ),
            "media" => opentaskbar_ui::media_style::media_chip_width_dips(
                opentaskbar_core::settings::MediaChipStyle::Original,
                settings.media_title_width(),
                true,
            ),
            _ => self.widget_width_dips_with_settings(id, settings),
        }
    }

    /// [`Self::island_width_dips`] scaled like a dock chip of the same `density`.
    pub fn island_width_dips_for_density(
        &self,
        id: &str,
        settings: &DockSettings,
        density: f32,
    ) -> f32 {
        scale_width_for_density(id, settings, density, self.island_width_dips(id, settings))
    }

    /// Computes dynamic width directly from `settings` without waiting for the next `tick`.
    pub fn widget_width_dips_with_settings(&self, id: &str, settings: &DockSettings) -> f32 {
        let canonical = if custom_widgets::is_custom(id) {
            id
        } else {
            canonical_widget_id(id)
        };
        match canonical {
            "clock" => clock_width_dips(settings),
            "weather" => weather_width_dips_for(settings),
            "prayer" => {
                let compact =
                    opentaskbar_core::settings::resolve_widget_density(settings, "prayer")
                        == WidgetDensityMode::Compact;
                let hours =
                    setting_bool(settings, telemetry::PRAYER_COUNTDOWN_HOURS_SETTING, false);
                prayer_width_dips_for(compact, hours)
            }
            "netspeed" => netspeed_width_dips_for_settings(settings),
            "brightness" => brightness_width_dips(settings.brightness_show_percent()),
            "media" => opentaskbar_ui::media_style::media_chip_width_dips(
                settings.media_chip_style(),
                settings.media_title_width(),
                self.has_media_title(),
            ),
            "dayprogress" | "weekprogress" | "monthprogress" | "yearprogress" => {
                period_progress_width_dips(settings.period_progress_chip_mode(canonical))
            }
            "stats" => {
                let appearance = settings.stats_appearance.resolved();
                if appearance.is_original() {
                    stats_width_dips(self.stats_col_count)
                } else {
                    let show_cpu = settings.stats_meters & 1 != 0;
                    let show_ram = settings.stats_meters & 2 != 0;
                    let show_gpu = settings.stats_meters & 16 != 0;
                    let show_gpu_temp = settings.stats_meters & 32 != 0;
                    let gpu_ready = gpu_metrics_visible(self.gpu_samples, self.gpu_misses);
                    let meters =
                        u8::from(show_cpu) + u8::from(show_ram) + u8::from(show_gpu && gpu_ready);
                    let has_temp = show_gpu_temp && self.gpu_temp_c.is_some();
                    stats_width_dips_for_appearance(appearance, meters.max(1), has_temp)
                }
            }
            "storage" => {
                let primary_only = setting_bool(settings, "StorageCompactMode", false);
                let density_compact =
                    opentaskbar_core::settings::resolve_widget_density(settings, "storage")
                        == WidgetDensityMode::Compact;
                let all_count = self.poll_snapshot().fixed_drives().len();
                let shown_count =
                    if settings.normalized_storage_drive_filter().is_some() || primary_only {
                        all_count.min(1)
                    } else {
                        all_count.min(3)
                    };
                storage_width_dips_for_appearance(
                    settings.storage_appearance,
                    shown_count,
                    all_count,
                    primary_only,
                    density_compact,
                )
            }
            "bluetoothbattery" => {
                let appearance = settings.wireless_battery_appearance.resolved();
                let tier = opentaskbar_ui::chip_spec::WirelessBatterySizeTier::from_shelf_dips(
                    opentaskbar_ui::layout::size_profile(settings).shelf,
                );
                let devices = self.bluetooth_chip_devices(settings);
                opentaskbar_ui::chip_spec::bluetooth_chip_width_dips(appearance, tier, &devices)
            }
            // Hosts measure the text exactly; this estimate covers callers without a renderer.
            id if !settings.ai_widget_style(id).appearance.is_original() => self
                .chip_spec(id, settings, true)
                .count_chip_width_with(|text, size, _, _| {
                    Some(opentaskbar_ui::menu::estimate_text_width_dips(
                        text,
                        opentaskbar_design::fonts::scaled_size(size),
                    ))
                })
                .unwrap_or(96.0),
            "aiusage_claude" | "aiusage_codex"
                if telemetry::AiPercentMode::for_provider(settings, canonical)
                    != telemetry::AiPercentMode::Off =>
            {
                widget_descriptor(canonical).map_or(96.0, |d| d.width_dips)
                    + opentaskbar_ui::chip_spec::ai_dual_percent_dips()
            }
            "aiusage_opencode" => crate::opencode::opencode_width_dips(
                settings.opencode_appearance,
                settings.opencode_compact,
                settings.opencode_show_reset,
            ),
            "social_youtube" | "social_twitch" | "social_kick" | "social_instagram"
            | "social_x" => self.social_widget_width_dips(canonical, settings),
            _ => widget_descriptor(canonical).map_or(96.0, |d| d.width_dips),
        }
    }

    fn social_widget_width_dips(&self, canonical: &str, settings: &DockSettings) -> f32 {
        let lang = loc::language();
        match canonical {
            "social_youtube" => {
                let (label, value_text) = self
                    .social
                    .lock()
                    .ok()
                    .and_then(|g| g.youtube.data.clone())
                    .map_or_else(
                        || {
                            (
                                crate::chips::format_youtube_channel_label(
                                    &settings.youtube_channel_id,
                                ),
                                "–".to_owned(),
                            )
                        },
                        |stats| {
                            let count = if stats.hidden_subscriber_count {
                                "–".to_owned()
                            } else {
                                telemetry::format_social_compact_count(stats.subscriber_count)
                            };
                            (stats.title, count)
                        },
                    );
                social_chip_width_dips(&label, &value_text, false)
            }
            "social_twitch" | "social_kick" | "social_instagram" | "social_x" => {
                let platform = telemetry::SocialFollowerPlatform::from_widget_id(canonical)
                    .unwrap_or(telemetry::SocialFollowerPlatform::Twitch);
                let raw_handle = match platform {
                    telemetry::SocialFollowerPlatform::Twitch => {
                        settings.social_twitch_handle.as_str()
                    }
                    telemetry::SocialFollowerPlatform::Kick => settings.social_kick_handle.as_str(),
                    telemetry::SocialFollowerPlatform::Instagram => {
                        settings.social_instagram_handle.as_str()
                    }
                    telemetry::SocialFollowerPlatform::X => settings.social_x_handle.as_str(),
                    telemetry::SocialFollowerPlatform::YouTube => {
                        settings.youtube_channel_id.as_str()
                    }
                };
                let handle = telemetry::format_social_handle(raw_handle);
                let value_display = self
                    .social
                    .lock()
                    .ok()
                    .and_then(|g| match platform {
                        telemetry::SocialFollowerPlatform::Twitch => g.twitch.data.clone(),
                        telemetry::SocialFollowerPlatform::Kick => g.kick.data.clone(),
                        telemetry::SocialFollowerPlatform::Instagram => g.instagram.data.clone(),
                        telemetry::SocialFollowerPlatform::X => g.x.data.clone(),
                        telemetry::SocialFollowerPlatform::YouTube => None,
                    })
                    .map_or_else(
                        || {
                            if platform.has_following() {
                                "–  |  –".to_owned()
                            } else {
                                "–".to_owned()
                            }
                        },
                        |stats| {
                            let primary = telemetry::format_social_compact_count_for_locale(
                                stats.followers,
                                lang,
                            );
                            if platform.has_following() {
                                let sec = stats.following.map_or_else(
                                    || "–".to_owned(),
                                    |c| telemetry::format_social_compact_count_for_locale(c, lang),
                                );
                                format!("{sec}  |  {primary}")
                            } else {
                                primary
                            }
                        },
                    );
                social_chip_width_dips(&handle, &value_display, platform.has_following())
            }
            _ => widget_descriptor(canonical).map_or(96.0, |d| d.width_dips),
        }
    }

    /// Width before monitor-dependent overflow compaction.
    ///
    /// Widgets with a dedicated semantic compact base width (`weather`, `prayer`,
    /// `netspeed`, `storage`) already return their compact layout width from
    /// [`Self::widget_width_dips_with_settings`] when `WidgetDensityMode::Compact`
    /// is active; applying the `0.82` density multiplier a second time would
    /// double-compact them below their designed compact layout widths.
    pub fn widget_width_dips_for_density(
        &self,
        id: &str,
        settings: &DockSettings,
        density: f32,
    ) -> f32 {
        scale_width_for_density(
            id,
            settings,
            density,
            self.widget_width_dips_with_settings(id, settings),
        )
    }

    /// Cache handle for one configured weather city: the primary Arc for the
    /// primary city, a lazily-created per-city cache for an extra.
    pub fn weather_cache_for_city(
        &self,
        settings: &DockSettings,
        city: &str,
    ) -> Arc<Mutex<telemetry::WeatherCache>> {
        let city = city.trim();
        if city.eq_ignore_ascii_case(settings.weather_city.trim()) {
            return Arc::clone(&self.weather);
        }
        let key = city.to_lowercase();
        let mut map = self
            .weather_extra
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.entry(key)
            .or_insert_with(|| Arc::new(Mutex::new(telemetry::WeatherCache::default())))
            .clone()
    }

    /// Weather cache for a chip/page id (`weather` primary, `weather@<slug>` extra).
    pub fn weather_cache_for_widget(
        &self,
        id: &str,
        settings: &DockSettings,
    ) -> Arc<Mutex<telemetry::WeatherCache>> {
        let city = settings.weather_city_for_widget(id).unwrap_or_default();
        self.weather_cache_for_city(settings, &city)
    }

    /// Snapshot for a chip/page id; the primary path is the legacy single cache.
    pub fn weather_snapshot_for_widget(
        &self,
        id: &str,
        settings: &DockSettings,
    ) -> telemetry::WeatherCache {
        self.weather_cache_for_widget(id, settings)
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Extra-location prayer runtime for a key, created (and disk-loaded) once.
    pub fn prayer_extra_runtime(
        &self,
        key: &telemetry::PrayerRefreshKey,
    ) -> Arc<Mutex<telemetry::PrayerRuntime>> {
        let fingerprint = key.fingerprint();
        let existing = self
            .prayer_extra
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&fingerprint)
            .cloned();
        if let Some(runtime) = existing {
            return runtime;
        }
        // Load the per-location cache before taking the map lock: every prayer
        // chip shares this lock and must not wait on file I/O.
        let mut runtime = telemetry::PrayerRuntime {
            store: telemetry::PrayerStore::PerLocation,
            ..telemetry::PrayerRuntime::default()
        };
        runtime.load_from_disk(key);
        self.prayer_extra
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(fingerprint)
            .or_insert_with(|| Arc::new(Mutex::new(runtime)))
            .clone()
    }

    /// Location one prayer chip shows (`prayer` primary, `prayer@<slug>` extra).
    pub fn prayer_chip_location(
        &self,
        id: &str,
        settings: &DockSettings,
    ) -> Option<(String, String)> {
        settings.prayer_location_for_widget(id)
    }

    pub fn prayer_cache_for(
        &self,
        id: &str,
        settings: &DockSettings,
    ) -> Option<telemetry::PrayerCache> {
        if opentaskbar_core::settings::split_location_instance(id).is_none() {
            return self.prayer_cache(settings);
        }
        let (country, city) = self.prayer_chip_location(id, settings)?;
        let key = telemetry::PrayerRefreshKey::new(&country, &city, settings.prayer_method_id());
        let runtime = self.prayer_extra_runtime(&key);
        let guard = runtime.lock().unwrap_or_else(|p| p.into_inner());
        guard
            .cache
            .as_ref()
            .filter(|c| c.is_valid() && c.own_fingerprint() == key.fingerprint())
            .cloned()
    }

    pub fn prayer_moment_for(
        &self,
        id: &str,
        settings: &DockSettings,
    ) -> Option<telemetry::PrayerMoment> {
        if opentaskbar_core::settings::split_location_instance(id).is_none() {
            return self.prayer_moment(settings);
        }
        let now_sec = match self.preview_clock {
            Some(clock) => clock.utc_unix_secs,
            None => telemetry::now_unix_sec()?,
        };
        let cache = self.prayer_cache_for(id, settings)?;
        let (country, city) = self.prayer_chip_location(id, settings)?;
        let key = telemetry::PrayerRefreshKey::new(&country, &city, settings.prayer_method_id());
        let runtime = self.prayer_extra_runtime(&key);
        let guard = runtime.lock().unwrap_or_else(|p| p.into_inner());
        telemetry::compute_prayer_moment(&cache, now_sec, guard.prior_isha_utc_min)
    }

    pub fn prayer_period_for_widget(
        &self,
        id: &str,
        settings: &DockSettings,
    ) -> Option<telemetry::PrayerPeriod> {
        self.prayer_moment_for(id, settings).map(|m| m.period)
    }

    pub fn prayer_fetching_for(&self, id: &str, settings: &DockSettings) -> bool {
        if opentaskbar_core::settings::split_location_instance(id).is_none() {
            return self.prayer_fetching();
        }
        let Some((country, city)) = self.prayer_chip_location(id, settings) else {
            return false;
        };
        let key = telemetry::PrayerRefreshKey::new(&country, &city, settings.prayer_method_id());
        self.prayer_extra_runtime(&key)
            .lock()
            .is_ok_and(|g| g.in_flight)
    }

    pub fn prayer_error_status_key_for(
        &self,
        id: &str,
        settings: &DockSettings,
    ) -> Option<&'static str> {
        if opentaskbar_core::settings::split_location_instance(id).is_none() {
            return self.prayer_error_status_key();
        }
        let (country, city) = self.prayer_chip_location(id, settings)?;
        let key = telemetry::PrayerRefreshKey::new(&country, &city, settings.prayer_method_id());
        self.prayer_extra_runtime(&key)
            .lock()
            .ok()
            .and_then(|g| g.error.map(|e| e.status_key()))
    }

    pub fn prayer_in_cooldown_for(&self, id: &str, settings: &DockSettings) -> bool {
        let in_cooldown = |runtime: &Arc<Mutex<telemetry::PrayerRuntime>>| {
            runtime
                .lock()
                .ok()
                .and_then(|g| g.cooldown_until)
                .is_some_and(|at| at > Instant::now())
        };
        if opentaskbar_core::settings::split_location_instance(id).is_none() {
            return in_cooldown(&self.prayer);
        }
        let Some((country, city)) = self.prayer_chip_location(id, settings) else {
            return false;
        };
        let key = telemetry::PrayerRefreshKey::new(&country, &city, settings.prayer_method_id());
        in_cooldown(&self.prayer_extra_runtime(&key))
    }

    /// Manual refresh for the chip's own location (primary delegates to the legacy path).
    pub fn request_prayer_manual_refresh_for(&mut self, id: &str, settings: &DockSettings) -> bool {
        if opentaskbar_core::settings::split_location_instance(id).is_none() {
            return self.request_prayer_manual_refresh(settings);
        }
        if !settings.is_widget_enabled("prayer") {
            return false;
        }
        let Some((country, city)) = self.prayer_chip_location(id, settings) else {
            return false;
        };
        let key = telemetry::PrayerRefreshKey::new(&country, &city, settings.prayer_method_id());
        let runtime = self.prayer_extra_runtime(&key);
        let accepted = {
            let mut guard = runtime.lock().unwrap_or_else(|p| p.into_inner());
            let generation = guard.generation;
            guard.accept_manual_refresh(generation)
        };
        if accepted {
            telemetry::request_prayer_refresh(&runtime, key, true, &self.prayer_live_update);
        }
        accepted
    }

    /// Normalized prayer request key, or `None` while the widget is disabled (Focus Mode
    /// included) or the country/city selection is incomplete.
    pub fn prayer_key(&self, settings: &DockSettings) -> Option<telemetry::PrayerRefreshKey> {
        if !settings.is_widget_enabled("prayer") {
            return None;
        }
        let (country, city) = settings.prayer_location()?;
        Some(telemetry::PrayerRefreshKey::new(
            country,
            city,
            settings.prayer_method_id(),
        ))
    }

    /// Resolves the active prayer moment from the live cache; `None` while unconfigured,
    /// no valid pair is loaded, or both cached days are exhausted (never borrowed from
    /// another city's sky).
    pub fn prayer_moment(&self, settings: &DockSettings) -> Option<telemetry::PrayerMoment> {
        let now_sec = match self.preview_clock {
            Some(clock) => clock.utc_unix_secs,
            None => telemetry::now_unix_sec()?,
        };
        let key = self.prayer_key(settings)?;
        let guard = self
            .prayer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let cache = guard
            .cache
            .as_ref()
            .filter(|c| c.own_fingerprint() == key.fingerprint())?;
        telemetry::compute_prayer_moment(cache, now_sec, guard.prior_isha_utc_min)
    }

    /// Active prayer period for the island sky; `None` while unconfigured or the
    /// pair cannot serve a next event (the island then keeps its neutral chrome).
    pub fn prayer_period(&self, settings: &DockSettings) -> Option<telemetry::PrayerPeriod> {
        self.prayer_moment(settings).map(|m| m.period)
    }

    /// Snapshot of the loaded two-day pair for timetable rendering (flyout, island).
    pub fn prayer_cache(&self, settings: &DockSettings) -> Option<telemetry::PrayerCache> {
        let key = self.prayer_key(settings)?;
        let guard = self
            .prayer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .cache
            .as_ref()
            .filter(|c| c.is_valid() && c.own_fingerprint() == key.fingerprint())
            .cloned()
    }

    /// Whether a retrieval transaction is currently running (drives the "fetching" status).
    pub fn prayer_fetching(&self) -> bool {
        self.prayer.lock().is_ok_and(|g| g.in_flight)
    }

    /// Locale key of the last failed retrieval, or `None` while data is usable.
    pub fn prayer_error_status_key(&self) -> Option<&'static str> {
        self.prayer
            .lock()
            .ok()
            .and_then(|g| g.error.map(|e| e.status_key()))
    }

    /// Requests a manual refresh, gated by the shared 45-second cooldown. Returns
    /// `false` (and touches nothing) while a transaction runs, the cooldown is active,
    /// or no location is configured.
    pub fn request_prayer_manual_refresh(&mut self, settings: &DockSettings) -> bool {
        let Some(key) = self.prayer_key(settings) else {
            return false;
        };
        let accepted = {
            let mut guard = self
                .prayer
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let generation = guard.generation;
            guard.accept_manual_refresh(generation)
        };
        if accepted {
            self.prayer_retry_at = None;
            telemetry::request_prayer_refresh(&self.prayer, key, true, &self.prayer_live_update);
        }
        accepted
    }

    /// Hands the accepted reminder to the dock for island delivery (single consumer).
    pub fn take_pending_prayer_reminder(&mut self) -> Option<telemetry::PendingPrayerReminder> {
        self.pending_prayer_reminder.take()
    }

    /// Names the finance card the Dock has open (`None` when it closes), so `tick` fetches
    /// the full list and 24 h change it shows even while the Dynamic Island is off.
    pub fn set_dock_card(&mut self, canonical_id: Option<&str>) {
        self.dock_card_widget = match canonical_id {
            Some("crypto") => Some("crypto"),
            Some("stockmarket") => Some("stockmarket"),
            _ => None,
        };
        self.dock_card_day_change_pending = self.dock_card_widget == Some("crypto");
    }

    /// `true` once per opened Crypto card when the cached snapshot was fetched without the
    /// 24 h change. One attempt only: a provider that has no value must not be polled per tick.
    fn take_day_change_request(&mut self) -> bool {
        if !self.dock_card_day_change_pending {
            return false;
        }
        let missing = {
            let Ok(cache) = self.crypto.lock() else {
                return false;
            };
            if cache.loading {
                return false;
            }
            cache.snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.assets.iter().any(|asset| {
                    asset.status == telemetry::CryptoAssetStatus::Available
                        && asset.day_change_percent.is_none()
                })
            })
        };
        self.dock_card_day_change_pending = false;
        missing
    }

    /// Loads the local store (notes, tasks, dropped files, clips) before a card that reads it.
    pub fn ensure_local_store_for(&self, canonical_id: &str) {
        if matches!(
            canonical_id,
            "quicknotes" | "todo" | "filedrop" | "clipboardhistory"
        ) {
            self.load_local_widget_store();
        }
    }

    /// Loads the local widget store without holding its mutex across the disk
    /// read: the file is parsed first, then published under a short lock.
    pub(crate) fn load_local_widget_store(&self) {
        if self.is_preview() {
            return;
        }
        let Ok(store) = self.local_widget_store.lock() else {
            return;
        };
        if !store.needs_load() {
            return;
        }
        let Some(path) = store.path().map(std::path::Path::to_path_buf) else {
            return;
        };
        drop(store);
        let outcome = opentaskbar_core::local_widget_data::load_with_stamp(&path);
        if let Ok(mut store) = self.local_widget_store.lock() {
            store.publish_load(outcome);
        }
    }

    /// Active ticker displayed on a Markets dock chip (`markets` -> primary, `markets:<SYM>` -> `<SYM>`).
    #[must_use]
    pub fn market_symbol_for_widget(&self, id: &str, settings: &DockSettings) -> String {
        settings
            .markets_symbol_for_widget(id)
            .unwrap_or_else(|| telemetry::canonical_market_code(&settings.markets_primary_symbol))
    }

    /// Snapshot of the shared in-memory Markets cache without allocating before first use.
    #[must_use]
    pub fn markets_snapshot(&self) -> telemetry::MarketsCache {
        self.markets
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    /// Triggers a manual refresh of Binance + ER-API quotes, respecting the 15 s cooldown.
    pub fn request_markets_manual_refresh(&self, settings: &DockSettings) -> bool {
        let symbols = settings.markets_symbols();
        telemetry::request_markets_refresh(&self.markets, &symbols, true, &self.markets_live_update)
    }

    /// `AudioWidget` wheel handler: 120 delta = ±`step_pct`% with fractional remainder carried
    /// across events. Refreshes live audio state first, preserves mute when scrolling down,
    /// auto-unmutes when scrolling up, and invalidates the cached tooltip immediately.
    pub fn adjust_volume_wheel(&mut self, delta: i32, step_pct: u32) -> u32 {
        if self.is_preview() {
            let next = media_ext::volume_from_wheel_step(
                self.audio_vol,
                delta,
                &mut self.volume_wheel_remainder,
                i32::try_from(step_pct).unwrap_or(1),
            );
            self.audio_vol = next;
            if delta > 0 {
                self.audio_muted = false;
            }
            self.tooltip_text = None;
            return self.audio_vol;
        }
        (self.audio_vol, self.audio_muted) =
            telemetry::audio_snapshot(telemetry::AudioFetch::State, None).audio;
        let next = media_ext::volume_from_wheel_step(
            self.audio_vol,
            delta,
            &mut self.volume_wheel_remainder,
            i32::try_from(step_pct).unwrap_or(1),
        );
        telemetry::set_audio_volume_preserving_mute(next, delta > 0);
        (self.audio_vol, self.audio_muted) = telemetry::audio_snapshot_peek().audio;
        self.tooltip_text = None;
        self.audio_vol
    }

    /// Callback invoked on the brightness worker thread when an async scan finishes so any
    /// open Brightness flyout immediately redraws via `LiveEvent::Update`.
    pub fn brightness_live_notify_cb(&self) -> Arc<dyn Fn() + Send + Sync> {
        let live_update = Arc::clone(&self.brightness_live_update);
        Arc::new(move || {
            notify_wireless_flyout(&live_update);
        })
    }

    /// Lazily loads the local Screen Time tracker from disk on first use.
    pub fn ensure_screen_time_loaded(&self) {
        let mut guard = self
            .screen_time
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.is_none() {
            *guard = Some(opentaskbar_widgets::screen_time::ScreenTimeTracker::open_default());
        }
    }

    /// Runs a lightweight periodic Screen Time accounting check on the existing
    /// dock tick (at most once every 30 s) to detect idle thresholds, midnight
    /// rollover, and batched disk flushes, never polling foreground windows.
    fn tick_screen_time(&mut self, settings: &DockSettings, now: Instant) {
        if !settings.screen_time_tracking_enabled() {
            return;
        }
        if self
            .screen_time_last_check
            .is_some_and(|t| now.duration_since(t) < Duration::from_secs(30))
        {
            return;
        }
        self.screen_time_last_check = Some(now);
        self.ensure_screen_time_loaded();
        let (today, secs_since_midnight) = opentaskbar_widgets::screen_time::local_now();
        let mut pill_changed = false;
        let mut pending_flush = None;
        // The tracker accounts across idle gaps itself: even while it is paused for
        // idleness this check is what notices the user's return, so it must run.
        if let Ok(mut guard) = self.screen_time.lock()
            && let Some(tracker) = guard.as_mut()
            && tracker.session_started()
        {
            let idle_ms = opentaskbar_platform::screen_time::idle_millis().unwrap_or(0);
            pill_changed = tracker.observe_activity(now, today, secs_since_midnight, idle_ms);
            pending_flush = tracker.take_due_flush(now);
        }
        if let Some(pending) = pending_flush {
            screen_time::dispatch_background_flush(Arc::clone(&self.screen_time), pending, now);
        }
        if pill_changed {
            self.prefetch_screen_time_icons(today, 3);
            self.tooltip_text = None;
        }
    }

    /// Refreshes active Screen Time accounting immediately (called when opening
    /// or updating the live flyout).
    pub fn observe_screen_time_now(&self) {
        let now = Instant::now();
        let (today, secs_since_midnight) = opentaskbar_widgets::screen_time::local_now();
        let mut pending_flush = None;
        if let Ok(mut guard) = self.screen_time.lock()
            && let Some(tracker) = guard.as_mut()
            && tracker.session_started()
        {
            let idle_ms = opentaskbar_platform::screen_time::idle_millis().unwrap_or(0);
            let _ = tracker.observe_activity(now, today, secs_since_midnight, idle_ms);
            pending_flush = tracker.take_due_flush(now);
        }
        if let Some(pending) = pending_flush {
            screen_time::dispatch_background_flush(Arc::clone(&self.screen_time), pending, now);
        }
    }

    /// Event-driven foreground window switch delivered by `EVENT_SYSTEM_FOREGROUND`.
    pub fn on_screen_time_foreground(&mut self, hwnd: usize, settings: &DockSettings) {
        if !settings.is_widget_enabled("screentime") || !settings.screen_time_tracking_enabled() {
            return;
        }
        if screen_time::record_foreground(hwnd) {
            self.prefetch_screen_time_icons(opentaskbar_widgets::screen_time::local_now().0, 3);
            self.tooltip_text = None;
        }
    }

    /// Stops attributing time to the previous foreground app when tracking is turned
    /// off, so re-enabling later never credits the whole disabled span to it.
    pub fn on_screen_time_tracking_off(&self, release: bool) {
        screen_time::flush_shared_screen_time();
        if release && let Ok(mut guard) = self.screen_time.lock() {
            *guard = None;
        }
    }

    /// Updates Screen Time pause state on session lock/unlock or display off/on.
    pub fn on_screen_time_suspension(&self, session_locked: bool, display_off: bool) {
        let now = Instant::now();
        let (today, secs_since_midnight) = opentaskbar_widgets::screen_time::local_now();
        let idle_ms = opentaskbar_platform::screen_time::idle_millis().unwrap_or(0);
        if let Ok(mut guard) = self.screen_time.lock()
            && let Some(tracker) = guard.as_mut()
        {
            tracker.set_locked(session_locked, now, today, secs_since_midnight, idle_ms);
            tracker.set_display_off(display_off, now, today, secs_since_midnight, idle_ms);
        }
    }

    /// Pauses and flushes Screen Time before system sleep (`PBT_APMSUSPEND`).
    pub fn on_screen_time_suspend(&self) {
        let now = Instant::now();
        let (today, secs_since_midnight) = opentaskbar_widgets::screen_time::local_now();
        let idle_ms = opentaskbar_platform::screen_time::idle_millis().unwrap_or(0);
        if let Ok(mut guard) = self.screen_time.lock()
            && let Some(tracker) = guard.as_mut()
        {
            tracker.on_suspend(now, today, secs_since_midnight, idle_ms);
        }
    }

    /// Resumes Screen Time after system wake (`PBT_APMRESUMESUSPEND`), re-anchoring
    /// clocks without counting suspended time.
    pub fn on_screen_time_resume(&mut self, settings: &DockSettings) {
        let now = Instant::now();
        let (today, _) = opentaskbar_widgets::screen_time::local_now();
        if let Ok(mut guard) = self.screen_time.lock()
            && let Some(tracker) = guard.as_mut()
        {
            tracker.on_resume(now, today);
        }
        if settings.is_widget_enabled("screentime") && settings.screen_time_tracking_enabled() {
            let fg = opentaskbar_platform::screen_time::current_foreground_hwnd();
            if fg != 0 {
                self.on_screen_time_foreground(fg, settings);
            }
        }
    }

    /// Handles system clock / timezone / DST updates (`WM_TIMECHANGE`).
    pub fn on_screen_time_clock_change(&self) {
        let now = Instant::now();
        let (today, secs_since_midnight) = opentaskbar_widgets::screen_time::local_now();
        let idle_ms = opentaskbar_platform::screen_time::idle_millis().unwrap_or(0);
        if let Ok(mut guard) = self.screen_time.lock()
            && let Some(tracker) = guard.as_mut()
        {
            tracker.on_clock_change(now, today, secs_since_midnight, idle_ms);
        }
    }

    /// Synchronizes an out-of-process "Clear history" action triggered from Settings.
    pub fn sync_screen_time_external_clear(&mut self) -> bool {
        let now = Instant::now();
        let (today, _) = opentaskbar_widgets::screen_time::local_now();
        let cleared = self
            .screen_time
            .lock()
            .ok()
            .and_then(|mut guard| {
                guard
                    .as_mut()
                    .map(|tracker| tracker.sync_external_clear(now, today))
            })
            .unwrap_or(false);
        if cleared {
            self.tooltip_text = None;
            notify_wireless_flyout(&self.screen_time_live_update);
        }
        cleared
    }

    /// Extracts any uncached app icons for `date`'s top `limit` apps on a single
    /// background worker thread.
    pub fn prefetch_screen_time_icons(
        &self,
        date: opentaskbar_widgets::screen_time::CivilDate,
        limit: usize,
    ) {
        let Ok(guard) = self.screen_time.lock() else {
            return;
        };
        let Some(tracker) = guard.as_ref() else {
            return;
        };
        screen_time::prefetch_missing_icons(
            tracker.store(),
            date,
            limit,
            &self.screen_time_icons,
            &self.screen_time_icon_rev,
            &self.screen_time_live_update,
            self.notify_data_ready_cb.clone(),
        );
    }

    #[cfg(test)]
    /// Non-blocking snapshot of cached multi-monitor brightness state.
    #[must_use]
    pub fn brightness_snapshot(&self) -> brightness::BrightnessSnapshot {
        self.brightness.snapshot()
    }

    /// Representative brightness percentage for dock/island readouts: primary supported display,
    /// falling back to the first supported display.
    #[must_use]
    pub fn brightness_primary_percent(snap: &brightness::BrightnessSnapshot) -> Option<u8> {
        snap.monitors
            .iter()
            .find(|m| m.is_supported() && m.is_primary)
            .or_else(|| snap.monitors.iter().find(|m| m.is_supported()))
            .map(|m| m.level)
    }

    /// Forces a fresh DDC/CI + WMI display scan off the UI thread.
    pub fn refresh_brightness_forced(&mut self) {
        *self
            .last_brightness_poll
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Instant::now());
        self.tooltip_text = None;
        self.brightness
            .refresh_async(true, Some(self.brightness_live_notify_cb()));
    }

    /// Debounced display-topology re-probe invoked on `WM_DISPLAYCHANGE`.
    pub fn on_display_change(&mut self, settings: &DockSettings) {
        if settings.is_widget_enabled("brightness") || self.brightness.snapshot().initialized {
            self.tooltip_text = None;
            self.brightness
                .schedule_display_change_refresh(Some(self.brightness_live_notify_cb()));
        }
    }

    /// Mouse-wheel brightness handler: `120` delta = `±brightness_wheel_step`% with fractional
    /// remainder carried across precision-scroll events. Returns the updated representative
    /// percentage when a step was applied (for instant Dynamic Island HUD feedback).
    pub fn adjust_brightness_wheel(
        &mut self,
        delta: i32,
        preferred_device: Option<&str>,
        settings: &DockSettings,
    ) -> Option<u8> {
        if delta == 0 {
            return None;
        }
        let detents = wheel_detents(&mut self.brightness_wheel_remainder, delta);
        if detents == 0 {
            return None;
        }
        if !self.brightness.snapshot().initialized {
            self.brightness
                .refresh_async(false, Some(self.brightness_live_notify_cb()));
        }
        let step = i32::try_from(settings.brightness_wheel_step()).unwrap_or(5);
        let delta_pct = detents.saturating_mul(step).clamp(-100, 100) as i16;
        let updated = self.brightness.step_brightness(
            preferred_device,
            delta_pct,
            settings.brightness_unison(),
        );
        if updated.is_some() {
            self.tooltip_text = None;
        }
        updated
    }

    /// Reset moment (Unix ms) of `provider_id`'s cached 5-hour window, if known.
    pub fn ai_session_reset_ms(&self, provider_id: &str) -> Option<i64> {
        self.ai_usage
            .lock()
            .ok()?
            .providers
            .get(provider_id)?
            .windows
            .iter()
            .find(|window| window.label == "5h")?
            .reset_unix_ms
    }

    /// Records the last external foreground HWND so Keyboard Layout flyout picks and wheel
    /// scrolls always switch the application the user was typing in.
    pub fn set_keyboard_target_hwnd(&mut self, hwnd: usize) {
        if hwnd != 0 {
            self.keyboard_target_hwnd = Some(hwnd);
        }
    }

    /// Single radio toggle path for chip clicks and the Quick Settings flyout. A successful
    /// write clears the sticky "Unavailable" flag and records the pending target; a failed
    /// write opens the matching Settings page (reference `ChangeResult` reconciliation).
    pub fn toggle_radio(&mut self, kind: &'static str) -> bool {
        let (current, settings_uri) = match kind {
            "wifi" => (self.wifi_on, "ms-settings:network-wifi"),
            _ => (self.bluetooth_on, "ms-settings:bluetooth"),
        };
        let target = !current;
        self.radio_failed = false;
        self.radio_denied = false;
        if opentaskbar_platform::radio::set(kind, target) {
            if kind == "wifi" {
                self.wifi_on = target;
                self.wifi_target = Some(target);
            } else {
                self.bluetooth_on = target;
                self.bluetooth_target = Some(target);
            }
            self.radio_unavailable = false;
            true
        } else {
            self.radio_unavailable = true;
            self.radio_denied = true;
            self.radio_failed = true;
            pins::launch(settings_uri.to_owned());
            false
        }
    }

    /// Samples the adapter throughput into the NetSpeed sparkline history. Runs
    /// from the widget tick, and from the open NetSpeed flyout while that tick
    /// is paused behind it.
    pub fn sample_net_speed(&mut self) {
        self.sample_net_speed_with_interval(Duration::from_secs(1));
    }

    /// Samples adapter throughput at most once per `min_interval` into the NetSpeed history.
    pub fn sample_net_speed_with_interval(&mut self, min_interval: Duration) {
        let sample = if let Some(shared) = self.net_shared.clone() {
            // Two docks read one sampler: the adapter is sampled at most once per interval
            // and every dock mirrors the same reading. The adapter read runs outside the
            // shared lock, so a second dock never waits behind `GetIfTable2`.
            self.net.sample_shared(&shared, min_interval)
        } else {
            self.net.sample_with_interval(min_interval)
        };
        let generation = self.net.sample_generation;
        self.net_session_since = match (self.net.session_rx, self.net_session_since) {
            (None, _) => None,
            (Some(_), None) => Some(telemetry::local_minutes_of_day()),
            (Some(_), since) => since,
        };
        self.record_net_history(sample, generation);
    }

    /// Appends one history point per real adapter measurement. Ticks between
    /// measurements (2/3/5 s polling, extra refreshes, a second dock reading the
    /// shared sampler) reuse the cached rate and must not repeat it in the graph.
    pub(crate) fn record_net_history(&mut self, sample: Option<(u64, u64)>, generation: u64) {
        let Some((rx, tx)) = sample else {
            self.net_down_history.clear();
            self.net_up_history.clear();
            self.net_history_generation = generation;
            return;
        };
        if generation == self.net_history_generation && !self.net_down_history.is_empty() {
            return;
        }
        self.net_history_generation = generation;
        if self.net_down_history.len() >= 10 {
            self.net_down_history.pop_front();
        }
        self.net_down_history.push_back(rx);
        if self.net_up_history.len() >= 10 {
            self.net_up_history.pop_front();
        }
        self.net_up_history.push_back(tx);
    }

    /// Off-thread wireless battery read used by the poll tick. Honours the persisted
    /// ignored-device / alias / listen-only settings in the platform provider, so a refresh
    /// never wakes a device that the user asked to listen to only.
    pub fn refresh_bluetooth_devices(&self, settings: &DockSettings) {
        self.spawn_wireless_refresh(settings, false);
    }

    /// Manual "Refresh": always performs a fresh poll. If a poll is already running, the
    /// forced request is queued and that same worker polls again when it finishes (no
    /// second thread). The periodic clock restarts here so a device-change poll is not
    /// followed by the fallback poll moments later.
    pub fn refresh_bluetooth_devices_forced(&self, settings: &DockSettings) {
        if let Ok(mut last) = self.last_wb_poll.lock() {
            *last = Some(Instant::now());
        }
        self.spawn_wireless_refresh(settings, true);
    }

    pub fn spawn_wireless_refresh(&self, settings: &DockSettings, force: bool) {
        {
            let mut q = self
                .wb_queue
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if q.in_flight {
                let prev_force = q.pending.as_ref().is_some_and(|(_, f)| *f);
                q.pending = Some((settings.clone(), prev_force || force));
                return;
            }
            q.in_flight = true;
            drop(q);
            if let Ok(mut cache) = self.bt_battery.lock() {
                cache.loading = true;
            }
        }
        let initial_settings = settings.clone();
        let bt_cache = Arc::clone(&self.bt_battery);
        let queue = Arc::clone(&self.wb_queue);
        let generation = Arc::clone(&self.wb_generation);
        let live_update = Arc::clone(&self.wb_live_update);
        let notify_data_ready = self.notify_data_ready_cb.clone();
        let spawned = std::thread::Builder::new()
            .name("opentaskbar-wb".to_owned())
            .spawn(move || {
                // Releases `in_flight` and `loading` on panic unwind and wakes any open flyout.
                let mut guard = WirelessRefreshGuard {
                    queue: Arc::clone(&queue),
                    cache: Arc::clone(&bt_cache),
                    completed: false,
                };
                let mut cur_settings = initial_settings;
                let mut cur_force = force;
                let mut first_pass = true;
                loop {
                    let tag = generation.fetch_add(1, Ordering::AcqRel) + 1;
                    run_wireless_refresh(&cur_settings, cur_force || first_pass, &bt_cache, tag);
                    notify_wireless_flyout(&live_update);
                    if let Some(callback) = &notify_data_ready {
                        callback();
                    }
                    first_pass = false;
                    let next = {
                        let mut q = queue
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        if let Some(next) = q.pending.take() {
                            drop(q);
                            Some(next)
                        } else {
                            if let Ok(mut cache) = bt_cache.lock() {
                                cache.loading = false;
                            }
                            q.in_flight = false;
                            guard.completed = true;
                            drop(q);
                            notify_wireless_flyout(&live_update);
                            None
                        }
                    };
                    match next {
                        Some((next_settings, next_force)) => {
                            cur_settings = next_settings;
                            cur_force = next_force;
                        }
                        None => break,
                    }
                }
            })
            .is_ok();
        if !spawned {
            {
                let mut q = self
                    .wb_queue
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                q.in_flight = false;
                q.pending = None;
                drop(q);
                if let Ok(mut cache) = self.bt_battery.lock() {
                    cache.loading = false;
                }
            }
        }
    }

    /// Whether the Stats flyout is currently open (its live-update handle has not been
    /// detached by the flyout window yet).
    pub fn stats_flyout_open(&self) -> bool {
        self.stats_live_update
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
            .is_some_and(|handle| !handle.is_closed())
    }

    /// Background top-process sweep interval: 5 s while the Stats flyout is open, 60 s
    /// while it is closed. Opening the flyout calls `invalidate_top_processes`, so the
    /// slow background cadence never shows stale rows to the user - it only stops the
    /// idle dock from scanning ~1,024 processes (`EnumProcesses` + `OpenProcess` + icon
    /// clones) every 5 seconds while nobody is looking.
    pub fn stats_top_process_interval(flyout_open: bool) -> Duration {
        Duration::from_secs(if flyout_open { 5 } else { 60 })
    }

    /// Requests a background top-process refresh at most once per interval / while one is
    /// running.
    pub fn sample_top_processes_async(&mut self, now: Instant) {
        // The expanded island Stats card refreshes like an open flyout while it is shown.
        let flyout_open = self.stats_flyout_open();
        let watched = flyout_open
            || self
                .stats_island_seen
                .is_some_and(|seen| now.saturating_duration_since(seen) < Duration::from_secs(10));
        // TTL gate first: it is a pure read. Checking it after the `swap` leaked
        // `in_flight = true` on the early-return path and wedged the sweep forever.
        let mut last_stats_top = self
            .last_stats_top
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if last_stats_top
            .is_some_and(|t| now.duration_since(t) < Self::stats_top_process_interval(watched))
            || self.stats_top_in_flight.swap(true, Ordering::AcqRel)
        {
            return;
        }
        *last_stats_top = Some(now);
        drop(last_stats_top);
        let shared = Arc::clone(&self.stats_top);
        let shared_cpu = Arc::clone(&self.stats_top_cpu);
        let baseline = Arc::clone(&self.stats_cpu_baseline);
        let in_flight = Arc::clone(&self.stats_top_in_flight);
        let spawned = std::thread::Builder::new()
            .name("opentaskbar-stats".to_owned())
            .spawn(move || {
                let _flight = BoolFlightGuard { in_flight };
                let sampled_at = Instant::now();
                // Its own PDH query, so the 1 Hz GPU meter keeps its baseline;
                // the query primes on first use (one short wait, background thread only).
                let gpu =
                    sample_process_gpu_if_visible(flyout_open, telemetry::sample_gpu_per_process);
                let mut processes = telemetry::sample_processes_with_gpu(gpu.as_ref());
                let icon = |process: &telemetry::TopProcess| {
                    process.exe_path.as_deref().and_then(|exe| {
                        opentaskbar_platform::icon_cache::extract_process_icon_cached(exe).map(
                            |raw| opentaskbar_ui::flyout::FlyoutIcon {
                                width: raw.width,
                                height: raw.height,
                                bgra: raw.pixels.clone(),
                            },
                        )
                    })
                };
                // Rank once using indices into the memory-sorted sample; every
                // process keeps its CPU share for the scrollable table.
                processes.sort_by_key(|p| std::cmp::Reverse(p.bytes));
                let ranked = baseline.lock().map_or_else(
                    |_| Vec::new(),
                    |mut slot| {
                        let ranked = slot.as_ref().map_or_else(Vec::new, |(at, previous)| {
                            let elapsed = sampled_at.saturating_duration_since(*at);
                            telemetry::rank_processes_by_cpu(
                                previous,
                                &processes,
                                u64::try_from(elapsed.as_nanos() / 100).unwrap_or(u64::MAX),
                                std::thread::available_parallelism()
                                    .map_or(1, |n| u32::try_from(n.get()).unwrap_or(u32::MAX)),
                                processes.len(),
                            )
                        });
                        *slot = Some((
                            sampled_at,
                            processes
                                .iter()
                                .map(|p| (p.name.clone(), p.cpu_time))
                                .collect(),
                        ));
                        ranked
                    },
                );
                let busiest = ranked
                    .iter()
                    .take(3)
                    .map(|&(index, percent)| {
                        let process = &processes[index];
                        (process.name.clone(), icon(process), percent)
                    })
                    .collect::<Vec<_>>();
                // Same ranking for the GPU column; idle processes are left out
                // so the union stays bounded by the actually busy ones.
                let mut gpu_ranked: Vec<(usize, f32)> = processes
                    .iter()
                    .enumerate()
                    .filter_map(|(index, process)| {
                        process
                            .gpu_percent
                            .filter(|percent| *percent > 0.0)
                            .map(|percent| (index, percent))
                    })
                    .collect();
                gpu_ranked.sort_unstable_by(|a, b| {
                    b.1.total_cmp(&a.1)
                        .then_with(|| processes[a.0].name.cmp(&processes[b.0].name))
                });
                // Every process is kept so the flyout table can scroll through
                // the full list like Task Manager. Icons stay bounded to the
                // union of the three rankings because the icon cache is small.
                let cpu_percent: HashMap<usize, f32> = ranked.iter().copied().collect();
                let icon_rows: HashSet<usize> =
                    process_row_indices(processes.len(), &ranked, &gpu_ranked)
                        .into_iter()
                        .map(|(index, _)| index)
                        .collect();
                let top = processes
                    .iter()
                    .enumerate()
                    .map(|(index, process)| TopProcessRow {
                        name: process.name.clone(),
                        icon: icon_rows.contains(&index).then(|| icon(process)).flatten(),
                        bytes: process.bytes,
                        cpu_percent: cpu_percent.get(&index).copied(),
                        gpu_percent: process.gpu_percent,
                    })
                    .collect();
                if let Ok(mut guard) = shared.lock() {
                    *guard = top;
                }
                if let Ok(mut guard) = shared_cpu.lock() {
                    *guard = busiest;
                }
            })
            .is_ok();
        if !spawned {
            self.stats_top_in_flight.store(false, Ordering::Release);
        }
    }

    /// Explicit invalidation used by the Stats flyout open path and its Refresh button. Live
    /// ticks must never reset the cache - that used to spawn a new thread every second.
    pub fn invalidate_top_processes(&mut self) {
        *self
            .last_stats_top
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        self.sample_top_processes_async(Instant::now());
    }

    /// Resolves the active pinned city for the offline World Clock chip/flyout.
    pub fn worldclock_active_city(&self, settings: &DockSettings) -> telemetry::WorldCity {
        let tracked = telemetry::tracked_world_cities(settings);
        if let Some(active_id) = self.worldclock_active_id.as_deref()
            && let Some(city) = tracked
                .iter()
                .find(|c| c.id.eq_ignore_ascii_case(active_id))
                .copied()
        {
            return city;
        }
        tracked[0]
    }

    /// Advances the pinned World Clock city to the next city in the tracked watchlist.
    pub fn cycle_worldclock_city(&mut self, settings: &DockSettings) -> telemetry::WorldCity {
        let tracked = telemetry::tracked_world_cities(settings);
        let current = self.worldclock_active_city(settings);
        let idx = tracked.iter().position(|c| c.id == current.id).unwrap_or(0);
        let next = tracked[(idx + 1) % tracked.len()];
        self.worldclock_active_id = Some(next.id.to_owned());
        self.tooltip_text = None;
        next
    }
}

/// Union of the heaviest (memory order is the identity order of `processes`),
/// busiest-CPU and busiest-GPU processes as `(index, CPU percent)` pairs. The
/// GPU percent is read from the process itself when the row is built.
fn process_row_indices(
    count: usize,
    cpu_ranked: &[(usize, f32)],
    gpu_ranked: &[(usize, f32)],
) -> Vec<(usize, Option<f32>)> {
    const LIMIT: usize = 8;
    let cpu_percent = |index: usize| {
        cpu_ranked
            .iter()
            .find(|(ranked, _)| *ranked == index)
            .map(|&(_, percent)| percent)
    };
    let mut seen = HashSet::with_capacity(LIMIT * 3);
    let mut rows = Vec::with_capacity(LIMIT * 3);
    for index in (0..count.min(LIMIT))
        .chain(cpu_ranked.iter().take(LIMIT).map(|&(index, _)| index))
        .chain(gpu_ranked.iter().take(LIMIT).map(|&(index, _)| index))
    {
        if index < count && seen.insert(index) {
            rows.push((index, cpu_percent(index)));
        }
    }
    rows
}

/// Window over which the first automatic poll of each network source is spread.
const STARTUP_PHASE_WINDOW_MS: u64 = 30_000;

/// Deterministic offset of `source` inside the startup window (FNV-1a of its id), so
/// sources start in a stable but distinct order on every launch.
#[must_use]
fn startup_phase_offset_ms(source: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in source.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash % STARTUP_PHASE_WINDOW_MS
}

/// Whether `source`'s startup phase has elapsed; afterwards its normal interval applies.
#[must_use]
fn startup_phase_open(source: &str, elapsed: Duration) -> bool {
    elapsed.as_millis() >= u128::from(startup_phase_offset_ms(source))
}

#[cfg(test)]
mod release_tests {
    use super::*;
    use crate::poll_deadlines::{PollDeadlines, PollSource};

    #[test]
    fn startup_phases_are_deterministic_and_spread_sources() {
        // Same id, same offset; distinct sources differ.
        assert_eq!(
            startup_phase_offset_ms("email"),
            startup_phase_offset_ms("email")
        );
        assert_ne!(
            startup_phase_offset_ms("email"),
            startup_phase_offset_ms("githubactivity")
        );
        for source in [
            "email",
            "currency",
            "stockmarket",
            "githubactivity",
            "claude",
        ] {
            let offset = startup_phase_offset_ms(source);
            assert!(offset < STARTUP_PHASE_WINDOW_MS);
            // The phase opens exactly when its offset has elapsed.
            assert!(
                !startup_phase_open(source, Duration::from_millis(offset.saturating_sub(1)))
                    || offset == 0
            );
            assert!(startup_phase_open(source, Duration::from_millis(offset)));
        }
    }

    #[test]
    fn process_rows_include_every_ranking_without_duplicates() {
        let cpu = [
            (9, 90.),
            (0, 80.),
            (8, 70.),
            (1, 60.),
            (2, 50.),
            (3, 40.),
            (4, 30.),
            (5, 20.),
            (6, 10.),
            (10, 5.),
        ];
        let gpu = [(12, 95.), (9, 40.)];
        let rows = process_row_indices(13, &cpu, &gpu);
        assert_eq!(rows.len(), 11);
        assert_eq!(rows[6], (6, Some(10.)));
        assert_eq!(rows[7], (7, None));
        assert_eq!(&rows[8..10], &[(9, Some(90.)), (8, Some(70.))]);
        // The GPU-busiest process is kept even though it is outside both
        // other rankings, and the GPU-only duplicate of CPU-ranked 9 is not.
        assert_eq!(rows[10], (12, None));
        assert_eq!(process_row_indices(2, &[], &[]).len(), 2);
    }

    /// Runtime with the three cache-bearing widgets enabled and their caches seeded the way a
    /// real poll would leave them.
    fn seeded_runtime() -> (WidgetRuntime, DockSettings) {
        let mut runtime = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        for id in ["weather", "bluetoothbattery", "stats", "netspeed"] {
            settings.set_widget_enabled(id, true);
        }
        if let Ok(mut cache) = runtime.weather.lock() {
            cache.city = "Istanbul".to_owned();
            cache.temp_c = "21".to_owned();
            cache.forecast_days = vec![("Mon".to_owned(), "Sunny".to_owned(), "20/12".to_owned())];
        }
        runtime.weather_last_city = "Istanbul".to_owned();
        runtime.weather_retry_at = Some(Instant::now());
        runtime
            .notified_low_bt
            .insert("bt:aa".to_owned(), Instant::now());
        if let Ok(mut cached) = runtime.bt_summary_pairs.lock() {
            *cached = Some((7, vec![("Mouse".to_owned(), 55)]));
        }
        if let Ok(mut top) = runtime.stats_top.lock() {
            top.push(TopProcessRow {
                name: "OpenTaskBar".to_owned(),
                bytes: 1024,
                ..TopProcessRow::default()
            });
        }
        runtime.cpu_pct = 42;
        runtime.net_down_history.push_back(1234);
        // First pass only records the enable mask; releasing starts with the next change.
        runtime.release_disabled_widget_state(&settings);
        (runtime, settings)
    }

    #[test]
    fn deadline_sync_never_pushes_a_source_past_the_due_check() {
        let mut runtime = WidgetRuntime::default();
        let now = Instant::now();
        runtime.poll_deadlines = PollDeadlines::all_due(now);
        // A previous tick ran every source and armed its TTL deadline.
        for source in PollSource::ALL {
            let at = runtime.next_poll_deadline(source, now);
            runtime.poll_deadlines.note(source, at);
        }
        // The widget timer fires at that deadline; the state-dependent sync
        // runs before the due check and must not push the deadline out.
        let fire = now + Duration::from_secs(2);
        runtime.sync_poll_deadlines(fire);
        let due = runtime.poll_deadlines.due(fire);
        assert!(
            due.contains(PollSource::Weather),
            "weather polled at its deadline"
        );
        assert!(
            due.contains(PollSource::Bluetooth),
            "bluetooth polled at its deadline"
        );
        assert!(
            due.contains(PollSource::Sensors),
            "sensors polled at their deadline"
        );
    }

    #[test]
    fn removing_last_extra_location_releases_data_and_retry_deadlines() {
        let settings = DockSettings {
            enabled_widgets: vec!["Weather".into(), "Prayer".into()],
            weather_city: "Lisbon".into(),
            show_system_stats_widget: false,
            ..DockSettings::default()
        };
        let deadline = Instant::now() + Duration::from_mins(30);
        let mut runtime = WidgetRuntime {
            weather_last_city: telemetry::weather_request_key(&settings.weather_city, None),
            weather_retry_at: Some(deadline),
            ..WidgetRuntime::default()
        };
        runtime
            .weather_extra
            .lock()
            .unwrap()
            .insert("old".into(), Arc::default());
        runtime
            .prayer_extra
            .lock()
            .unwrap()
            .insert("old".into(), Arc::default());
        runtime.weather_extra_retry.insert("old".into(), deadline);
        runtime.prayer_extra_retry.insert("old".into(), deadline);
        // Removing extra locations is a settings reload: it forces one full poll
        // instead of waiting for the 30 min weather retry deadline.
        runtime.poll_now();
        runtime.tick(&settings);
        assert_eq!(runtime.weather_extra.lock().unwrap().len(), 0);
        assert_eq!(runtime.prayer_extra.lock().unwrap().len(), 0);
        assert_eq!(runtime.weather_extra_retry.len(), 0);
        assert_eq!(runtime.prayer_extra_retry.len(), 0);
        assert_eq!(runtime.weather_retry_at, Some(deadline));
    }

    #[test]
    fn weather_attempts_without_data_space_out_to_four_minutes() {
        let mut misses = 0;
        let delays: Vec<u64> = (0..6)
            .map(|_| weather_retry_delay(false, &mut misses).as_secs())
            .collect();
        assert_eq!(delays, [120, 240, 240, 240, 240, 240]);
        assert_eq!(weather_retry_delay(true, &mut misses).as_secs(), 30 * 60);
        assert_eq!(misses, 0);
        assert_eq!(weather_retry_delay(false, &mut misses).as_secs(), 120);
    }

    #[test]
    fn weather_requests_in_a_failing_day() {
        let day = Duration::from_secs(24 * 3600);
        let (mut at, mut misses, mut attempts) = (Duration::ZERO, 0, 0);
        while at < day {
            attempts += 1;
            at += weather_retry_delay(false, &mut misses);
        }
        // A fixed 2-minute retry made 720 attempts.
        assert_eq!(attempts, 361);
    }

    #[test]
    fn reconnecting_clears_only_the_failure_back_off() {
        let deadline = Instant::now() + Duration::from_mins(4);
        let mut runtime = WidgetRuntime {
            weather_fail_count: 3,
            weather_retry_at: Some(deadline),
            ..WidgetRuntime::default()
        };
        runtime
            .weather_extra_retry
            .insert("failing".into(), deadline);
        runtime.weather_extra_fails.insert("failing".into(), 2);
        runtime
            .weather_extra_retry
            .insert("healthy".into(), deadline);

        // First sample, steady and downward levels, and unknown readings change nothing.
        for level in [Some(3), Some(3), Some(0), None, Some(0)] {
            runtime.note_weather_connectivity(level, Some(7));
            assert_eq!(runtime.weather_retry_at, Some(deadline), "{level:?}");
        }
        runtime.note_weather_connectivity(Some(3), Some(7));
        assert_eq!(runtime.weather_retry_at, None);
        assert_eq!(runtime.weather_fail_count, 0);
        assert_eq!(runtime.weather_extra_retry.len(), 1);
        assert!(runtime.weather_extra_retry.contains_key("healthy"));
    }

    #[test]
    fn every_improvement_in_reachability_retries_weather() {
        // Portal sign-in, VPN coming up and a constrained link clearing never pass through
        // "no connectivity".
        for (before, after) in [(0, 1), (1, 2), (1, 3), (2, 3)] {
            let mut runtime = WidgetRuntime {
                weather_fail_count: 2,
                weather_retry_at: Some(Instant::now() + Duration::from_mins(4)),
                ..WidgetRuntime::default()
            };
            runtime.note_weather_connectivity(Some(before), Some(7));
            assert!(runtime.weather_retry_at.is_some());
            runtime.note_weather_connectivity(Some(after), Some(7));
            assert_eq!(runtime.weather_retry_at, None, "{before} -> {after}");
            assert_eq!(runtime.weather_fail_count, 0);
        }
    }

    #[test]
    fn a_new_route_interface_retries_weather_at_the_same_level() {
        let cases = [
            (Some(7), Some(7), false),
            (Some(7), Some(12), true),
            (None, Some(7), true),
            (Some(7), None, false),
            (None, None, false),
        ];
        for (before, after, retries) in cases {
            let deadline = Instant::now() + Duration::from_mins(4);
            let mut runtime = WidgetRuntime {
                weather_fail_count: 2,
                weather_retry_at: Some(deadline),
                ..WidgetRuntime::default()
            };
            runtime.note_weather_connectivity(Some(3), before);
            assert_eq!(runtime.weather_retry_at, Some(deadline), "first sample");
            runtime.note_weather_connectivity(Some(3), after);
            assert_eq!(
                runtime.weather_retry_at.is_none(),
                retries,
                "{before:?} -> {after:?}"
            );
        }
    }

    #[test]
    fn disabling_weather_releases_the_cached_reading() {
        let (mut runtime, mut settings) = seeded_runtime();
        settings.set_widget_enabled("weather", false);
        runtime.release_disabled_widget_state(&settings);
        let cache = runtime.weather.lock().unwrap();
        assert_eq!(cache.city, "");
        assert_eq!(cache.temp_c, "");
        assert_eq!(
            cache.forecast_days,
            [] as [(
                std::string::String,
                std::string::String,
                std::string::String
            ); 0]
        );
        drop(cache);
        assert_eq!(runtime.weather_last_city, "");
        assert!(runtime.weather_retry_at.is_none());
    }

    #[test]
    fn disabling_bluetooth_battery_releases_rows_and_summary_cache() {
        let (mut runtime, mut settings) = seeded_runtime();
        settings.set_widget_enabled("bluetoothbattery", false);
        runtime.release_disabled_widget_state(&settings);
        assert!(runtime.bt_summary_pairs.lock().unwrap().is_none());
        assert!(runtime.notified_low_bt.is_empty());
        assert!(runtime.bt_battery.lock().unwrap().devices.is_empty());
    }

    #[test]
    fn runtime_lazy_initializes_stats_uptime() {
        let runtime = WidgetRuntime::with_settings(&DockSettings::default());
        assert_eq!(runtime.stats_uptime, "");
    }

    #[test]
    fn wireless_low_battery_alerts_respect_charging_overrides_hysteresis_and_cooldown() {
        let t0 = Instant::now();
        let mk =
            |id: &str, name: &str, pct: u32, charging: bool| telemetry::BluetoothBatteryDevice {
                id: id.to_owned(),
                name: name.to_owned(),
                percent: pct,
                kind: telemetry::BluetoothDeviceKind::Headphones,
                charging,
                stale: false,
                connected: true,
                source_label: "Bluetooth LE".to_owned(),
                sampled_at: Some(t0),
                secondary_level: None,
            };
        let mut notified = HashMap::new();
        let mut overrides = std::collections::BTreeMap::new();
        overrides.insert("bt:muted".to_owned(), -1);
        overrides.insert("bt:custom".to_owned(), 30);

        // Charging device at 10% never alerts; muted device never alerts; custom 30% alerts even when global=20.
        let batch = vec![
            mk("bt:charging", "Charge Buds", 10, true),
            mk("bt:muted", "Muted Mouse", 8, false),
            mk("bt:custom", "Custom Headset", 28, false),
            mk("bt:normal", "Normal Mouse", 18, false),
        ];
        let alerts =
            evaluate_wireless_low_battery_alerts(&batch, &[], 20, &overrides, &mut notified, t0);
        let ids: Vec<&str> = alerts.iter().map(|(id, _, _)| id.as_str()).collect();
        assert_eq!(ids, vec!["bt:custom", "bt:normal"]);

        // Immediate retry within cooldown emits nothing.
        let repeat = evaluate_wireless_low_battery_alerts(
            &batch,
            &[],
            20,
            &overrides,
            &mut notified,
            t0 + Duration::from_secs(60),
        );
        assert_eq!(repeat, Vec::new());

        // Rising above threshold + 5 clears hysteresis so dipping again re-alerts.
        let recovered = vec![mk("bt:normal", "Normal Mouse", 27, false)];
        assert_eq!(
            evaluate_wireless_low_battery_alerts(
                &recovered,
                &[],
                20,
                &overrides,
                &mut notified,
                t0 + Duration::from_secs(120),
            ),
            Vec::new()
        );
        let dipped = vec![mk("bt:normal", "Normal Mouse", 19, false)];
        assert_eq!(
            evaluate_wireless_low_battery_alerts(
                &dipped,
                &[],
                20,
                &overrides,
                &mut notified,
                t0 + Duration::from_secs(180),
            )
            .len(),
            1
        );

        // After cooldown elapses, still-low custom device alerts again.
        let after_cooldown = evaluate_wireless_low_battery_alerts(
            &[mk("bt:custom", "Custom Headset", 28, false)],
            &[],
            20,
            &overrides,
            &mut notified,
            t0 + WIRELESS_LOW_ALERT_COOLDOWN + Duration::from_secs(1),
        );
        assert_eq!(after_cooldown.len(), 1);
    }

    #[test]
    fn update_system_uptime_string_reuses_unchanged_buffer() {
        let mut buf = String::new();
        assert!(telemetry::update_system_uptime_string(&mut buf));
        assert_ne!(buf, "");
        let cap = buf.capacity();
        assert!(!telemetry::update_system_uptime_string(&mut buf));
        assert_eq!(buf.capacity(), cap);
    }

    #[test]
    fn disabling_stats_releases_top_process_rows_and_meters() {
        let (mut runtime, mut settings) = seeded_runtime();
        let pending = Arc::clone(&runtime.stats_top);
        runtime
            .stats_top_cpu
            .lock()
            .unwrap()
            .push(("busy".into(), None, 10.0));
        *runtime.stats_cpu_baseline.lock().unwrap() =
            Some((Instant::now(), HashMap::from([("busy".into(), 42)])));
        settings.set_widget_enabled("stats", false);
        runtime.release_disabled_widget_state(&settings);
        pending.lock().unwrap().push(TopProcessRow {
            name: "late".into(),
            bytes: 128,
            ..TopProcessRow::default()
        });
        assert_eq!(runtime.stats_top.lock().unwrap().len(), 0);
        assert_eq!(runtime.stats_top_cpu.lock().unwrap().len(), 0);
        assert!(runtime.stats_cpu_baseline.lock().unwrap().is_none());
        assert_eq!(runtime.cpu_pct, 0);
        assert_eq!(runtime.stats.cpu_history.as_vec(), [] as [f32; 0]);
    }

    #[test]
    fn netspeed_history_records_one_point_per_real_measurement() {
        let mut runtime = WidgetRuntime::default();
        // Throttled ticks (2/3/5 s polling or a second dock) repeat the same generation.
        for _ in 0..3 {
            runtime.record_net_history(Some((100, 10)), 1);
        }
        assert_eq!(runtime.net_down_history, VecDeque::from([100]));
        runtime.record_net_history(Some((300, 30)), 2);
        assert_eq!(runtime.net_down_history, VecDeque::from([100, 300]));
        assert_eq!(runtime.net_up_history, VecDeque::from([10, 30]));
        runtime.record_net_history(None, 3);
        assert!(runtime.net_down_history.is_empty());
        assert!(runtime.net_up_history.is_empty());
        runtime.record_net_history(Some((50, 5)), 4);
        assert_eq!(runtime.net_down_history, VecDeque::from([50]));
        // A released history refills from the current cached reading.
        runtime.net_down_history.clear();
        runtime.net_up_history.clear();
        runtime.record_net_history(Some((50, 5)), 4);
        assert_eq!(runtime.net_up_history, VecDeque::from([5]));
    }

    #[test]
    fn disabling_netspeed_releases_the_sparkline_history() {
        let (mut runtime, mut settings) = seeded_runtime();
        settings.set_widget_enabled("netspeed", false);
        runtime.release_disabled_widget_state(&settings);
        assert_eq!(runtime.net_down_history.len(), 0);
        assert_eq!(runtime.net_up_history.len(), 0);
    }

    #[test]
    fn disabling_one_widget_keeps_the_others() {
        let (mut runtime, mut settings) = seeded_runtime();
        settings.set_widget_enabled("weather", false);
        runtime.release_disabled_widget_state(&settings);
        assert_eq!(runtime.cpu_pct, 42);
        assert_eq!(runtime.stats_top.lock().unwrap().len(), 1);
        assert_ne!(runtime.net_down_history.len(), 0);
    }

    #[test]
    fn focus_mode_keeps_widget_data_for_the_return() {
        let (mut runtime, mut settings) = seeded_runtime();
        settings.focus_mode = true;
        runtime.release_disabled_widget_state(&settings);
        assert_eq!(runtime.weather.lock().unwrap().city, "Istanbul");
        assert_eq!(runtime.cpu_pct, 42);
        // Leaving Focus Mode must not release either: nothing was turned off.
        settings.focus_mode = false;
        runtime.release_disabled_widget_state(&settings);
        assert_eq!(runtime.weather.lock().unwrap().city, "Istanbul");
    }

    #[test]
    fn toggle_fingerprint_tracks_reloads_without_allocating() {
        let mut settings = DockSettings::default();
        let before = WidgetRuntime::widget_toggles_fingerprint(&settings);
        settings.set_widget_enabled("weather", true);
        let after_enable = WidgetRuntime::widget_toggles_fingerprint(&settings);
        assert_ne!(before, after_enable);
        settings.set_widget_enabled("weather", false);
        let after_disable = WidgetRuntime::widget_toggles_fingerprint(&settings);
        assert_ne!(after_enable, after_disable);
        settings.focus_mode = true;
        assert_ne!(
            after_disable,
            WidgetRuntime::widget_toggles_fingerprint(&settings)
        );
    }

    #[test]
    fn shared_poll_snapshot_samples_once_for_two_docks() {
        let settings = DockSettings::default();
        let mut first = WidgetRuntime::with_shared_telemetry(&settings);
        let mut second = WidgetRuntime::with_shared_telemetry(&settings);
        let shared = Arc::clone(&first.poll_snapshot);
        let stamp = Instant::now();
        let seeded = WidgetPollSnapshot::with_samples(
            vec![telemetry::DriveSpace {
                letter: 'Q',
                free_gb: 3.0,
                total_gb: 9.0,
            }],
            "ZZ".to_owned(),
            stamp,
        );
        *shared.lock().unwrap() = seeded;

        // Both docks poll inside the TTL: neither resamples, so the seeded reading survives.
        first.refresh_poll_snapshot(true, true, stamp + Duration::from_millis(100));
        second.refresh_poll_snapshot(true, true, stamp + Duration::from_millis(200));
        let letters = |snapshot: &WidgetPollSnapshot| {
            snapshot
                .drives
                .iter()
                .map(|drive| drive.letter)
                .collect::<Vec<_>>()
        };
        assert_eq!(letters(&first.poll_snapshot()), ['Q']);
        assert_eq!(letters(&second.poll_snapshot()), ['Q']);
        assert_eq!(second.poll_snapshot().keyboard_code, "ZZ");
        assert_eq!(shared.lock().unwrap().sampled_at(), Some(stamp));

        // A dock that needs neither input leaves the shared reading intact for the
        // other dock: the hub is never demand-gated from one dock.
        second.refresh_poll_snapshot(false, false, stamp + Duration::from_secs(5));
        assert_eq!(letters(&shared.lock().unwrap()), ['Q']);
        assert_eq!(letters(&second.poll_snapshot()), ['Q']);
        assert_eq!(second.poll_snapshot().keyboard_code, "ZZ");
    }

    #[test]
    fn shared_top_process_sweep_runs_once_for_two_docks() {
        let mut settings = DockSettings::default();
        settings.set_widget_enabled("stats", true);
        let mut first = WidgetRuntime::with_shared_telemetry(&settings);
        let mut second = WidgetRuntime::with_shared_telemetry(&settings);
        assert!(Arc::ptr_eq(&first.stats_top, &second.stats_top));

        // A sweep claimed by one dock suppresses the other dock's sweep.
        let stamp = Instant::now();
        *first.last_stats_top.lock().unwrap() = Some(stamp);
        first.stats_top_in_flight.store(true, Ordering::Release);
        second.sample_top_processes_async(stamp + Duration::from_secs(120));
        assert_eq!(*second.last_stats_top.lock().unwrap(), Some(stamp));
        assert!(second.stats_top_in_flight.load(Ordering::Acquire));
        first.stats_top_in_flight.store(false, Ordering::Release);

        // Disabling Stats clears the shared slots in place instead of detaching second.
        first.release_disabled_widget_state(&settings);
        first.stats_top.lock().unwrap().push(TopProcessRow {
            name: "late".to_owned(),
            bytes: 1,
            ..TopProcessRow::default()
        });
        settings.set_widget_enabled("stats", false);
        first.release_disabled_widget_state(&settings);
        assert!(first.stats_top.lock().unwrap().is_empty());
        assert!(Arc::ptr_eq(&first.stats_top, &second.stats_top));
        assert!(second.last_stats_top.lock().unwrap().is_none());
    }

    #[test]
    fn tick_keyboard_only_tracks_changes_respects_enabled_and_preserves_drives() {
        let drive = telemetry::DriveSpace {
            letter: 'C',
            free_gb: 40.0,
            total_gb: 100.0,
        };
        let mut settings = DockSettings::default();
        settings.set_widget_enabled("keyboard", false);
        settings.set_widget_enabled("storage", true);
        let mut runtime = WidgetRuntime::with_settings(&settings);
        let now = Instant::now();
        assert!(!runtime.poll_snapshot_shared);
        *runtime.poll_snapshot.lock().unwrap() = WidgetPollSnapshot::with_fixed_samples(
            vec![drive.clone()],
            vec![drive],
            "\u{3042}".to_owned(),
            now,
        );
        for source in PollSource::ALL {
            runtime
                .poll_deadlines
                .note(source, now + Duration::from_secs(5));
        }
        runtime.poll_deadlines.note(PollSource::Keyboard, now);

        // Disabled keyboard widget never samples and preserves private drives.
        let mut calls = 0usize;
        assert!(!runtime.tick_keyboard_only_at(&settings, now, |_, _| calls += 1));
        assert_eq!(calls, 0);
        assert_eq!(runtime.poll_snapshot().drives.len(), 1);
        assert_eq!(runtime.poll_snapshot().fixed_ready_drives.len(), 1);

        // Enabled with unchanged symbol returns false (no repaint) and keeps drives.
        settings.set_widget_enabled("keyboard", true);
        assert!(!runtime.tick_keyboard_only_at(&settings, now, |snap, _| {
            calls += 1;
            snap.keyboard_code = "\u{3042}".to_owned();
        }));
        assert_eq!(calls, 1);
        assert_eq!(runtime.poll_snapshot().drives.len(), 1);
        assert_eq!(runtime.poll_snapshot().fixed_ready_drives.len(), 1);
        assert_eq!(
            runtime.poll_deadlines.next_delay(now),
            Some(widget_snapshot::KEYBOARD_POLL_TTL)
        );

        // Deadline not due yet skips sampling.
        assert!(!runtime.tick_keyboard_only_at(
            &settings,
            now + Duration::from_millis(50),
            |_, _| calls += 1,
        ));
        assert_eq!(calls, 1);

        // Changed Japanese IME symbol returns true, preserves drives, and stays fast.
        let tick2 = now + widget_snapshot::KEYBOARD_POLL_TTL;
        assert!(runtime.tick_keyboard_only_at(&settings, tick2, |snap, _| {
            calls += 1;
            snap.keyboard_code = "A".to_owned();
        }));
        assert_eq!(calls, 2);
        assert_eq!(runtime.poll_snapshot().keyboard_code, "A");
        assert_eq!(runtime.poll_snapshot().drives.len(), 1);
        assert_eq!(runtime.poll_snapshot().fixed_ready_drives.len(), 1);
        assert_eq!(
            runtime.poll_deadlines.next_delay(tick2),
            Some(widget_snapshot::KEYBOARD_POLL_TTL)
        );

        // Switching to a non-Japanese layout returns true and backs off to LIVE_POLL_TTL.
        let tick3 = tick2 + widget_snapshot::KEYBOARD_POLL_TTL;
        assert!(runtime.tick_keyboard_only_at(&settings, tick3, |snap, _| {
            snap.keyboard_code = "EN".to_owned();
        }));
        assert_eq!(runtime.poll_snapshot().keyboard_code, "EN");
        assert_eq!(runtime.poll_snapshot().drives.len(), 1);
        assert_eq!(
            runtime.poll_deadlines.next_delay(tick3),
            Some(LIVE_POLL_TTL)
        );
    }

    #[test]
    fn refresh_keyboard_snapshot_and_fast_poll_guard_non_ja_and_private_drives() {
        let now = Instant::now();
        let drive = telemetry::DriveSpace {
            letter: 'D',
            free_gb: 20.0,
            total_gb: 50.0,
        };
        let mut settings = DockSettings::default();
        settings.set_widget_enabled("keyboard", true);
        let mut runtime = WidgetRuntime::with_settings(&settings);
        *runtime.poll_snapshot.lock().unwrap() = WidgetPollSnapshot::with_fixed_samples(
            vec![drive.clone()],
            vec![drive],
            "JA".to_owned(),
            now,
        );
        for source in PollSource::ALL {
            runtime
                .poll_deadlines
                .note(source, now + Duration::from_secs(5));
        }
        runtime.poll_deadlines.note(
            PollSource::Keyboard,
            now + widget_snapshot::KEYBOARD_POLL_TTL,
        );

        // Active JA layout with earliest Keyboard deadline arms exact.
        assert!(runtime.next_poll_is_keyboard(now, &settings));

        // Disabling the widget turns exact arming off even while Keyboard is earliest.
        settings.set_widget_enabled("keyboard", false);
        assert!(!runtime.next_poll_is_keyboard(now, &settings));
        settings.set_widget_enabled("keyboard", true);

        // Refreshing keyboard snapshot alone never clears private drives.
        assert!(runtime.refresh_keyboard_snapshot_with(now, |snap, _| {
            snap.keyboard_code = "EN".to_owned();
        }));
        assert_eq!(runtime.poll_snapshot().drives.len(), 1);
        assert_eq!(runtime.poll_snapshot().fixed_ready_drives.len(), 1);
        // Non-Japanese layout must never arm exact tolerance.
        assert!(!runtime.next_poll_is_keyboard(now, &settings));
    }

    #[test]
    fn ime_symbol_preserves_cached_ja_display_name_without_reloading_layouts() {
        let cached = vec![
            (
                0x0409,
                "EN".to_owned(),
                "English (United States)".to_owned(),
            ),
            (0x0411, "JA".to_owned(), "Japanese (Japan)".to_owned()),
        ];
        for symbol in ["\u{3042}", "\u{30a2}", "\u{ff71}", "\u{ff21}", "A", "JA"] {
            let mut reloaded = false;
            let name = crate::chips::keyboard_display_name(Some(&cached), symbol, false, || {
                reloaded = true;
                Vec::new()
            });
            assert_eq!(name, "Japanese (Japan)");
            assert!(!reloaded, "cached JA layout must be reused for {symbol:?}");
        }

        let mut reloaded = false;
        let name = crate::chips::keyboard_display_name(Some(&cached), "EN", false, || {
            reloaded = true;
            Vec::new()
        });
        assert_eq!(name, "English (United States)");
        assert!(!reloaded);
    }
}
