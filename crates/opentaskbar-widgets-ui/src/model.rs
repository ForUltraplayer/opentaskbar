#![allow(clippy::struct_excessive_bools)]
use crate::*;

/// Per-extra-city weather caches, keyed by trimmed lower-cased city name.
pub type WeatherExtraCaches =
    std::collections::HashMap<String, Arc<Mutex<telemetry::WeatherCache>>>;

/// Per-extra-location prayer runtimes, keyed by selection fingerprint.
pub type PrayerExtraRuntimes =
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
    pub label: std::borrow::Cow<'static, str>,
    pub value: std::borrow::Cow<'static, str>,
    pub progress: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IslandDetailAction {
    pub id: String,
    pub label: std::borrow::Cow<'static, str>,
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

pub use opentaskbar_ui::chip_spec::{IslandDevIcon, IssueCount};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IslandDevBadgeTone {
    Open,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IslandDevListItem {
    pub url: Option<String>,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IslandGitHubColumn {
    pub label: String,
    pub count: u32,
    pub items: Vec<telemetry::GitHubItemSummary>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum IslandDevBody {
    /// GitHub PR & Issues list (`dev_github_notifications`).
    GitHubList {
        repo_url: Option<String>,
        items: Vec<IslandDevListItem>,
        empty_message: Option<String>,
    },
    /// GitHub Activity 3-column interactive list card (`githubactivity`): PR | Issue | Review.
    GitHubColumns { columns: Vec<IslandGitHubColumn> },
    /// GitHub Contributions heatmap (`dev_github_activity`): a full-width grid of 7 rows x N
    /// week columns with month labels.
    Heatmap {
        cells: Vec<u8>,
        /// Days since the Unix epoch of `cells[0]`.
        first_day: i64,
        /// Caption for the whole range, shown when every column fits.
        summary: String,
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

impl IslandDevBody {
    /// Visible links in keyboard order. Slot zero is the title, then one slot per row.
    pub fn github_links(&self) -> impl Iterator<Item = (usize, &str)> {
        let (repo, rows) = match self {
            Self::GitHubList {
                repo_url, items, ..
            } => (repo_url.as_deref(), items.as_slice()),
            _ => (None, &[][..]),
        };
        std::iter::once(repo)
            .chain(rows.iter().map(|item| item.url.as_deref()))
            .enumerate()
            .filter_map(|(slot, url)| url.map(|url| (slot, url)))
    }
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
    /// Setup, paused or unsupported state drawn instead of the card's own body.
    pub empty: Option<IslandEmptyState>,
}

/// The one message of a card with nothing to show; its buttons are the spec's `actions`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IslandEmptyState {
    pub glyph: &'static str,
    pub message: String,
    /// Secondary line, empty when there is nothing to add.
    pub caption: String,
    /// Right-aligned header detail, such as the period or the display name.
    pub meta: String,
}

pub struct AudioDetailCache {
    pub checked: Instant,
    pub out_name: Option<String>,
    pub mic: Option<(u32, bool)>,
}

pub struct KeyboardLayoutsCache {
    pub checked: Instant,
    pub layouts: Vec<(isize, String, String)>,
}

pub struct TooltipTextCache {
    pub id: String,
    pub sub: Option<u8>,
    /// The text also lists the details of a chip that cannot expand in place.
    pub details: bool,
    /// Settings that change tooltip text (city/unit/device names) must invalidate the cache
    /// immediately, not after the 500 ms TTL.
    pub settings_key: String,
    pub text: String,
    pub checked: Instant,
}

pub fn tooltip_settings_key(settings: &DockSettings) -> String {
    format!(
        "{}|{:?}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        settings.weather_city,
        weather_unit(settings),
        setting_str(settings, "WeatherUnit").unwrap_or_default(),
        setting_str(settings, "AudioOutputDevice").unwrap_or_default(),
        twitch_channels(settings).join(","),
        settings.brightness_unison(),
        settings.youtube_channel_id,
        settings.markets_symbols().join(","),
        settings.crypto_watchlist().join(","),
        settings.crypto_pinned_symbol,
        settings.stock_market_symbols().join(","),
    )
}

/// Cached top-process row for the System Indicators table.
#[derive(Clone, Debug, Default)]
pub struct TopProcessRow {
    pub name: String,
    pub icon: Option<opentaskbar_ui::flyout::FlyoutIcon>,
    pub bytes: u64,
    /// Share of total machine CPU (%) between the last two sweeps (`None` on
    /// the first sweep, for newly started processes, and near-zero shares).
    pub cpu_percent: Option<f32>,
    /// GPU utilization (%) from the last GPU sweep; `None` when the machine
    /// exposes no GPU Engine counter.
    pub gpu_percent: Option<f32>,
}

/// Cached busiest-process row: display name, real executable icon, share of total CPU (%).
pub type TopCpuRow = (String, Option<opentaskbar_ui::flyout::FlyoutIcon>, f32);

/// Cumulative per-name CPU times of the previous process sweep and when it ran.
pub type CpuTimeBaseline = (Instant, HashMap<String, u64>);

/// Active sort column of the Stats flyout process table (Task Manager style).
/// Memory descending is the historical default; clicking a column header in
/// the live flyout switches the column (always descending, Name ascending).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StatsProcessSort {
    Name,
    Cpu,
    Gpu,
    #[default]
    Memory,
}

/// Cached `(telemetry_revision, rendered_rows)` snapshot for Dynamic Island Bluetooth HUDs.
pub type BtSummaryPairsCache = (u64, Vec<(String, u8)>);

/// Revision-gated cache of the grouped Bluetooth chip rows, keyed by the
/// source cache revision and the settings that shape the rows.
pub struct BluetoothChipDevicesCache {
    pub(crate) revision: u64,
    pub(crate) low_threshold: u32,
    pub(crate) ignored: Vec<String>,
    pub(crate) kind_overrides: std::collections::HashMap<String, telemetry::BluetoothDeviceKind>,
    pub(crate) devices: Vec<opentaskbar_ui::chip_spec::BluetoothChipDevice>,
}

/// Host callback: open the settings window focused on a widget's card.
pub type OpenSettingsCallback = Arc<dyn Fn(&str) + Send + Sync>;
/// Host callback: route a Genie window action to the dock UI thread.
pub type PostGenieCallback = Arc<dyn Fn(Option<usize>, GenieWindowAction) -> bool + Send + Sync>;
/// Host callback: wake dock windows after fresh telemetry lands.
pub type NotifyDataReadyCallback = Arc<dyn Fn() + Send + Sync>;

/// Clock chips render `HH:MM`, and the dock already polls telemetry at 1 Hz, so a
/// one-second memo can never serve a visibly stale wall clock.
const CLOCK_SAMPLE_TTL: Duration = Duration::from_secs(1);
/// Battery percent / charging change slowly; the wave animation keeps its own clock.
const BATTERY_SAMPLE_TTL: Duration = Duration::from_secs(1);

/// Capability boundary controlling whether a [`WidgetRuntime`] may access
/// real OS services, hardware probes, credentials, worker pools, or disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeMode {
    Production,
    /// Fail-closed isolated preview mode: no disk I/O, no hardware/COM probes,
    /// no credential/env discovery, no background worker submits.
    Preview,
}

/// Deterministic wall-clock and monotonic time anchor for isolated preview and
/// visual regression runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewClock {
    /// Unix UTC timestamp in seconds.
    pub utc_unix_secs: i64,
    /// Local offset east of UTC in minutes (e.g. `180` for UTC+3).
    pub local_offset_mins: i32,
    /// Culture first day of week (`0 = Sunday`, `1 = Monday`).
    pub first_day_of_week: u32,
    /// Fixed monotonic instant used for relative timers (`Awake`, TTL checks).
    pub instant: Instant,
}

impl PreviewClock {
    /// Default fixed clock anchored to `2026-12-26T14:35:00+03:00` (Monday week start).
    #[must_use]
    pub fn default_fixed() -> Self {
        static FIXED_INSTANT: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        let days = opentaskbar_core::days_from_civil(2026, 12, 26);
        let local_secs = days * 86_400 + 14 * 3_600 + 35 * 60;
        let utc_unix_secs = local_secs - 180 * 60;
        Self {
            utc_unix_secs,
            local_offset_mins: 180,
            first_day_of_week: 1,
            instant: *FIXED_INSTANT.get_or_init(Instant::now),
        }
    }

    #[must_use]
    pub const fn utc_unix_secs_u64(self) -> u64 {
        if self.utc_unix_secs <= 0 {
            0
        } else {
            self.utc_unix_secs as u64
        }
    }

    #[must_use]
    pub const fn clock_sample(self) -> telemetry::ClockSample {
        telemetry::ClockSample {
            utc_unix_secs: self.utc_unix_secs,
            local_offset_minutes: self.local_offset_mins,
        }
    }

    #[must_use]
    pub fn local_clock_info(self) -> telemetry::LocalClockInfo {
        telemetry::local_clock_info_at(
            self.utc_unix_secs,
            self.local_offset_mins,
            self.first_day_of_week,
        )
    }

    #[must_use]
    pub fn day_progress_detail(self) -> telemetry::DayProgressDetail {
        telemetry::day_progress_detail_at(
            self.utc_unix_secs,
            self.local_offset_mins,
            self.first_day_of_week,
        )
    }

    #[must_use]
    pub fn civil_date(self) -> opentaskbar_widgets::screen_time::CivilDate {
        let local_secs = self
            .utc_unix_secs
            .saturating_add(i64::from(self.local_offset_mins) * 60);
        let local_days = local_secs.div_euclid(86_400);
        opentaskbar_widgets::screen_time::CivilDate::from_days(local_days)
    }
}

/// Deterministic synthetic battery states available in isolated previews.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BatteryPreviewState {
    Ac,
    Full100,
    #[default]
    Normal75,
    Normal50,
    Low20,
    Critical5,
    Charging,
    Saver,
}

impl BatteryPreviewState {
    pub const ALL: [Self; 8] = [
        Self::Normal75,
        Self::Full100,
        Self::Normal50,
        Self::Low20,
        Self::Critical5,
        Self::Charging,
        Self::Saver,
        Self::Ac,
    ];

    #[must_use]
    pub const fn to_battery_info(self) -> telemetry::BatteryInfo {
        match self {
            Self::Ac => telemetry::BatteryInfo {
                has_battery: false,
                percent: 100,
                on_ac: true,
                charging: false,
                saver_enabled: None,
                life_secs: None,
            },
            Self::Full100 => telemetry::BatteryInfo {
                has_battery: true,
                percent: 100,
                on_ac: true,
                charging: false,
                saver_enabled: Some(false),
                life_secs: None,
            },
            Self::Normal75 => telemetry::BatteryInfo {
                has_battery: true,
                percent: 75,
                on_ac: false,
                charging: false,
                saver_enabled: Some(false),
                life_secs: Some(4 * 3600 + 20 * 60),
            },
            Self::Normal50 => telemetry::BatteryInfo {
                has_battery: true,
                percent: 50,
                on_ac: false,
                charging: false,
                saver_enabled: Some(false),
                life_secs: Some(2 * 3600 + 45 * 60),
            },
            Self::Low20 => telemetry::BatteryInfo {
                has_battery: true,
                percent: 20,
                on_ac: false,
                charging: false,
                saver_enabled: Some(false),
                life_secs: Some(58 * 60),
            },
            Self::Critical5 => telemetry::BatteryInfo {
                has_battery: true,
                percent: 5,
                on_ac: false,
                charging: false,
                saver_enabled: Some(true),
                life_secs: Some(14 * 60),
            },
            Self::Charging => telemetry::BatteryInfo {
                has_battery: true,
                percent: 64,
                on_ac: true,
                charging: true,
                saver_enabled: Some(false),
                life_secs: None,
            },
            Self::Saver => telemetry::BatteryInfo {
                has_battery: true,
                percent: 45,
                on_ac: false,
                charging: false,
                saver_enabled: Some(true),
                life_secs: Some(3 * 3600 + 10 * 60),
            },
        }
    }

    #[must_use]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Ac => "AC",
            Self::Full100 => "100%",
            Self::Normal75 => "75%",
            Self::Normal50 => "50%",
            Self::Low20 => "20%",
            Self::Critical5 => "5%",
            Self::Charging => "Charging",
            Self::Saver => "Saver",
        }
    }
}

