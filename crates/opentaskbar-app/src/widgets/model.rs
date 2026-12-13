#![allow(clippy::struct_excessive_bools)]
use crate::widgets::*;

/// Per-extra-city weather caches, keyed by trimmed lower-cased city name.
pub(crate) type WeatherExtraCaches =
    std::collections::HashMap<String, Arc<Mutex<telemetry::WeatherCache>>>;

/// Per-extra-location prayer runtimes, keyed by selection fingerprint.
pub(crate) type PrayerExtraRuntimes =
    std::collections::HashMap<String, Arc<Mutex<telemetry::PrayerRuntime>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkPickerFocus {
    Wifi,
    Bluetooth,
}

/// Result of a direct left-click on a dock widget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectClickOutcome {
    Handled,
    Failed,
    SettingsChanged,
    OpenFlyout,
    OpenNetworkFlyout(NetworkPickerFocus),
}

#[derive(Debug, Clone, PartialEq)]
pub struct IslandDetailRow {
    pub label: String,
    pub value: String,
    pub progress: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IslandDetailAction {
    pub id: String,
    pub label: String,
    pub primary: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IslandStatsMetricKind {
    Cpu,
    Memory,
    Gpu,
    GpuTemperature,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IslandStatsMetric {
    pub kind: IslandStatsMetricKind,
    pub label: String,
    pub value: String,
    pub ratio: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IslandStatsProcessMemory {
    pub name: String,
    pub value: String,
    pub ratio: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum IslandStatsProcesses {
    Ready(Vec<IslandStatsProcessMemory>),
    Loading,
    Empty,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IslandStatsDetail {
    pub metrics: Vec<IslandStatsMetric>,
    pub processes_title: String,
    pub process_memory_label: String,
    pub processes: IslandStatsProcesses,
    pub process_status_message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IslandDevIcon {
    GitHub,
    PullRequest,
    Issue,
    Star,
    GitBranch,
    Linear,
    Supabase,
    Resend,
    LeetCode,
    Plausible,
    DataFast,
    Dub,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IslandDevBadgeTone {
    Open,
    Merged,
    Closed,
    Neutral,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IslandDevListItem {
    pub is_pr: bool,
    pub title: String,
    pub number: String,
    pub badge: String,
    pub tone: IslandDevBadgeTone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IslandDevStatCell {
    pub value: String,
    pub label: String,
    pub accent_positive: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum IslandDevBody {
    /// GitHub PR & Issues list (`dev_github_notifications`).
    GitHubList {
        items: Vec<IslandDevListItem>,
        empty_message: Option<String>,
    },
    /// GitHub Contributions heatmap (`dev_github_activity`): 7 rows x N cols, 2px gap, 2px radius.
    Heatmap {
        cells: Vec<u8>,
        less_label: String,
        more_label: String,
    },
    /// GitHub Stars (`dev_github_overview`): star count + delta on top, area/line chart below.
    StarsChart {
        total_stars: String,
        delta_text: Option<String>,
        delta_positive: bool,
        points: Vec<f32>,
    },
    /// Clean minimal stat grid (Linear, Supabase, Resend, LeetCode, GitStatus, GitHubActivity, Analytics).
    StatGrid {
        columns: u8,
        boxed: bool,
        cells: Vec<IslandDevStatCell>,
        /// Optional quota/progress bar below the stat grid (e.g. Resend).
        progress: Option<(f32, String)>,
        /// Optional line sparkline below the stat grid (e.g. Plausible / DataFast / Dub).
        sparkline: Option<Vec<f32>>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct IslandDevDetail {
    pub icon: IslandDevIcon,
    pub title: String,
    pub meta: String,
    pub meta_positive: bool,
    pub body: IslandDevBody,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IslandDetailSpec {
    pub widget_id: String,
    pub title: String,
    pub headline: String,
    pub subtitle: String,
    pub rows: Vec<IslandDetailRow>,
    pub actions: Vec<IslandDetailAction>,
    pub has_full_flyout: bool,
    pub stats: Option<IslandStatsDetail>,
    /// Twitch / Kick / YouTube live card content (preview, channel, timeline, link).
    pub live: Option<IslandLiveDetail>,
    /// Dedicated card of the productivity widgets (World Clock, notes, clips, Keep Awake).
    pub productivity: Option<super::island_productivity::ProductivityDetail>,
    pub dev: Option<IslandDevDetail>,
}

pub struct AudioDetailCache {
    pub(crate) checked: Instant,
    pub(crate) out_name: Option<String>,
    pub(crate) mic: Option<(u32, bool)>,
}

pub struct KeyboardLayoutsCache {
    pub(crate) checked: Instant,
    pub(crate) layouts: Vec<(isize, String, String)>,
}

pub struct TooltipTextCache {
    pub(crate) id: &'static str,
    pub(crate) sub: Option<u8>,
    /// Settings that change tooltip text (city/unit/device names) must invalidate the cache
    /// immediately, not after the 500 ms TTL.
    pub(crate) settings_key: String,
    pub(crate) text: String,
    pub(crate) checked: Instant,
}

pub fn tooltip_settings_key(settings: &DockSettings) -> String {
    format!(
        "{}|{:?}|{}|{}|{}|{}|{}|{}|{}|{}",
        settings.weather_city,
        weather_unit(settings),
        setting_str(settings, "WeatherUnit").unwrap_or_default(),
        setting_str(settings, "AudioOutputDevice").unwrap_or_default(),
        twitch_channels(settings).join(","),
        settings.brightness_unison(),
        settings.youtube_channel_id,
        settings.markets_symbols().join(","),
        settings.crypto_watchlist().join(","),
        settings.stock_market_symbols().join(","),
    )
}

/// Cached top-process row: display name, real executable icon, working-set bytes,
/// and the process's share of total machine CPU (%) between the last two sweeps
/// (`None` on the first sweep, for newly started processes, and near-zero shares).
pub type TopProcessRow = (
    String,
    Option<crate::ui::flyout::FlyoutIcon>,
    u64,
    Option<f32>,
);

/// Cached busiest-process row: display name, real executable icon, share of total CPU (%).
pub type TopCpuRow = (String, Option<crate::ui::flyout::FlyoutIcon>, f32);

/// Cumulative per-name CPU times of the previous process sweep and when it ran.
pub type CpuTimeBaseline = (Instant, HashMap<String, u64>);

/// Active sort column of the Stats flyout process table (Task Manager style).
/// Memory descending is the historical default; clicking a column header in
/// the live flyout switches the column (always descending, Name ascending).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StatsProcessSort {
    Name,
    Cpu,
    #[default]
    Memory,
}

/// Cached `(telemetry_revision, rendered_rows)` snapshot for Dynamic Island Bluetooth HUDs.
pub type BtSummaryPairsCache = (u64, Vec<(String, u8)>);

pub struct WidgetRuntime {
    pub(crate) stats: telemetry::SystemStatsSampler,
    pub(crate) net: telemetry::NetSpeedSampler,
    pub(crate) cpu_pct: u32,
    pub(crate) ram_pct: u32,
    pub(crate) stats_uptime: String,
    pub(crate) stats_top: Arc<Mutex<Vec<TopProcessRow>>>,
    pub(crate) last_stats_top: Option<Instant>,
    /// Live-update handle of the open Stats flyout (`is_closed()` once dismissed). The
    /// background top-process sweep runs at 5 s while it is open and backs off to 60 s
    /// otherwise, so the idle dock stops scanning ~1,024 processes every 5 seconds.
    pub(crate) stats_live_update: Arc<Mutex<Option<flyout::LiveUpdateHandle>>>,
    /// Coalesces background top-process sampling: the live flyout may not spawn a new thread
    /// on every 1 Hz refresh tick.
    pub(crate) stats_top_in_flight: Arc<AtomicBool>,
    /// Busiest processes by CPU share between the last two sweeps (island Stats card).
    pub(crate) stats_top_cpu: Arc<Mutex<Vec<TopCpuRow>>>,
    /// Sort column chosen in the Stats flyout process table header.
    pub(crate) stats_process_sort: StatsProcessSort,
    pub(crate) stats_cpu_baseline: Arc<Mutex<Option<CpuTimeBaseline>>>,
    /// Last time the expanded island Stats card was built; keeps the sweep at 5 s while shown.
    pub(crate) stats_island_seen: Option<Instant>,
    /// GPU utilization percent (`SystemStatsWidget` GPU meter).
    pub(crate) gpu_pct: u32,
    /// GPU die temperature in °C (reference GPU temperature meter).
    pub(crate) gpu_temp_c: Option<u32>,
    /// Engine name from the 1 Hz GPU probe, cached so flyouts never sample GPU counters.
    pub(crate) gpu_engine_name: String,
    /// Consecutive failed GPU probes; reference hides the GPU meters after 5 misses.
    pub(crate) gpu_misses: u32,
    /// Consecutive successful GPU probes; reference requires 2 samples before showing meters.
    pub(crate) gpu_samples: u32,
    /// Thermal state 0 = normal, 1 = warning (>=70 °C), 2 = critical (>=85 °C).
    pub(crate) gpu_thermal_state: u8,
    /// `SystemStatsWidget`: 5 samples to enter a hotter band, 2 to leave it.
    pub(crate) gpu_thermal_enter: u8,
    pub(crate) gpu_thermal_exit: u8,
    /// Number of active stat columns on the Dock chip (1..=4), synced on `tick` for dynamic width.
    pub(crate) stats_col_count: u8,
    /// Cached dynamic widths updated on `tick` so `widget_width_dips(id)` reflects live settings.
    pub(crate) clock_width: f32,
    pub(crate) weather_width: f32,
    pub(crate) netspeed_width: f32,
    pub(crate) storage_width: f32,
    pub(crate) bt_width: f32,
    pub(crate) prayer_width: f32,
    pub(crate) brightness_width: f32,
    /// Lazy async multi-monitor brightness controller (zero background threads until used).
    pub(crate) brightness: Arc<brightness::BrightnessController>,
    /// Active wakeup handle while the `brightness` flyout is open.
    pub(crate) brightness_live_update: Arc<Mutex<Option<flyout::LiveUpdateHandle>>>,
    /// Accumulated mouse-wheel delta for brightness stepping (`120` = one configured step).
    pub(crate) brightness_wheel_remainder: i32,
    pub(crate) last_brightness_poll: Option<Instant>,
    /// Rolling 10-sample throughput history (bytes/sec) for the NetSpeed sparkline chip.
    pub(crate) net_down_history: VecDeque<u64>,
    pub(crate) net_up_history: VecDeque<u64>,
    /// While a widget flyout runs, the widget whose flyout samples its own
    /// readings on each live tick; the background tick leaves that sampling out.
    pub(crate) flyout_samples_widget: Option<&'static str>,
    /// Finance widget whose Dock card is open; see [`WidgetRuntime::set_dock_card`].
    pub(crate) dock_card_widget: Option<&'static str>,
    pub(crate) dock_card_day_change_pending: bool,
    /// Local minute of day when the current Received / Sent totals started.
    pub(crate) net_session_since: Option<u32>,
    pub(crate) audio_vol: u32,
    pub(crate) audio_muted: bool,
    /// Accumulated wheel delta for 120-delta = 5% volume steps.
    pub(crate) volume_wheel_remainder: i32,
    pub(crate) stopwatch_running: bool,
    pub(crate) stopwatch_secs: u64,
    /// Dedicated fractional accumulator for the stopwatch so centiseconds freeze while paused.
    pub(crate) stopwatch_debt_secs: f64,
    pub(crate) stopwatch_laps: Vec<(u64, u32)>,
    /// Centiseconds elapsed within the current second (mm:ss.cc display).
    pub(crate) stopwatch_cs: u32,
    pub(crate) countdown_running: bool,
    pub(super) countdown_default_secs: u64,
    pub(crate) countdown_total_secs: u64,
    pub(crate) countdown_remaining_secs: u64,
    /// Shared focus/break session (chip, flyout and island see the same state).
    pub(crate) focus: SharedFocusSession,
    /// Keep Awake session and its thread-affine OS power request (dock UI thread only).
    pub(crate) awake: awake::AwakeController,
    /// Legacy mirror kept in sync for callers that read these directly.
    pub(crate) focus_running: bool,
    pub(crate) focus_preset_mins: u64,
    pub(crate) focus_remaining_secs: u64,
    pub(crate) focus_completed: u32,
    /// Tokenless Twitch live state. Empty until the widget is enabled and configured.
    pub(crate) twitch: Arc<Mutex<telemetry::TwitchCache>>,
    /// Zero-login Kick live & follower state. Empty until enabled and configured.
    pub(crate) kick: Arc<Mutex<telemetry::KickCache>>,
    /// Live-update handle of the open Kick flyout (`None` once dismissed).
    pub(crate) kick_live_update: Arc<Mutex<Option<flyout::LiveUpdateHandle>>>,
    pub(crate) weather: Arc<Mutex<telemetry::WeatherCache>>,
    /// Per-extra-city weather caches keyed by trimmed lower-cased city name.
    /// The primary city keeps using `weather` above (byte-identical legacy path).
    pub(crate) weather_extra: Arc<Mutex<WeatherExtraCaches>>,
    pub(crate) weather_extra_retry: std::collections::HashMap<String, Instant>,
    pub(crate) weather_last_city: String,
    pub(crate) weather_fail_count: u32,
    pub(crate) weather_retry_at: Option<Instant>,
    pub(crate) currency: Arc<Mutex<telemetry::CurrencyCache>>,
    /// Caches of the additional currency pairs (`currency:<BASE>-<QUOTE>` dock chips).
    pub(crate) currency_pairs: Arc<Mutex<telemetry::CurrencyPairCaches>>,
    pub(crate) crypto: Arc<Mutex<telemetry::CryptoCache>>,
    pub(crate) converter_amount: f64,
    pub(crate) converter_base: usize,
    pub(crate) stock_market: Arc<Mutex<telemetry::StockMarketCache>>,
    /// Caches of additional Stock Market symbols (`stockmarket:<SYMBOL>` dock chips).
    pub(crate) stock_market_extra: Arc<Mutex<telemetry::StockMarketCaches>>,
    pub(crate) git_status: Arc<Mutex<telemetry::GitStatusCache>>,
    /// Caches of the additional Git Status repositories (`gitstatus:<n>` chips).
    pub(crate) git_status_extra: Vec<Arc<Mutex<telemetry::GitStatusCache>>>,
    pub(crate) github_activity: Arc<Mutex<telemetry::GitHubActivityCache>>,
    /// Caches of the additional GitHub usernames (`githubactivity:<n>` chips).
    pub(crate) github_activity_extra: Vec<Arc<Mutex<telemetry::GitHubActivityCache>>>,
    pub(crate) github_activity_alert_repository: Option<String>,
    pub(crate) github_activity_alert_account: Option<String>,
    pub(crate) github_activity_alert_credential_revision: Option<u32>,
    pub(crate) github_activity_alert_review_count: Option<u32>,
    pub(crate) email_activity: Arc<Mutex<telemetry::EmailActivityCache>>,
    /// Enabled Prayer widget state. The struct itself is tiny; its contents stay
    /// `None`/default until the widget is enabled and configured, so no thread,
    /// timer, cache read or allocation happens before that.
    pub(crate) prayer: std::sync::LazyLock<Arc<Mutex<telemetry::PrayerRuntime>>>,
    /// Per-extra-location prayer runtimes keyed by selection fingerprint.
    pub(crate) prayer_extra: std::sync::LazyLock<Arc<Mutex<PrayerExtraRuntimes>>>,
    pub(crate) prayer_extra_retry: std::collections::HashMap<String, Instant>,
    /// Live-update handle of the open Prayer flyout (`is_closed()` once dismissed).
    pub(crate) prayer_live_update:
        std::sync::LazyLock<Arc<Mutex<Option<flyout::LiveUpdateHandle>>>>,
    /// Last normalized prayer selection; a change reloads the cache and re-arms reminders.
    pub(crate) prayer_last_key: Option<String>,
    /// Reminder the tick coordinator accepted and the dock has not delivered yet.
    pub(crate) pending_prayer_reminder: Option<telemetry::PendingPrayerReminder>,
    /// Earliest automatic prayer transaction retry (back-off while offline); manual
    /// refreshes ignore it.
    pub(crate) prayer_retry_at: Option<Instant>,
    /// Lazy Markets cache (zero allocation and zero network requests until enabled).
    pub(crate) markets: std::sync::LazyLock<Arc<Mutex<telemetry::MarketsCache>>>,
    /// Live-update handle of the open Markets flyout (`is_closed()` once dismissed).
    pub(crate) markets_live_update:
        std::sync::LazyLock<Arc<Mutex<Option<flyout::LiveUpdateHandle>>>>,
    pub(crate) bt_battery: Arc<Mutex<telemetry::BluetoothBatteryCache>>,
    /// Revision-gated cache of the rendered `(name, percent)` Bluetooth HUD rows, so the
    /// 400 ms visibility tick clones the existing Vec instead of re-locking, re-labelling
    /// and re-allocating every row on every tick while readings are unchanged.
    pub(crate) bt_summary_pairs: Mutex<Option<BtSummaryPairsCache>>,
    /// Monotonic refresh generation; every worker result is tagged with the generation it
    /// started with so a late result never replaces a newer snapshot.
    pub(crate) wb_generation: Arc<AtomicU64>,
    /// Single atomic refresh queue holding in-flight state plus any pending `(settings, force)`
    /// follow-up request so mid-poll setting changes never run against a stale clone.
    pub(crate) wb_queue: Arc<Mutex<WirelessRefreshQueue>>,
    /// Active wakeup handle while the `bluetoothbattery` flyout is open, so background
    /// refresh completion updates the open flyout immediately via `LiveEvent::Update`.
    pub(crate) wb_live_update: Arc<Mutex<Option<flyout::LiveUpdateHandle>>>,
    pub(crate) last_wb_poll: Option<Instant>,
    pub(crate) notified_low_bt: HashSet<String>,
    pub(crate) ai_usage: Arc<Mutex<telemetry::AiUsageCache>>,
    pub(crate) social: Arc<Mutex<telemetry::SocialCache>>,
    /// Full `ai_fetch_full` payloads keyed by provider id. Never rendered as `default()`: the
    /// flyout reads the last successfully fetched spend / breakdown / reset / plan / limit data.
    pub(crate) ai_full: Arc<Mutex<HashMap<String, (Instant, telemetry::AiFullDetail)>>>,
    pub(crate) ai_full_in_flight: Arc<Mutex<AiFullFlightState>>,
    /// Earliest automatic retry after a failed full-detail fetch, keyed by provider id.
    pub(crate) ai_full_retry_at: Arc<Mutex<HashMap<String, Instant>>>,
    /// Shared cache for opt-in Developer analytics widgets (Plausible, DataFast, Dub).
    pub(crate) analytics: Arc<Mutex<telemetry::AnalyticsCache>>,
    /// Live-update handle of an open analytics flyout so background refreshes repaint immediately.
    pub(crate) analytics_live_update: Arc<Mutex<Option<flyout::LiveUpdateHandle>>>,
    pub(crate) media_session: Arc<Mutex<telemetry::MediaSessionSnapshot>>,
    /// Revision-gated ambient color palette extracted from `media_session.cover_pixels`.
    pub(crate) media_palette: Mutex<media_ambient::AmbientPaletteCache>,
    /// Seek-anchored media clock; rejects stale SMTC echoes after a confirmed seek.
    pub(crate) media_timeline: MediaTimeline,
    /// Pointer-owned seek position while the user drags the timeline; provider samples cannot
    /// overwrite it. Cleared on release, capture loss, track/session change and media close.
    pub(crate) media_drag: Option<MediaDrag>,
    /// Last tick at which a playing or paused media item was present (drives the opt-in
    /// "hide Media when idle" setting).
    pub(crate) media_last_present: Option<Instant>,
    /// Coalesced media seek queue: at most one WinRT seek in flight, latest target wins.
    pub(crate) media_seek: telemetry::SeekCoalescer,
    /// Last non-empty media session identity observed in `sync_media_timeline`; used to detect
    /// real track/session transitions without clearing pending seeks on transient empty samples.
    pub(crate) last_media_session_identity: String,
    /// Monotonic epoch backing every `MediaTimeline` timestamp.
    pub(crate) timeline_epoch: Instant,
    /// 1 s TTL cache for disk / keyboard reads made by chip renderers on every VSync.
    pub(crate) poll_snapshot: WidgetPollSnapshot,
    /// User-owned note and task records. Loading and writes happen outside render callbacks.
    pub(crate) local_widget_store: Mutex<super::local_widgets::LocalWidgetStore>,
    /// Multi-stream NetSpeed test controller.
    pub(crate) speedtest: SpeedTestController,
    /// LibreSpeed servers for the NetSpeed flyout's server picker.
    pub(crate) speedtest_servers: speedtest::SpeedTestServerList,
    /// Calendar day reminders and the next one due.
    pub(crate) reminders: super::reminders::ReminderService,
    /// Hardware summary loaded once in the background when the System Stats
    /// flyout opens (CPU and primary GPU model names for the 2x2 cards).
    pub(crate) system_info: Arc<Mutex<Option<super::system_info::SystemInfo>>>,
    pub(crate) system_info_loading: Arc<AtomicBool>,
    pub(crate) shutdown_timer: super::shutdown_timer::ShutdownTimer,
    /// Sticky Notes, read once the widget is enabled.
    pub(crate) sticky_notes: super::sticky_notes::NoteService,
    /// Per-application traffic from the optional elevated network monitor.
    pub(crate) net_monitor: NetMonitorClient,
    /// Shared hover intent coordinator (calls the pub API from its mouse handlers).
    pub hover: WidgetHoverCoordinator,
    pub(crate) night_light_on: bool,
    /// Real Wi-Fi / Bluetooth radio states (C4 `platform::radio`).
    pub(crate) wifi_on: bool,
    pub(crate) bluetooth_on: bool,
    pub(crate) radio_loading: bool,
    pub(crate) radio_unavailable: bool,
    /// Pending target of a radio toggle, reconciled against the real state on the next poll.
    pub(crate) wifi_target: Option<bool>,
    pub(crate) bluetooth_target: Option<bool>,
    pub(crate) radio_denied: bool,
    pub(crate) radio_failed: bool,
    pub(crate) battery_anim_start: Instant,
    pub(crate) battery_charging: bool,
    pub(crate) keyboard_override: Option<(String, Instant)>,
    /// Sticky external foreground target: our own dock/flyout can take focus between scroll
    /// events, but the layout change must still go to the app the user was typing in.
    pub(crate) keyboard_target_hwnd: Option<usize>,
    pub(crate) last_tick: Instant,
    /// Fractional seconds carried between ticks: a 16 ms animation tick must not consume
    /// the 1 s delta that the 2 s widget timer is about to deliver.
    pub(crate) tick_debt_secs: f64,
    /// Sensor polling is capped at 1 Hz; hover/click refreshes only rebuild chip specs.
    pub(crate) last_poll: Option<Instant>,
    pub(crate) last_night_light_check: Option<Instant>,
    pub(crate) tooltip_text: Option<TooltipTextCache>,
    /// 5 s TTL cache for `ai_provider_detected` so Dynamic Island detail frames never
    /// repeat PATH scans or DPAPI/filesystem credential probes at VSync frequency.
    pub(crate) ai_detected_cache: HashMap<&'static str, (Instant, bool)>,
    /// 1 s TTL cache for `(default_output_device_name, mic_state)` so `island_detail_spec("audio")`
    /// never initializes COM + `MMDeviceEnumerator` on every frame.
    pub(crate) audio_detail_cache: Option<AudioDetailCache>,
    /// 2 s TTL cache for `installed_keyboard_layouts` so `island_detail_spec("keyboard")`
    /// never repeats `GetLocaleInfoW` queries at VSync frequency.
    pub(crate) keyboard_layouts_cache: Option<KeyboardLayoutsCache>,
    /// Lazy N6 Synced Lyrics cache (`None` unless `media_lyrics_enabled` is true).
    pub(crate) lyrics: Option<Box<lyrics::LyricsCache>>,
    /// Active pinned city ID for the offline World Clock chip/flyout.
    pub(crate) worldclock_active_id: Option<String>,
    /// Enable-bitmask of the release-managed widgets seen by the last release pass (`None`
    /// before the first pass). A settings reload that turns a widget off changes this mask and
    /// releases that widget's retained buffers.
    pub(crate) release_mask: Option<u64>,
    /// Fingerprint of the raw widget toggles checked by the last release pass. Hashing is
    /// allocation-free, so `tick` re-checks it every frame and only rescans the enabled set when
    /// a settings reload actually changed something.
    pub(crate) release_fingerprint: Option<u64>,
}

/// Single-flight state for full AI detail fetches: the in-flight set and
/// the generation counter live under one mutex so claiming a slot and
/// capturing its generation are atomic. Disabling the AI widget bumps the
/// generation (`invalidate`), and a worker started before that can neither
/// write its (now other-account) result back nor release a newer claim —
/// the resurrection the bare `HashSet` allowed.
#[derive(Default)]
pub(crate) struct AiFullFlightState {
    pub(crate) generation: u64,
    pub(crate) in_flight: HashSet<String>,
}

impl AiFullFlightState {
    /// Claims the slot for `id`, returning the generation the worker must
    /// commit against, or `None` when a fetch is already running.
    pub(crate) fn claim(&mut self, id: &str) -> Option<u64> {
        if !self.in_flight.insert(id.to_owned()) {
            return None;
        }
        Some(self.generation)
    }

    /// Bumps the generation and drops every claim (widget disabled). Claims
    /// are re-created by the next `claim`; stale workers fail the generation
    /// check and cannot release the new claim because their captured
    /// generation no longer matches.
    pub(crate) fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.in_flight.clear();
        self.in_flight.shrink_to_fit();
    }

    /// Releases `id`'s claim only when it still belongs to `generation`.
    pub(crate) fn release_claim(&mut self, id: &str, generation: u64) {
        if self.generation == generation {
            self.in_flight.remove(id);
        }
    }

    pub(crate) fn is_current(&self, generation: u64) -> bool {
        self.generation == generation
    }
}

/// Process-wide shared SMTC media snapshot so multi-monitor `WidgetRuntime` instances
/// (`ShowOnAllMonitors: true`, `SecondaryWidgets: true`) share a single snapshot,
/// `in_flight` guard, and poll throttle instead of racing independent SMTC refreshes.
static SHARED_MEDIA_SESSION: LazyLock<Arc<Mutex<telemetry::MediaSessionSnapshot>>> =
    LazyLock::new(|| Arc::new(Mutex::new(telemetry::MediaSessionSnapshot::default())));

pub(crate) fn shared_media_session() -> Arc<Mutex<telemetry::MediaSessionSnapshot>> {
    Arc::clone(&SHARED_MEDIA_SESSION)
}

fn initial_media_session() -> Arc<Mutex<telemetry::MediaSessionSnapshot>> {
    #[cfg(not(test))]
    {
        shared_media_session()
    }
    #[cfg(test)]
    {
        Arc::new(Mutex::new(telemetry::MediaSessionSnapshot::default()))
    }
}

impl Default for WidgetRuntime {
    fn default() -> Self {
        Self::with_settings(&DockSettings::default())
    }
}

impl WidgetRuntime {
    pub(crate) fn with_settings(settings: &DockSettings) -> Self {
        let countdown_default_secs = u64::from(settings.countdown_default_minutes()) * 60;
        Self {
            stats: telemetry::SystemStatsSampler::default(),
            net: telemetry::NetSpeedSampler::default(),
            cpu_pct: 0,
            ram_pct: 0,
            stats_uptime: telemetry::system_uptime_string(),
            stats_top: Arc::new(Mutex::new(Vec::new())),
            last_stats_top: None,
            stats_live_update: Arc::new(Mutex::new(None)),
            stats_top_in_flight: Arc::new(AtomicBool::new(false)),
            stats_top_cpu: Arc::new(Mutex::new(Vec::new())),
            stats_process_sort: StatsProcessSort::default(),
            stats_cpu_baseline: Arc::new(Mutex::new(None)),
            stats_island_seen: None,
            gpu_pct: 0,
            gpu_temp_c: None,
            gpu_engine_name: String::new(),
            gpu_misses: 0,
            gpu_samples: 0,
            gpu_thermal_state: 0,
            gpu_thermal_enter: 0,
            gpu_thermal_exit: 0,
            stats_col_count: 2,
            clock_width: 148.0,
            weather_width: crate::widgets::weather_width_dips_for(settings),
            netspeed_width: 156.0,
            storage_width: 124.0,
            bt_width: 78.0,
            prayer_width: 152.0,
            brightness_width: brightness_width_dips(settings.brightness_show_percent()),
            brightness: Arc::new(brightness::BrightnessController::new()),
            brightness_live_update: Arc::new(Mutex::new(None)),
            brightness_wheel_remainder: 0,
            last_brightness_poll: None,
            net_down_history: VecDeque::new(),
            net_up_history: VecDeque::new(),
            flyout_samples_widget: None,
            dock_card_widget: None,
            dock_card_day_change_pending: false,
            net_session_since: None,
            audio_vol: 50,
            audio_muted: false,
            volume_wheel_remainder: 0,
            stopwatch_running: false,
            stopwatch_secs: 0,
            stopwatch_debt_secs: 0.0,
            stopwatch_laps: Vec::new(),
            stopwatch_cs: 0,
            countdown_running: false,
            countdown_default_secs,
            countdown_total_secs: countdown_default_secs,
            countdown_remaining_secs: countdown_default_secs,
            focus: SharedFocusSession::default(),
            awake: awake::AwakeController::default(),
            focus_running: false,
            focus_preset_mins: 25,
            focus_remaining_secs: 25 * 60,
            focus_completed: 0,
            twitch: Arc::new(Mutex::new(telemetry::TwitchCache::default())),
            kick: Arc::new(Mutex::new(telemetry::KickCache::default())),
            kick_live_update: Arc::new(Mutex::new(None)),
            weather: Arc::new(Mutex::new(telemetry::WeatherCache::default())),
            weather_extra: Arc::new(Mutex::new(std::collections::HashMap::new())),
            weather_extra_retry: std::collections::HashMap::new(),
            weather_last_city: String::new(),
            weather_fail_count: 0,
            weather_retry_at: None,
            currency: Arc::new(Mutex::new(telemetry::CurrencyCache::default())),
            currency_pairs: Arc::new(Mutex::new(telemetry::CurrencyPairCaches::default())),
            crypto: Arc::new(Mutex::new(telemetry::CryptoCache::default())),
            converter_amount: 100.0,
            converter_base: 0,
            stock_market: Arc::new(Mutex::new(telemetry::StockMarketCache::default())),
            stock_market_extra: Arc::new(Mutex::new(telemetry::StockMarketCaches::default())),
            git_status: Arc::new(Mutex::new(telemetry::GitStatusCache::default())),
            git_status_extra: Vec::new(),
            github_activity: Arc::new(Mutex::new(telemetry::GitHubActivityCache::default())),
            github_activity_extra: Vec::new(),
            github_activity_alert_repository: None,
            github_activity_alert_account: None,
            github_activity_alert_credential_revision: None,
            github_activity_alert_review_count: None,
            email_activity: Arc::new(Mutex::new(telemetry::EmailActivityCache::default())),
            prayer: std::sync::LazyLock::new(Default::default),
            prayer_extra: std::sync::LazyLock::new(Default::default),
            prayer_extra_retry: std::collections::HashMap::new(),
            prayer_live_update: std::sync::LazyLock::new(Default::default),
            prayer_last_key: None,
            pending_prayer_reminder: None,
            prayer_retry_at: None,
            markets: std::sync::LazyLock::new(Default::default),
            markets_live_update: std::sync::LazyLock::new(Default::default),
            bt_battery: Arc::new(Mutex::new(telemetry::BluetoothBatteryCache::default())),
            bt_summary_pairs: Mutex::new(None),
            wb_generation: Arc::new(AtomicU64::new(0)),
            wb_queue: Arc::new(Mutex::new(WirelessRefreshQueue::default())),
            wb_live_update: Arc::new(Mutex::new(None)),
            last_wb_poll: None,
            notified_low_bt: HashSet::new(),
            ai_usage: Arc::new(Mutex::new(telemetry::AiUsageCache::default())),
            social: Arc::new(Mutex::new(telemetry::SocialCache::default())),
            ai_full: Arc::new(Mutex::new(HashMap::new())),
            ai_full_in_flight: Arc::new(Mutex::new(AiFullFlightState::default())),
            ai_full_retry_at: Arc::new(Mutex::new(HashMap::new())),
            analytics: Arc::new(Mutex::new(telemetry::AnalyticsCache::default())),
            analytics_live_update: Arc::new(Mutex::new(None)),
            media_session: initial_media_session(),
            media_palette: Mutex::new(media_ambient::AmbientPaletteCache::default()),
            media_timeline: MediaTimeline::default(),
            media_drag: None,
            media_last_present: None,
            media_seek: telemetry::SeekCoalescer::default(),
            last_media_session_identity: String::new(),
            timeline_epoch: Instant::now(),
            poll_snapshot: WidgetPollSnapshot::default(),
            local_widget_store: Mutex::new(super::local_widgets::LocalWidgetStore::default()),
            speedtest: SpeedTestController::new(),
            speedtest_servers: speedtest::SpeedTestServerList::default(),
            reminders: super::reminders::ReminderService::default(),
            system_info: Arc::new(Mutex::new(None)),
            system_info_loading: Arc::new(AtomicBool::new(false)),
            shutdown_timer: super::shutdown_timer::ShutdownTimer::default(),
            sticky_notes: super::sticky_notes::NoteService::default(),
            net_monitor: NetMonitorClient::default(),
            hover: WidgetHoverCoordinator::new(),
            night_light_on: telemetry::read_night_light().unwrap_or(false),
            wifi_on: false,
            bluetooth_on: false,
            radio_loading: true,
            radio_unavailable: false,
            wifi_target: None,
            bluetooth_target: None,
            radio_denied: false,
            radio_failed: false,
            battery_anim_start: Instant::now(),
            battery_charging: false,
            keyboard_override: None,
            keyboard_target_hwnd: None,
            last_tick: Instant::now(),
            tick_debt_secs: 0.0,
            last_poll: None,
            last_night_light_check: None,
            tooltip_text: None,
            ai_detected_cache: HashMap::new(),
            audio_detail_cache: None,
            keyboard_layouts_cache: None,
            lyrics: None,
            worldclock_active_id: None,
            release_mask: None,
            release_fingerprint: None,
        }
    }

    pub(crate) fn sync_countdown_default(&mut self, settings: &DockSettings) {
        let default_secs = u64::from(settings.countdown_default_minutes()) * 60;
        if self.countdown_default_secs == default_secs {
            return;
        }
        self.countdown_default_secs = default_secs;
        if !self.countdown_running {
            self.countdown_total_secs = default_secs;
            self.countdown_remaining_secs = default_secs;
        }
    }
}

#[cfg(test)]
mod countdown_tests {
    use super::*;

    #[test]
    fn countdown_uses_saved_default_and_only_refreshes_idle_timer() {
        let mut settings = DockSettings::default();
        settings.set_countdown_default_minutes(25);
        let mut runtime = WidgetRuntime::with_settings(&settings);
        assert_eq!(runtime.countdown_total_secs, 25 * 60);
        assert_eq!(runtime.countdown_remaining_secs, 25 * 60);

        settings.set_countdown_default_minutes(40);
        runtime.sync_countdown_default(&settings);
        assert_eq!(runtime.countdown_total_secs, 40 * 60);
        assert_eq!(runtime.countdown_remaining_secs, 40 * 60);

        runtime.countdown_running = true;
        runtime.countdown_remaining_secs -= 1;
        settings.set_countdown_default_minutes(50);
        runtime.sync_countdown_default(&settings);
        assert!(runtime.countdown_running);
        assert_eq!(runtime.countdown_total_secs, 40 * 60);
        assert_eq!(runtime.countdown_remaining_secs, 40 * 60 - 1);

        runtime.countdown_running = false;
        runtime.sync_countdown_default(&settings);
        assert_eq!(runtime.countdown_remaining_secs, 40 * 60 - 1);

        settings
            .extra
            .insert("CountdownDefaultMinutes".to_owned(), serde_json::json!(999));
        runtime.sync_countdown_default(&settings);
        assert_eq!(runtime.countdown_total_secs, 180 * 60);
        settings.extra.insert(
            "CountdownDefaultMinutes".to_owned(),
            serde_json::json!("invalid"),
        );
        runtime.sync_countdown_default(&settings);
        assert_eq!(runtime.countdown_total_secs, 15 * 60);
        assert_eq!(runtime.countdown_remaining_secs, 15 * 60);
    }

    #[test]
    fn shared_media_session_reuses_one_arc_while_test_runtimes_stay_isolated() {
        let shared_a = shared_media_session();
        let shared_b = shared_media_session();
        assert!(Arc::ptr_eq(&shared_a, &shared_b));

        let rt_a = WidgetRuntime::default();
        let rt_b = WidgetRuntime::default();
        assert!(!Arc::ptr_eq(&rt_a.media_session, &rt_b.media_session));
        assert!(!Arc::ptr_eq(&rt_a.media_session, &shared_a));

        rt_a.media_session.lock().unwrap().title = "Isolated Track".to_owned();
        assert_eq!(rt_b.media_session.lock().unwrap().title, "");
    }
}