pub struct WidgetRuntime {
    /// Capability mode (`Production` vs fail-closed `Preview`).
    pub mode: RuntimeMode,
    /// Fixed deterministic clock when constructed via [`Self::for_preview`].
    pub preview_clock: Option<PreviewClock>,
    /// CPU/RAM sampler; clones of a shared runtime share one process-wide sampler.
    pub stats: telemetry::SystemStatsSampler,
    pub net: telemetry::NetSpeedSampler,
    pub cpu_pct: u32,
    pub ram_pct: u32,
    pub stats_uptime: String,
    pub stats_top: Arc<Mutex<Vec<TopProcessRow>>>,
    /// Last top-process sweep request, shared by every dock runtime so two docks
    /// never run the same `EnumProcesses` sweep one after the other.
    pub last_stats_top: Arc<Mutex<Option<Instant>>>,
    /// Live-update handle of the open Stats flyout (`is_closed()` once dismissed). The
    /// background top-process sweep runs at 5 s while it is open and backs off to 60 s
    /// otherwise, so the idle dock stops scanning ~1,024 processes every 5 seconds.
    pub stats_live_update: Arc<Mutex<Option<flyout::LiveUpdateHandle>>>,
    /// Coalesces background top-process sampling: the live flyout may not spawn a new thread
    /// on every 1 Hz refresh tick.
    pub stats_top_in_flight: Arc<AtomicBool>,
    /// Busiest processes by CPU share between the last two sweeps (island Stats card).
    pub stats_top_cpu: Arc<Mutex<Vec<TopCpuRow>>>,
    /// Sort column chosen in the Stats flyout process table header.
    pub stats_process_sort: StatsProcessSort,
    pub stats_cpu_baseline: Arc<Mutex<Option<CpuTimeBaseline>>>,
    /// Last time the expanded island Stats card was built; keeps the sweep at 5 s while shown.
    pub stats_island_seen: Option<Instant>,
    /// Last time the expanded island AI detail card was built, keyed by provider id. The
    /// full-detail payload is fetched only while one is shown (like `stats_island_seen`),
    /// so nine enabled providers no longer fetch in the background with no card open.
    pub ai_detail_seen: Option<(String, Instant)>,
    /// GPU utilization percent (`SystemStatsWidget` GPU meter).
    pub gpu_pct: u32,
    /// GPU die temperature in °C (reference GPU temperature meter).
    pub gpu_temp_c: Option<u32>,
    /// Engine name from the 1 Hz GPU probe, cached so flyouts never sample GPU counters.
    pub gpu_engine_name: String,
    /// Consecutive failed GPU probes; reference hides the GPU meters after 5 misses.
    pub gpu_misses: u32,
    /// Consecutive successful GPU probes; reference requires 2 samples before showing meters.
    pub gpu_samples: u32,
    /// Thermal state 0 = normal, 1 = warning (>=70 °C), 2 = critical (>=85 °C).
    pub gpu_thermal_state: u8,
    /// `SystemStatsWidget`: 5 samples to enter a hotter band, 2 to leave it.
    pub gpu_thermal_enter: u8,
    pub gpu_thermal_exit: u8,
    /// Number of active stat columns on the Dock chip (1..=4), synced on `tick` for dynamic width.
    pub stats_col_count: u8,
    /// Cached dynamic widths updated on `tick` so `widget_width_dips(id)` reflects live settings.
    pub clock_width: f32,
    pub weather_width: f32,
    pub netspeed_width: f32,
    pub storage_width: f32,
    pub bt_width: f32,
    pub prayer_width: f32,
    pub brightness_width: f32,
    /// Lazy async multi-monitor brightness controller (zero background threads until used).
    pub brightness: Arc<brightness::BrightnessController>,
    /// Active wakeup handle while the `brightness` flyout is open.
    pub brightness_live_update: Arc<Mutex<Option<flyout::LiveUpdateHandle>>>,
    /// Local Screen Time tracker (lazily loaded only when the widget is enabled).
    pub screen_time: Arc<Mutex<Option<opentaskbar_widgets::screen_time::ScreenTimeTracker>>>,
    /// Active wakeup handle while the `screentime` flyout is open.
    pub screen_time_live_update: Arc<Mutex<Option<flyout::LiveUpdateHandle>>>,
    /// Coalesces background app-icon extraction for Screen Time.
    pub(crate) screen_time_icons: Arc<crate::screen_time::IconQueue>,
    /// Incremented whenever background icon extraction populates a newly cached app icon.
    pub screen_time_icon_rev: Arc<AtomicU64>,
    /// Last periodic idle/rollover/flush check timestamp for Screen Time.
    pub screen_time_last_check: Option<Instant>,
    /// Deterministic developer widget snapshots strictly for Preview Studio (never set in production).
    pub(crate) preview_dev_data:
        Option<HashMap<telemetry::DeveloperWidget, telemetry::DeveloperData>>,
    pub(crate) screen_time_chip: Mutex<crate::screen_time::ChipCache>,
    /// Notification-driven Power Mode overlay & power plan controller.
    pub power_mode: Arc<Mutex<power_mode::PowerModeController>>,
    /// Active wakeup handle while the `powermode` flyout is open.
    pub power_mode_live_update: Arc<Mutex<Option<flyout::LiveUpdateHandle>>>,
    /// Accumulated mouse-wheel delta for brightness stepping (`120` = one configured step).
    pub brightness_wheel_remainder: i32,
    /// Last background brightness scan; shared by every dock runtime.
    pub last_brightness_poll: Arc<Mutex<Option<Instant>>>,
    /// Rolling 10-sample throughput history (bytes/sec) for the NetSpeed sparkline chip.
    pub net_down_history: VecDeque<u64>,
    pub net_up_history: VecDeque<u64>,
    /// Sampler generation last recorded into the history, so throttled ticks that
    /// reuse a cached reading do not append duplicate points.
    pub net_history_generation: u64,
    /// While a widget flyout runs, the widget whose flyout samples its own
    /// readings on each live tick; the background tick leaves that sampling out.
    pub flyout_samples_widget: Option<&'static str>,
    /// Finance widget whose Dock card is open; see [`WidgetRuntime::set_dock_card`].
    pub dock_card_widget: Option<&'static str>,
    pub dock_card_day_change_pending: bool,
    /// Host callbacks installed by the app shell (settings spawn, Genie
    /// window actions, data-ready wakeups); `None` in previews/tests.
    pub open_settings_for_widget_cb: Option<OpenSettingsCallback>,
    pub post_genie_action_cb: Option<PostGenieCallback>,
    pub notify_data_ready_cb: Option<NotifyDataReadyCallback>,
    /// Local minute of day when the current Received / Sent totals started.
    pub net_session_since: Option<u32>,
    pub audio_vol: u32,
    pub audio_muted: bool,
    /// Accumulated wheel delta for 120-delta = 5% volume steps.
    pub volume_wheel_remainder: i32,
    pub stopwatch_running: bool,
    pub stopwatch_secs: u64,
    /// Dedicated fractional accumulator for the stopwatch so centiseconds freeze while paused.
    pub stopwatch_debt_secs: f64,
    pub stopwatch_laps: Vec<(u64, u32)>,
    /// Centiseconds elapsed within the current second (mm:ss.cc display).
    pub stopwatch_cs: u32,
    pub countdown_running: bool,
    pub(super) countdown_default_secs: u64,
    pub countdown_total_secs: u64,
    pub countdown_remaining_secs: u64,
    pub countdown_duration_draft: Option<String>,
    pub countdown_duration_invalid: bool,
    /// Shared focus/break session (chip, flyout and island see the same state).
    pub focus: SharedFocusSession,
    /// Keep Awake session (process-wide) and its thread-affine OS power request
    /// (held and released only on this dock's UI thread).
    pub awake: awake::AwakeController,
    /// Legacy mirror kept in sync for callers that read these directly.
    pub focus_running: bool,
    pub focus_preset_mins: u64,
    pub focus_remaining_secs: u64,
    pub focus_completed: u32,
    /// Tokenless Twitch live state. Empty until the widget is enabled and configured.
    pub twitch: Arc<Mutex<telemetry::TwitchCache>>,
    /// Zero-login Kick live & follower state. Empty until enabled and configured.
    pub kick: Arc<Mutex<telemetry::KickCache>>,
    /// Live-update handle of the open Kick flyout (`None` once dismissed).
    pub kick_live_update: Arc<Mutex<Option<flyout::LiveUpdateHandle>>>,
    pub weather: Arc<Mutex<telemetry::WeatherCache>>,
    /// Per-extra-city weather caches keyed by trimmed lower-cased city name.
    /// The primary city keeps using `weather` above (byte-identical legacy path).
    pub weather_extra: Arc<Mutex<WeatherExtraCaches>>,
    pub weather_extra_retry: std::collections::HashMap<String, Instant>,
    pub weather_last_city: String,
    /// Consecutive attempts for the primary city that started without a usable reading.
    pub weather_fail_count: u32,
    /// The same counter per extra city.
    pub(crate) weather_extra_fails: std::collections::HashMap<String, u32>,
    /// Last connectivity observed while a weather retry was backing off.
    pub(crate) weather_reachability: Option<u8>,
    /// Route interface seen by the same samples, once `weather_route_sampled` is set.
    pub(crate) weather_route: Option<u32>,
    pub(crate) weather_route_sampled: bool,
    pub weather_retry_at: Option<Instant>,
    pub currency: Arc<Mutex<telemetry::CurrencyCache>>,
    /// Caches of the additional currency pairs (`currency:<BASE>-<QUOTE>` dock chips).
    pub currency_pairs: Arc<Mutex<telemetry::CurrencyPairCaches>>,
    pub crypto: Arc<Mutex<telemetry::CryptoCache>>,
    pub converter_amount: f64,
    pub converter_base: usize,
    pub stock_market: Arc<Mutex<telemetry::StockMarketCache>>,
    /// Caches of additional Stock Market symbols (`stockmarket:<SYMBOL>` dock chips).
    pub stock_market_extra: Arc<Mutex<telemetry::StockMarketCaches>>,
    pub git_status: Arc<Mutex<telemetry::GitStatusCache>>,
    /// Caches of the additional Git Status repositories (`gitstatus:<n>` chips).
    pub git_status_extra: Vec<Arc<Mutex<telemetry::GitStatusCache>>>,
    pub github_activity: Arc<Mutex<telemetry::GitHubActivityCache>>,
    /// Caches of the additional GitHub usernames (`githubactivity:<n>` chips).
    pub github_activity_extra: Vec<Arc<Mutex<telemetry::GitHubActivityCache>>>,
    pub github_activity_alert_repository: Option<String>,
    pub github_activity_alert_account: Option<String>,
    pub github_activity_alert_credential_revision: Option<u32>,
    pub github_activity_alert_review_count: Option<u32>,
    pub email_activity: Arc<Mutex<telemetry::EmailActivityCache>>,
    /// Enabled Prayer widget state. The struct itself is tiny; its contents stay
    /// `None`/default until the widget is enabled and configured, so no thread,
    /// timer, cache read or allocation happens before that.
    pub prayer: std::sync::LazyLock<Arc<Mutex<telemetry::PrayerRuntime>>>,
    /// Per-extra-location prayer runtimes keyed by selection fingerprint.
    pub prayer_extra: std::sync::LazyLock<Arc<Mutex<PrayerExtraRuntimes>>>,
    pub prayer_extra_retry: std::collections::HashMap<String, Instant>,
    /// Live-update handle of the open Prayer flyout (`is_closed()` once dismissed).
    pub prayer_live_update: std::sync::LazyLock<Arc<Mutex<Option<flyout::LiveUpdateHandle>>>>,
    /// Last normalized prayer selection; a change reloads the cache and re-arms reminders.
    pub prayer_last_key: Option<String>,
    /// Reminder the tick coordinator accepted and the dock has not delivered yet.
    pub pending_prayer_reminder: Option<telemetry::PendingPrayerReminder>,
    /// Earliest automatic prayer transaction retry (back-off while offline); manual
    /// refreshes ignore it.
    pub prayer_retry_at: Option<Instant>,
    /// Lazy Markets cache (zero allocation and zero network requests until enabled).
    pub markets: std::sync::LazyLock<Arc<Mutex<telemetry::MarketsCache>>>,
    /// Live-update handle of the open Markets flyout (`is_closed()` once dismissed).
    pub markets_live_update: std::sync::LazyLock<Arc<Mutex<Option<flyout::LiveUpdateHandle>>>>,
    pub bt_battery: Arc<Mutex<telemetry::BluetoothBatteryCache>>,
    /// Revision-gated cache of the rendered `(name, percent)` Bluetooth HUD rows, so the
    /// 400 ms visibility tick clones the existing Vec instead of re-locking, re-labelling
    /// and re-allocating every row on every tick while readings are unchanged.
    pub bt_summary_pairs: Mutex<Option<BtSummaryPairsCache>>,
    pub(crate) bt_chip_devices: Mutex<Option<BluetoothChipDevicesCache>>,
    /// Monotonic refresh generation; every worker result is tagged with the generation it
    /// started with so a late result never replaces a newer snapshot.
    pub wb_generation: Arc<AtomicU64>,
    /// Single atomic refresh queue holding in-flight state plus any pending `(settings, force)`
    /// follow-up request so mid-poll setting changes never run against a stale clone.
    pub(crate) wb_queue: Arc<Mutex<WirelessRefreshQueue>>,
    /// Live-update handle of the open Wireless Battery flyout (`None` once dismissed).
    pub wb_live_update: Arc<Mutex<Option<flyout::LiveUpdateHandle>>>,
    pub(crate) last_wb_poll: Arc<Mutex<Option<Instant>>>,
    pub(crate) notified_low_bt: HashMap<String, Instant>,
    /// The process-wide NetSpeed sampler when this runtime shares telemetry with
    /// another dock; `None` in previews and tests, which sample privately.
    pub(crate) net_shared: Option<Arc<Mutex<telemetry::NetSpeedSampler>>>,
    pub(crate) ai_usage: Arc<Mutex<telemetry::AiUsageCache>>,
    /// State of the opt-in widget extras.
    pub(crate) insights: Arc<crate::insights::InsightState>,
    pub(crate) social: Arc<Mutex<telemetry::SocialCache>>,
    /// Full `ai_fetch_full` payloads keyed by provider id. Never rendered as `default()`: the
    /// flyout reads the last successfully fetched spend / breakdown / reset / plan / limit data.
    pub ai_full: Arc<Mutex<HashMap<String, (Instant, telemetry::AiFullDetail)>>>,
    pub ai_full_in_flight: Arc<Mutex<AiFullFlightState>>,
    /// Earliest automatic retry after a failed full-detail fetch, keyed by provider id.
    pub ai_full_retry_at: Arc<Mutex<HashMap<String, Instant>>>,
    /// Shared cache for opt-in Developer analytics widgets (Plausible, DataFast, Dub).
    pub analytics: Arc<Mutex<telemetry::AnalyticsCache>>,
    /// Live-update handle of an open analytics flyout so background refreshes repaint immediately.
    pub analytics_live_update: Arc<Mutex<Option<flyout::LiveUpdateHandle>>>,
    pub media_session: Arc<Mutex<telemetry::MediaSessionSnapshot>>,
    /// Revision-gated ambient color palette extracted from `media_session.cover_pixels`.
    pub media_palette: Mutex<media_ambient::AmbientPaletteCache>,
    /// Seek-anchored media clock; rejects stale SMTC echoes after a confirmed seek.
    pub media_timeline: MediaTimeline,
    /// Pointer-owned seek position while the user drags the timeline; provider samples cannot
    /// overwrite it. Cleared on release, capture loss, track/session change and media close.
    pub media_drag: Option<MediaDrag>,
    /// Last tick at which a playing or paused media item was present (drives the opt-in
    /// "hide Media when idle" setting).
    pub media_last_present: Option<Instant>,
    /// Coalesced media seek queue: at most one WinRT seek in flight, latest target wins.
    pub media_seek: telemetry::SeekCoalescer,
    /// Last non-empty media session identity observed in `sync_media_timeline`; used to detect
    /// real track/session transitions without clearing pending seeks on transient empty samples.
    pub last_media_session_identity: String,
    /// Monotonic epoch backing every `MediaTimeline` timestamp.
    pub timeline_epoch: Instant,
    /// 1 s TTL cache for disk / keyboard reads made by chip renderers on every VSync.
    pub poll_snapshot: Arc<Mutex<WidgetPollSnapshot>>,
    /// True when `poll_snapshot` is the process-wide hub: this dock must not
    /// release samples that another dock still reads.
    pub(crate) poll_snapshot_shared: bool,
    /// True when the top-process slots are the process-wide hub: disabling Stats
    /// then clears them in place instead of detaching this dock from the sweep.
    pub(crate) stats_shared: bool,
    /// One wall-clock reading per refresh shared by every world-clock chip and tooltip.
    pub clock_sample: telemetry::TtlMemo<telemetry::ClockSample>,
    /// One battery reading per refresh shared by the battery chip, its tooltip and `tick`.
    pub battery_sample: telemetry::TtlMemo<telemetry::BatteryInfo>,
    /// Optional synthetic battery override used strictly when `self.is_preview()` is true.
    pub preview_battery: Mutex<Option<telemetry::BatteryInfo>>,
    /// User-owned note and task records. Loading and writes happen outside render callbacks.
    pub local_widget_store: Mutex<super::local_widgets::LocalWidgetStore>,
    /// Calendar day reminders and the next one due.
    pub reminders: super::reminders::ReminderService,
    /// Hardware summary loaded once in the background when the System Stats
    /// flyout opens (CPU and primary GPU model names for the 2x2 cards).
    pub system_info: Arc<Mutex<Option<super::system_info::SystemInfo>>>,
    pub system_info_loading: Arc<AtomicBool>,
    pub shutdown_timer: super::shutdown_timer::ShutdownTimer,
    /// Sticky Notes, read once the widget is enabled.
    pub sticky_notes: super::sticky_notes::NoteService,
    /// Per-application traffic from the optional elevated network monitor.
    pub net_monitor: NetMonitorClient,
    /// Shared hover intent coordinator (calls the pub API from its mouse handlers).
    pub hover: WidgetHoverCoordinator,
    pub night_light_on: bool,
    /// Real Wi-Fi / Bluetooth radio states (C4 `platform::radio`).
    pub wifi_on: bool,
    pub bluetooth_on: bool,
    pub radio_loading: bool,
    pub radio_unavailable: bool,
    /// Pending target of a radio toggle, reconciled against the real state on the next poll.
    pub wifi_target: Option<bool>,
    pub bluetooth_target: Option<bool>,
    pub radio_denied: bool,
    pub radio_failed: bool,
    pub battery_anim_start: Instant,
    pub battery_charging: bool,
    pub keyboard_override: Option<(String, Instant)>,
    /// Sticky external foreground target: our own dock/flyout can take focus between scroll
    /// events, but the layout change must still go to the app the user was typing in.
    pub keyboard_target_hwnd: Option<usize>,
    pub last_tick: Instant,
    /// Fixed instant of runtime construction: spreads the first automatic poll of each
    /// network source over a few seconds instead of firing all of them at once.
    pub(crate) startup_at: Instant,
    /// Fractional seconds carried between ticks: a 16 ms animation tick must not consume
    /// the 1 s delta that the 2 s widget timer is about to deliver.
    pub tick_debt_secs: f64,
    /// Set for the hidden dock's refresh: provider schedules still advance, but no
    /// remote fetch is started until the dock is visible again.
    pub defer_remote_fetch: bool,
    /// Per-source telemetry deadlines: which poll groups are due in a tick and when
    /// the dock's widget timer should wake next.
    pub(crate) poll_deadlines: crate::poll_deadlines::PollDeadlines,
    /// One-shot: the next tick runs every poll group regardless of deadlines.
    pub(crate) force_poll: bool,
    /// Set while the dock is completely hidden: decorative remote sources pause, the
    /// reveal path polls immediately.
    pub(crate) remote_fetch_paused: bool,
    pub last_night_light_check: Option<Instant>,
    pub tooltip_text: Option<TooltipTextCache>,
    /// 5 s TTL cache for `ai_provider_detected` so Dynamic Island detail frames never
    /// repeat PATH scans or DPAPI/filesystem credential probes at VSync frequency.
    /// Interior-mutable so `&self` consumers (hover tooltips) share the same memo.
    pub ai_detected_cache: std::cell::RefCell<HashMap<&'static str, (Instant, bool)>>,
    /// 1 s TTL cache for `(default_output_device_name, mic_state)` so `island_detail_spec("audio")`
    /// never initializes COM + `MMDeviceEnumerator` on every frame.
    pub audio_detail_cache: Option<AudioDetailCache>,
    /// 2 s TTL cache for `installed_keyboard_layouts` so `island_detail_spec("keyboard")`
    /// never repeats `GetLocaleInfoW` queries at VSync frequency.
    pub keyboard_layouts_cache: Option<KeyboardLayoutsCache>,
    /// Lazy N6 Synced Lyrics cache (`None` unless `media_lyrics_enabled` is true).
    pub lyrics: Option<Arc<Mutex<lyrics::LyricsCache>>>,
    /// Process-wide lyrics cache when this runtime belongs to a dock; private previews
    /// and tests keep their own.
    pub(crate) shared_lyrics: Option<Arc<Mutex<lyrics::LyricsCache>>>,
    /// Active pinned city ID for the offline World Clock chip/flyout.
    pub worldclock_active_id: Option<String>,
    /// Enable-bitmask of the release-managed widgets seen by the last release pass (`None`
    /// before the first pass). A settings reload that turns a widget off changes this mask and
    /// releases that widget's retained buffers.
    pub release_mask: Option<u64>,
    /// Fingerprint of the raw widget toggles checked by the last release pass. Hashing is
    /// allocation-free, so `tick` re-checks it every frame and only rescans the enabled set when
    /// a settings reload actually changed something.
    pub release_fingerprint: Option<u64>,
    /// Cross-dock stopwatch/countdown clock; the fields above stay the local mirrors.
    pub(crate) timer_sync: TimerSync,
    /// Chip ID the dock currently shows expanded.
    pub expanded_chip: Option<String>,
}

/// Stopwatch / countdown fields mirrored on every dock runtime.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TimersSnapshot {
    pub(crate) stopwatch_running: bool,
    pub(crate) stopwatch_secs: u64,
    pub(crate) stopwatch_debt_secs: f64,
    pub(crate) stopwatch_cs: u32,
    pub(crate) stopwatch_laps: Vec<(u64, u32)>,
    pub(crate) countdown_running: bool,
    pub(crate) countdown_total_secs: u64,
    pub(crate) countdown_remaining_secs: u64,
    pub(crate) countdown_duration_draft: Option<String>,
    pub(crate) countdown_duration_invalid: bool,
    pub(crate) tick_debt_secs: f64,
}

/// Oldest-first cap for recorded stopwatch laps. The lap list is cloned into
/// the shared timer snapshot on every advance/merge, so it must stay bounded
/// on a long-running stopwatch with repeated lap taps.
pub(crate) const MAX_STOPWATCH_LAPS: usize = 100;

/// Records a stopwatch lap, dropping the oldest once the cap is reached.
pub(crate) fn push_stopwatch_lap(laps: &mut Vec<(u64, u32)>, secs: u64, cs: u32) {
    if laps.len() >= MAX_STOPWATCH_LAPS {
        laps.remove(0);
    }
    laps.push((secs, cs));
}

impl TimersSnapshot {
    /// Advances by `elapsed_secs` with the historical fractional accumulation.
    /// Returns `(whole_secs, countdown_finished)`.
    fn advance(&mut self, elapsed_secs: f64) -> (u64, bool) {
        if !elapsed_secs.is_finite() || elapsed_secs <= 0.0 {
            return (0, false);
        }
        let elapsed = elapsed_secs.floor() as u64;
        let fractional = elapsed_secs.fract();
        if self.stopwatch_running {
            self.stopwatch_debt_secs += fractional;
            let sw_whole = self.stopwatch_debt_secs.trunc() as u64;
            self.stopwatch_debt_secs -= sw_whole as f64;
            self.stopwatch_secs = self
                .stopwatch_secs
                .saturating_add(elapsed)
                .saturating_add(sw_whole);
            self.stopwatch_cs = ((self.stopwatch_debt_secs * 100.0).floor() as u32).min(99);
        }
        self.tick_debt_secs += fractional;
        let carried = self.tick_debt_secs.trunc() as u64;
        self.tick_debt_secs -= carried as f64;
        let whole_secs = elapsed.saturating_add(carried);
        if whole_secs == 0 {
            return (0, false);
        }
        let mut countdown_finished = false;
        if self.countdown_running {
            let was_positive = self.countdown_remaining_secs > 0;
            self.countdown_remaining_secs =
                self.countdown_remaining_secs.saturating_sub(whole_secs);
            if self.countdown_remaining_secs == 0 {
                self.countdown_running = false;
                countdown_finished = was_positive;
            }
        }
        (whole_secs, countdown_finished)
    }
}

/// The process-wide stopwatch/countdown clock and the slice it last consumed.
#[derive(Default)]
pub(crate) struct SharedTimers {
    state: TimersSnapshot,
    last_advance: Option<Instant>,
}

/// Keeps this runtime's stopwatch/countdown mirrors merged with the process-wide
/// clock. Direct field writes (chips, flyouts, island, tests) are detected against
/// the last agreed [`TimersSnapshot`] and merged three-way, so two docks never
/// clobber each other, and a shared clock advances once per wall-clock slice
/// instead of once per dock tick.
#[derive(Default)]
pub(crate) struct TimerSync {
    shared: Arc<Mutex<SharedTimers>>,
    base: TimersSnapshot,
    process_shared: bool,
}

impl TimerSync {
    /// Attaches to the process-wide clock shared by every dock. Once the clock
    /// has been advanced by a dock (`last_advance` is set) the current snapshot
    /// is returned so the caller can seed its mirror fields from it: the first
    /// advance then sees `local == base` and never merges defaults over a
    /// running stopwatch/countdown. Before that first advance the shared state
    /// is still empty and seeding would overwrite the settings-derived
    /// countdown default, so `None` is returned.
    fn with_shared(shared: Arc<Mutex<SharedTimers>>) -> (Self, Option<TimersSnapshot>) {
        let state = shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let base = state.state.clone();
        let snapshot = state.last_advance.map(|_| state.state.clone());
        drop(state);
        (
            Self {
                shared,
                base,
                process_shared: true,
            },
            snapshot,
        )
    }

    /// Merges local edits, advances the clock and returns the agreed snapshot,
    /// the whole seconds consumed and whether the countdown just finished.
    pub(crate) fn advance(
        &mut self,
        local: TimersSnapshot,
        elapsed_secs: f64,
        now: Instant,
    ) -> (TimersSnapshot, u64, bool) {
        let mut shared = self
            .shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        shared.state = merge_timers(&self.base, &local, &shared.state);
        let advance = if self.process_shared {
            // Wall time, not the caller's elapsed: every dock consumes the slice once.
            let at = shared.last_advance.unwrap_or_else(|| {
                now.checked_sub(Duration::from_secs_f64(elapsed_secs.max(0.0)))
                    .unwrap_or(now)
            });
            let wall = now.saturating_duration_since(at);
            if wall > Duration::ZERO {
                shared.last_advance = Some(at + wall);
            }
            wall.as_secs_f64()
        } else {
            elapsed_secs
        };
        let (whole_secs, countdown_finished) = shared.state.advance(advance);
        self.base = shared.state.clone();
        (shared.state.clone(), whole_secs, countdown_finished)
    }
}

/// Three-way merge: a field this runtime changed since the last sync wins,
/// otherwise the value advanced by another dock is kept.
fn merge_timers(
    base: &TimersSnapshot,
    ours: &TimersSnapshot,
    theirs: &TimersSnapshot,
) -> TimersSnapshot {
    fn pick<T: Clone + PartialEq>(base: &T, ours: &T, theirs: &T) -> T {
        if ours != base {
            ours.clone()
        } else {
            theirs.clone()
        }
    }
    TimersSnapshot {
        stopwatch_running: pick(
            &base.stopwatch_running,
            &ours.stopwatch_running,
            &theirs.stopwatch_running,
        ),
        stopwatch_secs: pick(
            &base.stopwatch_secs,
            &ours.stopwatch_secs,
            &theirs.stopwatch_secs,
        ),
        stopwatch_debt_secs: pick(
            &base.stopwatch_debt_secs,
            &ours.stopwatch_debt_secs,
            &theirs.stopwatch_debt_secs,
        ),
        stopwatch_cs: pick(&base.stopwatch_cs, &ours.stopwatch_cs, &theirs.stopwatch_cs),
        stopwatch_laps: pick(
            &base.stopwatch_laps,
            &ours.stopwatch_laps,
            &theirs.stopwatch_laps,
        ),
        countdown_running: pick(
            &base.countdown_running,
            &ours.countdown_running,
            &theirs.countdown_running,
        ),
        countdown_total_secs: pick(
            &base.countdown_total_secs,
            &ours.countdown_total_secs,
            &theirs.countdown_total_secs,
        ),
        countdown_remaining_secs: pick(
            &base.countdown_remaining_secs,
            &ours.countdown_remaining_secs,
            &theirs.countdown_remaining_secs,
        ),
        countdown_duration_draft: pick(
            &base.countdown_duration_draft,
            &ours.countdown_duration_draft,
            &theirs.countdown_duration_draft,
        ),
        countdown_duration_invalid: pick(
            &base.countdown_duration_invalid,
            &ours.countdown_duration_invalid,
            &theirs.countdown_duration_invalid,
        ),
        tick_debt_secs: pick(
            &base.tick_debt_secs,
            &ours.tick_debt_secs,
            &theirs.tick_debt_secs,
        ),
    }
}

/// Single-flight state for full AI detail fetches: the in-flight set and
/// the generation counter live under one mutex so claiming a slot and
/// capturing its generation are atomic. Disabling the AI widget bumps the
/// generation (`invalidate`), and a worker started before that can neither
/// write its (now other-account) result back nor release a newer claim,
/// the resurrection the bare `HashSet` allowed.
#[derive(Default)]
pub struct AiFullFlightState {
    pub generation: u64,
    pub in_flight: HashSet<String>,
}

impl AiFullFlightState {
    /// Claims the slot for `id`, returning the generation the worker must
    /// commit against, or `None` when a fetch is already running.
    pub fn claim(&mut self, id: &str) -> Option<u64> {
        if !self.in_flight.insert(id.to_owned()) {
            return None;
        }
        Some(self.generation)
    }

    /// Bumps the generation and drops every claim (widget disabled). Claims
    /// are re-created by the next `claim`; stale workers fail the generation
    /// check and cannot release the new claim because their captured
    /// generation no longer matches.
    pub fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.in_flight.clear();
        self.in_flight.shrink_to_fit();
    }

    /// Releases `id`'s claim only when it still belongs to `generation`.
    pub fn release_claim(&mut self, id: &str, generation: u64) {
        if self.generation == generation {
            self.in_flight.remove(id);
        }
    }

    pub fn is_current(&self, generation: u64) -> bool {
        self.generation == generation
    }
}

/// Process-wide shared SMTC media snapshot so multi-monitor `WidgetRuntime` instances
/// (`ShowOnAllMonitors: true`, `SecondaryWidgets: true`) share a single snapshot,
/// `in_flight` guard, and poll throttle instead of racing independent SMTC refreshes.
static SHARED_MEDIA_SESSION: LazyLock<Arc<Mutex<telemetry::MediaSessionSnapshot>>> =
    LazyLock::new(|| Arc::new(Mutex::new(telemetry::MediaSessionSnapshot::default())));

pub fn shared_media_session() -> Arc<Mutex<telemetry::MediaSessionSnapshot>> {
    Arc::clone(&SHARED_MEDIA_SESSION)
}

fn initial_media_session(is_preview: bool) -> Arc<Mutex<telemetry::MediaSessionSnapshot>> {
    if is_preview {
        return Arc::new(Mutex::new(telemetry::MediaSessionSnapshot::default()));
    }
    #[cfg(not(test))]
    {
        shared_media_session()
    }
    #[cfg(test)]
    {
        Arc::new(Mutex::new(telemetry::MediaSessionSnapshot::default()))
    }
}

impl WidgetRuntime {
    /// Installs the app-shell host callbacks (settings spawn, Genie window
    /// actions, widget-data wakeups). Called by the dock at runtime creation
    /// and on settings reload; previews/tests leave them unset.
    pub fn install_host_callbacks(
        &mut self,
        open_settings_for_widget: OpenSettingsCallback,
        post_genie_action: PostGenieCallback,
        notify_data_ready: NotifyDataReadyCallback,
    ) {
        self.open_settings_for_widget_cb = Some(open_settings_for_widget);
        self.post_genie_action_cb = Some(post_genie_action);
        self.notify_data_ready_cb = Some(notify_data_ready);
    }

    pub fn open_settings_for_widget(&self, widget_id: &str) {
        if let Some(callback) = &self.open_settings_for_widget_cb {
            callback(widget_id);
        }
    }

    pub fn post_genie_window_action(
        &self,
        target_dock_hwnd: Option<usize>,
        action: GenieWindowAction,
    ) -> bool {
        self.post_genie_action_cb
            .as_ref()
            .is_some_and(|callback| callback(target_dock_hwnd, action))
    }

    pub fn notify_data_ready(&self) {
        if let Some(callback) = &self.notify_data_ready_cb {
            callback();
        }
    }
}

/// Telemetry every dock renders from the same data: one instance per process, so
/// a second monitor's dock finds the caches fresh instead of fetching again.
/// Refresh coordination state (claims, generations, queues) travels with its cache.
struct SharedTelemetry {
    twitch: Arc<Mutex<telemetry::TwitchCache>>,
    kick: Arc<Mutex<telemetry::KickCache>>,
    kick_live_update: Arc<Mutex<Option<flyout::LiveUpdateHandle>>>,
    weather: Arc<Mutex<telemetry::WeatherCache>>,
    weather_extra: Arc<Mutex<WeatherExtraCaches>>,
    currency: Arc<Mutex<telemetry::CurrencyCache>>,
    currency_pairs: Arc<Mutex<telemetry::CurrencyPairCaches>>,
    crypto: Arc<Mutex<telemetry::CryptoCache>>,
    stock_market: Arc<Mutex<telemetry::StockMarketCache>>,
    stock_market_extra: Arc<Mutex<telemetry::StockMarketCaches>>,
    git_status: Arc<Mutex<telemetry::GitStatusCache>>,
    github_activity: Arc<Mutex<telemetry::GitHubActivityCache>>,
    email_activity: Arc<Mutex<telemetry::EmailActivityCache>>,
    bt_battery: Arc<Mutex<telemetry::BluetoothBatteryCache>>,
    wb_generation: Arc<AtomicU64>,
    wb_queue: Arc<Mutex<WirelessRefreshQueue>>,
    wb_live_update: Arc<Mutex<Option<flyout::LiveUpdateHandle>>>,
    ai_usage: Arc<Mutex<telemetry::AiUsageCache>>,
    social: Arc<Mutex<telemetry::SocialCache>>,
    ai_full: Arc<Mutex<HashMap<String, (Instant, telemetry::AiFullDetail)>>>,
    ai_full_in_flight: Arc<Mutex<AiFullFlightState>>,
    ai_full_retry_at: Arc<Mutex<HashMap<String, Instant>>>,
    analytics: Arc<Mutex<telemetry::AnalyticsCache>>,
    analytics_live_update: Arc<Mutex<Option<flyout::LiveUpdateHandle>>>,
    /// Synced-lyrics cache shared by every dock, so one track is fetched once per process.
    lyrics: Arc<Mutex<lyrics::LyricsCache>>,
    insights: Arc<crate::insights::InsightState>,
    prayer: std::sync::LazyLock<Arc<Mutex<telemetry::PrayerRuntime>>>,
    prayer_extra: std::sync::LazyLock<Arc<Mutex<PrayerExtraRuntimes>>>,
    markets: std::sync::LazyLock<Arc<Mutex<telemetry::MarketsCache>>>,
    brightness: Arc<brightness::BrightnessController>,
    last_brightness_poll: Arc<Mutex<Option<Instant>>>,
    last_wb_poll: Arc<Mutex<Option<Instant>>>,
    system_info: Arc<Mutex<Option<super::system_info::SystemInfo>>>,
    system_info_loading: Arc<AtomicBool>,
    stats: telemetry::SystemStatsSampler,
    net: Arc<Mutex<telemetry::NetSpeedSampler>>,
    /// One poll snapshot and one top-process state for the whole process: the
    /// first dock samples drives, keyboard and processes, every other dock reuses it.
    poll_snapshot: Arc<Mutex<WidgetPollSnapshot>>,
    stats_top: Arc<Mutex<Vec<TopProcessRow>>>,
    stats_top_cpu: Arc<Mutex<Vec<TopCpuRow>>>,
    stats_cpu_baseline: Arc<Mutex<Option<CpuTimeBaseline>>>,
    stats_top_in_flight: Arc<AtomicBool>,
    last_stats_top: Arc<Mutex<Option<Instant>>>,
    focus: SharedFocusSession,
    awake: Arc<Mutex<awake::AwakeSession>>,
    timers: Arc<Mutex<SharedTimers>>,
}

fn shared_telemetry() -> &'static SharedTelemetry {
    static SHARED: std::sync::OnceLock<SharedTelemetry> = std::sync::OnceLock::new();
    SHARED.get_or_init(|| SharedTelemetry {
        twitch: Arc::default(),
        kick: Arc::default(),
        kick_live_update: Arc::default(),
        weather: Arc::default(),
        weather_extra: Arc::default(),
        currency: Arc::default(),
        currency_pairs: Arc::default(),
        crypto: Arc::default(),
        stock_market: Arc::default(),
        stock_market_extra: Arc::default(),
        git_status: Arc::default(),
        github_activity: Arc::default(),
        email_activity: Arc::default(),
        bt_battery: Arc::default(),
        wb_generation: Arc::default(),
        wb_queue: Arc::default(),
        wb_live_update: Arc::default(),
        ai_usage: Arc::default(),
        social: Arc::default(),
        ai_full: Arc::default(),
        ai_full_in_flight: Arc::default(),
        ai_full_retry_at: Arc::default(),
        analytics: Arc::default(),
        analytics_live_update: Arc::default(),
        lyrics: Arc::default(),
        insights: Arc::new(crate::insights::InsightState::live()),
        prayer: std::sync::LazyLock::new(|| {
            Arc::new(Mutex::new(telemetry::PrayerRuntime::default()))
        }),
        prayer_extra: std::sync::LazyLock::new(|| {
            Arc::new(Mutex::new(PrayerExtraRuntimes::default()))
        }),
        markets: std::sync::LazyLock::new(|| {
            Arc::new(Mutex::new(telemetry::MarketsCache::default()))
        }),
        brightness: Arc::new(brightness::BrightnessController::new()),
        last_brightness_poll: Arc::default(),
        last_wb_poll: Arc::default(),
        system_info: Arc::default(),
        system_info_loading: Arc::default(),
        stats: telemetry::SystemStatsSampler::default(),
        net: Arc::default(),
        poll_snapshot: Arc::default(),
        stats_top: Arc::default(),
        stats_top_cpu: Arc::default(),
        stats_cpu_baseline: Arc::default(),
        stats_top_in_flight: Arc::default(),
        last_stats_top: Arc::default(),
        focus: SharedFocusSession::default(),
        awake: Arc::default(),
        timers: Arc::default(),
    })
}

impl WidgetRuntime {
    /// A dock's runtime: its own UI state over the process-wide telemetry caches.
    /// [`Self::with_settings`] keeps private caches for previews and tests.
    pub fn with_shared_telemetry(settings: &DockSettings) -> Self {
        Self::build(
            settings,
            Some(shared_telemetry()),
            RuntimeMode::Production,
            None,
        )
    }
}

#[cfg(test)]
mod shared_telemetry_tests {
    use super::*;

    #[test]
    fn shared_telemetry_caches_are_process_global() {
        let settings = DockSettings::default();
        let first = WidgetRuntime::with_shared_telemetry(&settings);
        let second = WidgetRuntime::with_shared_telemetry(&settings);
        assert!(Arc::ptr_eq(&first.weather, &second.weather));
        assert!(Arc::ptr_eq(&first.crypto, &second.crypto));
        assert!(Arc::ptr_eq(&first.wb_queue, &second.wb_queue));
        assert!(Arc::ptr_eq(&first.ai_usage, &second.ai_usage));
        assert!(Arc::ptr_eq(&first.brightness, &second.brightness));
        assert!(Arc::ptr_eq(&first.system_info, &second.system_info));
        assert!(Arc::ptr_eq(&first.bt_battery, &second.bt_battery));
        assert!(!first.night_light_on);
        // The expensive poll inputs and the top-process sweep are process-wide too.
        assert!(Arc::ptr_eq(&first.poll_snapshot, &second.poll_snapshot));
        assert!(Arc::ptr_eq(&first.stats_top, &second.stats_top));
        assert!(Arc::ptr_eq(
            &first.stats_top_in_flight,
            &second.stats_top_in_flight
        ));
        assert!(Arc::ptr_eq(&first.last_stats_top, &second.last_stats_top));
        // UI state and private runtimes stay independent.
        let private = WidgetRuntime::with_settings(&settings);
        assert!(!Arc::ptr_eq(&first.stats_top, &private.stats_top));
        assert!(!Arc::ptr_eq(&first.poll_snapshot, &private.poll_snapshot));
        assert!(!Arc::ptr_eq(&first.weather, &private.weather));
        assert!(!Arc::ptr_eq(&first.brightness, &private.brightness));
    }

    #[test]
    fn lyrics_are_shared_between_docks_once_enabled() {
        let mut lyrics_settings = DockSettings::default();
        lyrics_settings.set_media_lyrics_enabled(true);
        let mut shared_a = WidgetRuntime::with_shared_telemetry(&lyrics_settings);
        let mut shared_b = WidgetRuntime::with_shared_telemetry(&lyrics_settings);
        shared_a.sync_lazy_subsystems(&lyrics_settings);
        shared_b.sync_lazy_subsystems(&lyrics_settings);
        assert!(Arc::ptr_eq(
            shared_a.lyrics.as_ref().expect("shared lyrics"),
            shared_b.lyrics.as_ref().expect("shared lyrics")
        ));
        let mut private = WidgetRuntime::with_settings(&lyrics_settings);
        private.sync_lazy_subsystems(&lyrics_settings);
        assert!(!Arc::ptr_eq(
            shared_a.lyrics.as_ref().expect("shared lyrics"),
            private.lyrics.as_ref().expect("private lyrics")
        ));
    }
}

impl Default for WidgetRuntime {
    fn default() -> Self {
        Self::with_settings(&DockSettings::default())
    }
}

impl WidgetRuntime {
    pub fn with_settings(settings: &DockSettings) -> Self {
        Self::build(settings, None, RuntimeMode::Production, None)
    }

    /// Creates a fail-closed isolated preview runtime with a fixed deterministic
    /// clock, in-memory stores, and disabled OS/hardware/credential/worker backends.
    #[must_use]
    pub fn for_preview(settings: &DockSettings) -> Self {
        Self::for_preview_with_clock(settings, PreviewClock::default_fixed())
    }

    /// Creates a fail-closed isolated preview runtime anchored to `clock`.
    #[must_use]
    pub fn for_preview_with_clock(settings: &DockSettings, clock: PreviewClock) -> Self {
        Self::build(settings, None, RuntimeMode::Preview, Some(clock))
    }

    /// True when this runtime operates under fail-closed preview isolation.
    #[must_use]
    pub const fn is_preview(&self) -> bool {
        matches!(self.mode, RuntimeMode::Preview)
    }

    /// Monotonic `Instant` respecting [`Self::preview_clock`] in preview mode.
    #[must_use]
    pub fn now_instant(&self) -> Instant {
        self.preview_clock
            .map_or_else(Instant::now, |clock| clock.instant)
    }

    /// Wall-clock UTC Unix seconds (signed) respecting [`Self::preview_clock`] in preview mode.
    #[must_use]
    pub fn now_unix_secs_i64(&self) -> i64 {
        self.preview_clock
            .map_or_else(telemetry::unix_now_secs_i64, |clock| clock.utc_unix_secs)
    }

    /// Wall-clock UTC Unix seconds (unsigned) respecting [`Self::preview_clock`] in preview mode.
    #[must_use]
    pub fn now_unix_secs(&self) -> u64 {
        self.preview_clock
            .map_or_else(telemetry::unix_now_secs, PreviewClock::utc_unix_secs_u64)
    }

    /// Wall-clock `LocalClockInfo` respecting [`Self::preview_clock`] in preview mode.
    #[must_use]
    pub fn local_clock_info(&self) -> telemetry::LocalClockInfo {
        self.preview_clock
            .map_or_else(telemetry::local_clock_info, PreviewClock::local_clock_info)
    }

    /// Shared `ClockSample` respecting [`Self::preview_clock`] in preview mode.
    #[must_use]
    pub fn clock_sample_now(&self) -> telemetry::ClockSample {
        self.preview_clock.map_or_else(
            || self.clock_sample.get_or_sample(telemetry::ClockSample::now),
            PreviewClock::clock_sample,
        )
    }

    /// Period progress respecting [`Self::preview_clock`] in preview mode.
    #[must_use]
    pub fn day_progress_detail(&self) -> telemetry::DayProgressDetail {
        self.preview_clock.map_or_else(
            telemetry::day_progress_detail,
            PreviewClock::day_progress_detail,
        )
    }

    /// `(day, week, year, remaining_hours)` respecting [`Self::preview_clock`].
    #[must_use]
    pub fn day_progress_metrics(&self) -> (f32, f32, f32, u32) {
        let d = self.day_progress_detail();
        (d.day_ratio, d.week_ratio, d.year_ratio, d.remaining_hours)
    }

    /// Current Unix UTC seconds respecting [`Self::preview_clock`] in preview mode.
    #[must_use]
    pub fn unix_secs_now(&self) -> u64 {
        self.preview_clock.map_or_else(
            || {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_secs())
            },
            PreviewClock::utc_unix_secs_u64,
        )
    }

    /// Constructs either a shared-telemetry dock runtime (`Some(shared)`) or a
    /// private preview/test runtime (`None`) without allocating throwaway `Arc`/`Mutex`
    /// caches that `with_shared_telemetry` previously created and immediately dropped.
    fn build(
        settings: &DockSettings,
        shared: Option<&SharedTelemetry>,
        mode: RuntimeMode,
        preview_clock: Option<PreviewClock>,
    ) -> Self {
        let is_preview = matches!(mode, RuntimeMode::Preview);
        let countdown_default_secs = u64::from(settings.countdown_default_minutes()) * 60;
        let (focus, awake, timer_sync, timers_seed) = if let Some(s) = shared {
            let focus = s.focus.clone();
            focus.mark_process_shared();
            let awake = awake::AwakeController::with_shared_session(Arc::clone(&s.awake));
            let (timer_sync, timers) = TimerSync::with_shared(Arc::clone(&s.timers));
            (focus, awake, timer_sync, timers)
        } else if is_preview {
            (
                SharedFocusSession::default(),
                awake::AwakeController::in_memory(Arc::new(Mutex::new(
                    awake::AwakeSession::default(),
                ))),
                TimerSync::default(),
                None,
            )
        } else {
            (
                SharedFocusSession::default(),
                awake::AwakeController::default(),
                TimerSync::default(),
                None,
            )
        };
        let boot_instant = preview_clock.map_or_else(Instant::now, |clock| clock.instant);
        let mut runtime = Self {
            mode,
            preview_clock,
            stats: shared.map_or_else(telemetry::SystemStatsSampler::default, |s| s.stats.clone()),
            net: telemetry::NetSpeedSampler::default(),
            cpu_pct: 0,
            ram_pct: 0,
            stats_uptime: String::new(),
            stats_top: shared.map_or_else(
                || Arc::new(Mutex::new(Vec::new())),
                |s| Arc::clone(&s.stats_top),
            ),
            last_stats_top: shared.map_or_else(
                || Arc::new(Mutex::new(None)),
                |s| Arc::clone(&s.last_stats_top),
            ),
            stats_live_update: Arc::new(Mutex::new(None)),
            stats_top_in_flight: shared.map_or_else(
                || Arc::new(AtomicBool::new(false)),
                |s| Arc::clone(&s.stats_top_in_flight),
            ),
            stats_top_cpu: shared.map_or_else(
                || Arc::new(Mutex::new(Vec::new())),
                |s| Arc::clone(&s.stats_top_cpu),
            ),
            stats_process_sort: StatsProcessSort::default(),
            stats_cpu_baseline: shared.map_or_else(
                || Arc::new(Mutex::new(None)),
                |s| Arc::clone(&s.stats_cpu_baseline),
            ),
            stats_island_seen: None,
            ai_detail_seen: None,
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
            weather_width: crate::weather_width_dips_for(settings),
            netspeed_width: 156.0,
            storage_width: 124.0,
            bt_width: 78.0,
            prayer_width: 152.0,
            brightness_width: brightness_width_dips(settings.brightness_show_percent()),
            brightness: shared.map_or_else(
                || Arc::new(brightness::BrightnessController::new()),
                |s| Arc::clone(&s.brightness),
            ),
            brightness_live_update: Arc::new(Mutex::new(None)),
            power_mode: Arc::new(Mutex::new(if is_preview {
                power_mode::PowerModeController::new(Arc::new(power_mode::DisabledPowerModeBackend))
            } else {
                power_mode::PowerModeController::default()
            })),
            power_mode_live_update: Arc::new(Mutex::new(None)),
            brightness_wheel_remainder: 0,
            last_brightness_poll: shared
                .map_or_else(Arc::default, |s| Arc::clone(&s.last_brightness_poll)),
            net_down_history: VecDeque::new(),
            net_up_history: VecDeque::new(),
            net_history_generation: 0,
            flyout_samples_widget: None,
            dock_card_widget: None,
            dock_card_day_change_pending: false,
            open_settings_for_widget_cb: None,
            post_genie_action_cb: None,
            notify_data_ready_cb: None,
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
            countdown_duration_draft: None,
            countdown_duration_invalid: false,
            focus,
            awake,
            focus_running: false,
            focus_preset_mins: 25,
            focus_remaining_secs: 25 * 60,
            focus_completed: 0,
            twitch: shared.map_or_else(Arc::default, |s| Arc::clone(&s.twitch)),
            kick: shared.map_or_else(Arc::default, |s| Arc::clone(&s.kick)),
            kick_live_update: shared.map_or_else(Arc::default, |s| Arc::clone(&s.kick_live_update)),
            weather: shared.map_or_else(Arc::default, |s| Arc::clone(&s.weather)),
            weather_extra: shared.map_or_else(Arc::default, |s| Arc::clone(&s.weather_extra)),
            weather_extra_retry: std::collections::HashMap::new(),
            weather_last_city: String::new(),
            weather_fail_count: 0,
            weather_extra_fails: std::collections::HashMap::new(),
            weather_reachability: None,
            weather_route: None,
            weather_route_sampled: false,
            weather_retry_at: None,
            currency: shared.map_or_else(Arc::default, |s| Arc::clone(&s.currency)),
            currency_pairs: shared.map_or_else(Arc::default, |s| Arc::clone(&s.currency_pairs)),
            crypto: shared.map_or_else(Arc::default, |s| Arc::clone(&s.crypto)),
            converter_amount: 100.0,
            converter_base: 0,
            stock_market: shared.map_or_else(Arc::default, |s| Arc::clone(&s.stock_market)),
            stock_market_extra: shared
                .map_or_else(Arc::default, |s| Arc::clone(&s.stock_market_extra)),
            git_status: shared.map_or_else(Arc::default, |s| Arc::clone(&s.git_status)),
            git_status_extra: Vec::new(),
            github_activity: shared.map_or_else(Arc::default, |s| Arc::clone(&s.github_activity)),
            github_activity_extra: Vec::new(),
            github_activity_alert_repository: None,
            github_activity_alert_account: None,
            github_activity_alert_credential_revision: None,
            github_activity_alert_review_count: None,
            email_activity: shared.map_or_else(Arc::default, |s| Arc::clone(&s.email_activity)),
            prayer: if shared.is_some() {
                std::sync::LazyLock::new(|| {
                    Arc::clone(std::sync::LazyLock::force(&shared_telemetry().prayer))
                })
            } else {
                std::sync::LazyLock::new(Default::default)
            },
            prayer_extra: if shared.is_some() {
                std::sync::LazyLock::new(|| {
                    Arc::clone(std::sync::LazyLock::force(&shared_telemetry().prayer_extra))
                })
            } else {
                std::sync::LazyLock::new(Default::default)
            },
            prayer_extra_retry: std::collections::HashMap::new(),
            prayer_live_update: std::sync::LazyLock::new(Default::default),
            prayer_last_key: None,
            pending_prayer_reminder: None,
            prayer_retry_at: None,
            markets: if shared.is_some() {
                std::sync::LazyLock::new(|| {
                    Arc::clone(std::sync::LazyLock::force(&shared_telemetry().markets))
                })
            } else {
                std::sync::LazyLock::new(Default::default)
            },
            markets_live_update: std::sync::LazyLock::new(Default::default),
            bt_battery: shared.map_or_else(Arc::default, |s| Arc::clone(&s.bt_battery)),
            bt_summary_pairs: Mutex::new(None),
            bt_chip_devices: Mutex::new(None),
            wb_generation: shared.map_or_else(Arc::default, |s| Arc::clone(&s.wb_generation)),
            wb_queue: shared.map_or_else(Arc::default, |s| Arc::clone(&s.wb_queue)),
            last_wb_poll: shared.map_or_else(Arc::default, |s| Arc::clone(&s.last_wb_poll)),
            wb_live_update: shared.map_or_else(Arc::default, |s| Arc::clone(&s.wb_live_update)),
            notified_low_bt: HashMap::new(),
            net_shared: shared.map(|s| Arc::clone(&s.net)),
            ai_usage: shared.map_or_else(Arc::default, |s| Arc::clone(&s.ai_usage)),
            insights: shared.map_or_else(Arc::default, |s| Arc::clone(&s.insights)),
            social: shared.map_or_else(Arc::default, |s| Arc::clone(&s.social)),
            ai_full: shared.map_or_else(Arc::default, |s| Arc::clone(&s.ai_full)),
            ai_full_in_flight: shared
                .map_or_else(Arc::default, |s| Arc::clone(&s.ai_full_in_flight)),
            ai_full_retry_at: shared.map_or_else(Arc::default, |s| Arc::clone(&s.ai_full_retry_at)),
            analytics: shared.map_or_else(Arc::default, |s| Arc::clone(&s.analytics)),
            analytics_live_update: shared
                .map_or_else(Arc::default, |s| Arc::clone(&s.analytics_live_update)),
            media_session: initial_media_session(is_preview),
            media_palette: Mutex::new(media_ambient::AmbientPaletteCache::default()),
            media_timeline: MediaTimeline::default(),
            media_drag: None,
            media_last_present: None,
            media_seek: telemetry::SeekCoalescer::default(),
            last_media_session_identity: String::new(),
            timeline_epoch: boot_instant,
            poll_snapshot: shared.map_or_else(Arc::default, |s| Arc::clone(&s.poll_snapshot)),
            poll_snapshot_shared: shared.is_some(),
            stats_shared: shared.is_some(),
            clock_sample: telemetry::TtlMemo::new(CLOCK_SAMPLE_TTL),
            battery_sample: telemetry::TtlMemo::new(BATTERY_SAMPLE_TTL),
            preview_battery: Mutex::new(None),
            local_widget_store: Mutex::new(if is_preview {
                super::local_widgets::LocalWidgetStore::in_memory(
                    opentaskbar_core::local_widget_data::LocalWidgetData::default(),
                )
            } else {
                super::local_widgets::LocalWidgetStore::default()
            }),
            reminders: if is_preview {
                super::reminders::ReminderService::in_memory(
                    super::reminders::ReminderBook::default(),
                )
            } else {
                super::reminders::ReminderService::default()
            },
            system_info: shared.map_or_else(Arc::default, |s| Arc::clone(&s.system_info)),
            system_info_loading: shared
                .map_or_else(Arc::default, |s| Arc::clone(&s.system_info_loading)),
            shutdown_timer: super::shutdown_timer::ShutdownTimer::default(),
            sticky_notes: if is_preview {
                super::sticky_notes::NoteService::in_memory(super::sticky_notes::NoteBook::default())
            } else {
                super::sticky_notes::NoteService::default()
            },
            net_monitor: NetMonitorClient::default(),
            hover: WidgetHoverCoordinator::new(),
            // Read lazily by `tick()` only when `quicksettings` is enabled so startup
            // never hits the registry for an unused widget.
            night_light_on: false,
            wifi_on: false,
            bluetooth_on: false,
            radio_loading: true,
            radio_unavailable: false,
            wifi_target: None,
            bluetooth_target: None,
            radio_denied: false,
            radio_failed: false,
            battery_anim_start: boot_instant,
            battery_charging: false,
            keyboard_override: None,
            keyboard_target_hwnd: None,
            last_tick: boot_instant,
            startup_at: boot_instant,
            tick_debt_secs: 0.0,
            defer_remote_fetch: false,
            poll_deadlines: crate::poll_deadlines::PollDeadlines::default(),
            force_poll: false,
            remote_fetch_paused: false,
            last_night_light_check: None,
            tooltip_text: None,
            ai_detected_cache: std::cell::RefCell::new(HashMap::new()),
            audio_detail_cache: None,
            keyboard_layouts_cache: None,
            lyrics: None,
            shared_lyrics: shared.map(|s| Arc::clone(&s.lyrics)),
            worldclock_active_id: None,
            release_mask: None,
            release_fingerprint: None,
            timer_sync,
            expanded_chip: None,
            screen_time: if is_preview {
                Arc::new(Mutex::new(None))
            } else {
                crate::screen_time::shared_screen_time()
            },
            screen_time_live_update: Arc::new(Mutex::new(None)),
            screen_time_icons: Arc::default(),
            screen_time_icon_rev: Arc::new(AtomicU64::new(0)),
            screen_time_last_check: None,
            preview_dev_data: None,
            screen_time_chip: Mutex::default(),
        };
        if shared.is_some() {
            runtime.sync_focus_mirrors();
            // Seed the mirrors from live shared state only; the first dock keeps its
            // settings-derived countdown default until it advances the clock.
            if let Some(timers) = timers_seed {
                runtime.apply_timers(timers);
            }
        }
        runtime
    }

    pub fn sync_countdown_default(&mut self, settings: &DockSettings) {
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

/// One email row inside the expanded Dynamic Island Email card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IslandEmailRow {
    pub sender: String,
    pub subject: String,
    pub time_label: String,
    pub unread: bool,
    pub initials: String,
    pub avatar_rgb: (u8, u8, u8),
}

/// Email-specific expanded Dynamic Island card (Gmail / Outlook / signed-out setup).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IslandEmailDetail {
    pub provider: opentaskbar_widgets::telemetry::EmailProvider,
    pub provider_name: String,
    pub address: String,
    pub unread_count: Option<u32>,
    pub signed_out: bool,
    pub setup_title: String,
    pub setup_message: String,
    pub setup_button: String,
    pub rows: Vec<IslandEmailRow>,
    pub folder_label: String,
    pub open_inbox_label: String,
    pub refresh_label: String,
}

/// One task row inside the expanded Dynamic Island Todo card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IslandTodoRow {
    pub id: u64,
    pub title: String,
    pub completed: bool,
}

/// Todo-specific expanded Dynamic Island card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IslandTodoDetail {
    pub title: String,
    pub remaining_label: String,
    pub tasks: Vec<IslandTodoRow>,
    pub placeholder: String,
    pub submit_label: String,
    pub empty_label: String,
}

/// One horizontal file tile inside the expanded Dynamic Island FileDrop card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IslandFileTile {
    pub id: u64,
    pub thumbnail: Option<opentaskbar_ui::file_thumbnail::Thumbnail>,
    pub index: usize,
    pub name: String,
    pub size_label: String,
    pub ext_badge: String,
    pub badge_rgb: (u8, u8, u8),
}

/// FileDrop-specific expanded Dynamic Island card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IslandFileDropDetail {
    pub title: &'static str,
    pub count_label: String,
    pub clear_label: &'static str,
    pub drop_hint: &'static str,
    pub empty_label: &'static str,
    pub files: Vec<IslandFileTile>,
}

/// One selectable vertical row inside the expanded Dynamic Island KeyboardLayout card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IslandKeyboardRow {
    pub hkl: isize,
    pub code: String,
    pub display_name: String,
    pub active: bool,
}

/// KeyboardLayout-specific expanded Dynamic Island card (zero badges/hints clutter).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IslandKeyboardDetail {
    pub title: String,
    pub rows: Vec<IslandKeyboardRow>,
}

/// Screenshot-specific expanded Dynamic Island card (3 clean modes + compact last-capture row).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IslandScreenshotDetail {
    pub title: &'static str,
    pub modes: [&'static str; 3],
    pub last_filename: Option<String>,
    pub copy_label: &'static str,
    pub folder_label: &'static str,
}

/// Expanded Dynamic Island detail data for Pack 7 widgets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IslandPack7Detail {
    Email(IslandEmailDetail),
    Todo(IslandTodoDetail),
    FileDrop(IslandFileDropDetail),
    Keyboard(IslandKeyboardDetail),
    Screenshot(IslandScreenshotDetail),
}

#[derive(Clone, Copy, Debug)]
pub enum GenieWindowAction {
    Activate { hwnd: usize, pid: u32 },
    ActivateOrToggle { hwnd: usize, pid: u32 },
    Close { hwnd: usize, pid: u32 },
}
