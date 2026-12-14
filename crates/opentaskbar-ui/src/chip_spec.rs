//! Shared widget-chip model types: the exact per-widget chip specs, icon
//! payloads, and telemetry column readouts rendered by both the dock chips
//! and the Dynamic Island productivity capsule.
//!
//! Extracted from the dock's DComp model so the widgets layer can build chip
//! specs without depending on dock internals. The type re-exports in
//! `dock::dcomp` keep every existing path resolving.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::DockSettings;
use opentaskbar_design::Rgb;
use opentaskbar_widgets::media_ambient::AmbientPalette;

/// Icon payload for a dock widget chip. Built-ins use a Fluent glyph; user
/// widgets can supply theme-tinted vector path data or a PNG asset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WidgetIcon {
    /// Segoe Fluent Icons code point (e.g. `0xE8B7` for Folder).
    Glyph(u16),
    /// Lucide-style `StreamGeometry` path data resolved through Direct2D.
    PathData(String),
    /// Named built-in Lucide outline rendered with the shared round stroke style.
    Lucide {
        name: &'static str,
        scale: LucideScale,
        style: LucideStyle,
    },
    /// PNG file path, decoded and cached by `widgets::widget_icons`.
    Asset(std::path::PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LucideScale {
    ThreeQuarter,
    Native,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LucideStyle {
    Outline,
    Fill,
}

impl LucideScale {
    pub const fn factor(self) -> f32 {
        match self {
            Self::ThreeQuarter => 0.75,
            Self::Native => 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidgetInteraction {
    Idle,
    Hovered(Option<u8>),
    Pressed(Option<u8>),
}

/// Widget chip chrome for standard cards, glass dock shells, and the Dynamic Island.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipChrome {
    /// Standard dock widget card (`draw_chip_card`).
    Card,
    /// Translucent chip for a shared glass shell.
    Glass,
    /// Self-backed frosted pill for a dock without a shared shell.
    FrostedPill,
    /// Frameless Dynamic Island chip: no card at rest, a subtle 12 DIP rounded
    /// hover/press pill only while hovered or pressed.
    Bare,
}

pub const GLASS_CHIP_RADIUS_DIPS: f32 = 12.0;

impl ChipChrome {
    pub fn for_dock(settings: &opentaskbar_core::settings::DockSettings) -> Self {
        use opentaskbar_core::settings::{DockShellStyle, GlassRimStyle};

        if settings.dock_shell_style == DockShellStyle::Bare {
            Self::FrostedPill
        } else if settings.dock_shell_style == DockShellStyle::SplitIslands
            || matches!(
                settings.glass_rim_style,
                GlassRimStyle::GradientRim | GlassRimStyle::SoftHalo
            )
        {
            Self::Glass
        } else {
            Self::Card
        }
    }
}

/// One telemetry column rendered inside `WidgetChipSpec::SystemStats` (CPU, RAM, GPU, GPU °C).
#[derive(Clone, Debug)]
pub struct SystemStatColumn {
    pub label: String,
    pub value_text: String,
    pub ratio: f32,
    pub bar_color: Rgb,
    pub warm_text: bool,
}

/// What a compact productivity capsule shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProductivityChip {
    /// Flip-clock digits only; the city and offset live in the hover tooltip.
    FlipClock {
        hours: String,
        minutes: String,
        tooltip: String,
    },
    /// Note icon, latest note and note count.
    Notes { latest: String, count: usize },
    /// Clipboard icon and the latest clip in a monospace face.
    Clipboard { latest: String },
    /// Cup icon, `HH:MM:SS` countdown and the session switch.
    Awake { countdown: String, active: bool },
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

/// Explicit open-issue count state so unavailable readings never fabricate `"0"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueCount {
    /// Confirmed count from the provider (`0` is valid and always rendered).
    Known(u64),
    /// Count is unavailable; renders last known value (muted) or `"–"` (en-dash).
    Unknown,
}

impl IssueCount {
    /// Converts an optional raw count into an explicit [`IssueCount`].
    #[must_use]
    pub fn from_option(count: Option<u64>) -> Self {
        count.map_or(Self::Unknown, Self::Known)
    }

    /// Resolves `(text, muted)` using the last known count when available, or `"–"`
    /// when no reading has ever succeeded. Never fabricates `"0"`.
    #[must_use]
    pub fn display_text(
        self,
        last_known: Option<u64>,
        format_count: impl Fn(u64) -> String,
    ) -> (String, bool) {
        match self {
            Self::Known(count) => (format_count(count), false),
            Self::Unknown => match last_known {
                Some(count) => (format_count(count), true),
                None => ("–".to_owned(), true),
            },
        }
    }
}

/// Backdrop source captured with the foreground, so a channel switch cannot
/// combine the previous video's colors with the new playback state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveAmbient {
    pub palette: AmbientPalette,
    pub playing: bool,
}

/// Compact pill readout for a live Twitch / Kick channel: avatar monogram, channel name
/// and viewer count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveChannelPill {
    pub channel: String,
    pub monogram: String,
    pub viewers: String,
    pub ambient: AmbientPalette,
}

/// Compact pill readout for a YouTube video currently playing from the configured channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoPlaybackPill {
    pub elapsed: String,
    /// Fill ratio in thousandths, so chip specs stay `Eq` and cache keys stay stable.
    pub ratio_permille: u16,
}

/// Visual rendering hints shared between `WidgetRuntime::chip_spec` and `dock/dcomp.rs`
/// so enhanced chip visuals (Media art/progress/playing, Focus ring/phase, Countdown bar,
/// Storage drive bars, Clock Below layout, OpenRouter credit bar) stay in sync with cache keys
/// without breaking the public `WidgetChipSpec` enum layout consumed by `ui/settings.rs`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaChipHint {
    pub playing: bool,
    pub progress: f32,
    pub cover_path: Option<String>,
    pub cover_pixels: Option<Arc<(u32, u32, Vec<u8>)>>,
    pub artwork_revision: u64,
    pub timeline_status: opentaskbar_widgets::telemetry::TimelineStatus,
    pub has_media: bool,
    /// True when the adaptive ambient gradient backdrop is actively composited behind the chip.
    pub adaptive_backdrop_active: bool,
    /// Accent RGB derived from album artwork when adaptive background is enabled.
    pub ambient_accent: Option<Rgb>,
}

pub static CHIP_FOCUS_IS_BREAK: AtomicBool = AtomicBool::new(false);
pub static CHIP_FOCUS_RATIO_BITS: AtomicU32 = AtomicU32::new(0);
pub static CHIP_COUNTDOWN_RATIO_BITS: AtomicU32 = AtomicU32::new(0);
pub static CHIP_MEDIA_HINT: LazyLock<Mutex<MediaChipHint>> =
    LazyLock::new(|| Mutex::new(MediaChipHint::default()));
pub static CHIP_STORAGE_RATIOS: LazyLock<Mutex<HashMap<String, f32>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn set_chip_focus_hint(is_break: bool, ratio: f32) {
    CHIP_FOCUS_IS_BREAK.store(is_break, Ordering::Relaxed);
    CHIP_FOCUS_RATIO_BITS.store(ratio.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
}

pub fn chip_focus_hint() -> (bool, f32) {
    let is_break = CHIP_FOCUS_IS_BREAK.load(Ordering::Relaxed);
    let ratio = f32::from_bits(CHIP_FOCUS_RATIO_BITS.load(Ordering::Relaxed)).clamp(0.0, 1.0);
    (is_break, ratio)
}

pub fn set_chip_countdown_ratio(ratio: f32) {
    CHIP_COUNTDOWN_RATIO_BITS.store(ratio.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
}

pub fn chip_countdown_ratio() -> f32 {
    f32::from_bits(CHIP_COUNTDOWN_RATIO_BITS.load(Ordering::Relaxed)).clamp(0.0, 1.0)
}

pub fn set_chip_media_hint(hint: MediaChipHint) {
    if let Ok(mut guard) = CHIP_MEDIA_HINT.lock() {
        *guard = hint;
    }
}

pub fn chip_media_hint() -> MediaChipHint {
    CHIP_MEDIA_HINT
        .lock()
        .ok()
        .map(|g| g.clone())
        .unwrap_or_default()
}

pub fn set_chip_storage_ratios<S: std::hash::BuildHasher>(ratios: HashMap<String, f32, S>) {
    if let Ok(mut guard) = CHIP_STORAGE_RATIOS.lock() {
        *guard = ratios.into_iter().collect();
    }
}

pub fn chip_storage_ratio(letter: &str) -> Option<f32> {
    CHIP_STORAGE_RATIOS
        .lock()
        .ok()
        .and_then(|g| g.get(letter).copied())
}

/// Locale-aware percentage formatting (`"{0}%"` in English, `"%{0}"` in Turkish, etc.).
pub fn format_percent(n: u32) -> String {
    loc::t_fmt("OpacityPercent", &[&n.to_string()])
}

/// Compact unread-count label for email chips (`—` when unknown).
pub fn email_count_label(count: Option<u32>) -> String {
    count.map_or_else(|| "—".to_owned(), |n| n.to_string())
}

/// One AI quota row: `(label, ratio, accent, value_text)`.
pub type AiQuotaRow = (String, Option<f32>, Rgb, String);

/// Reserve 28 DIPs for the 22 DIP halo and retain eight DIPs of text padding.
pub fn chip_motif_fits(width: f32, content_end: f32, chrome: ChipChrome) -> bool {
    chrome != ChipChrome::Bare && width >= 120.0 && content_end + 36.0 <= width
}

/// Exact reference 1-to-1 dock widget specs ported from `Widgets/*.xaml` and `Widgets/*.cs`.
#[derive(Clone, Debug)]
pub enum WidgetChipSpec {
    /// Dynamic Island capsule of a productivity widget (World Clock, Sticky Notes,
    /// Clipboard History, Keep Awake).
    IslandProductivity(ProductivityChip),
    /// Clock chip with configurable date position and localized text.
    Clock {
        layout: opentaskbar_core::settings::ClockDateLayout,
        sky_time: crate::atmosphere::SkyTime,
        time: String,
        date: String,
        weekday: String,
    },
    /// Offline World Clock atmospheric chip: sun/moon glyph + 3-letter city code + live time.
    WorldClock {
        code: String,
        city: String,
        time: String,
        utc_offset: String,
        is_night: bool,
        hour_bucket: u8,
    },
    /// Keep Awake espresso chip: cup glyph + quiet label while Off, or the minute-granular
    /// remaining time (`42m`, `1h 15m`, `∞`) while a session runs. No per-second fields,
    /// so the cached surface only changes when the visible minute or mood changes.
    Awake {
        mood: crate::atmosphere::CaffeineMood,
        label: String,
        remaining: Option<String>,
        keep_display: bool,
    },
    /// `WeatherWidget.cs`: `[Icon 20px] [18px Bold Temp] [Place / Condition] | [Today / High/Low]` or unavailable text
    Weather {
        sky_time: crate::atmosphere::SkyTime,
        available: bool,
        icon_only: bool,
        icon_color: Rgb,
        kind: opentaskbar_widgets::telemetry::WeatherKind,
        temp: String,
        place: String,
        condition: String,
        today_range: Option<String>,
    },
    /// ECB reference exchange rate with its quote pair and optional publication change.
    Currency {
        pair: String,
        rate: Option<String>,
        change: Option<String>,
        change_positive: bool,
        stale: bool,
        status: String,
    },
    /// Kraken Spot close from the latest committed candle.
    Crypto {
        icon: WidgetIcon,
        symbol: String,
        pair: String,
        price: Option<String>,
        change: Option<String>,
        period: String,
        change_positive: bool,
        stale: bool,
        status: String,
    },
    /// Market Data SmartMid price and its provider age.
    StockMarket {
        icon: WidgetIcon,
        symbol: String,
        price: Option<String>,
        change: Option<String>,
        change_positive: bool,
        freshness: Option<String>,
        stale: bool,
        status: String,
    },
    /// `PrayerWidget.cs`: atmospheric 6-period dock chip (leading crescent, next prayer
    /// name + local time, muted countdown) or the neutral unconfigured/fetching/failed
    /// state. `period` tints the dock chrome fill/border/motif; Dynamic Island chrome
    /// (`Bare`) never paints the atmosphere because the island sky sits behind the chip.
    Prayer {
        /// A valid pair is loaded and can serve the next event.
        available: bool,
        /// Active period whose palette tints the dock chip (independent of availability).
        period: Option<opentaskbar_widgets::telemetry::PrayerPeriod>,
        /// Localized name of the next prayer.
        next_name: String,
        /// Formatted local time of the next prayer.
        next_time: String,
        /// Countdown line ("in 42 min") while data is available.
        countdown: Option<String>,
        /// Configured city (shown on the second line when unavailable).
        city: String,
        /// Localized status line while unconfigured, fetching or failed.
        status: Option<String>,
    },
    /// Zero-API-key Markets (Crypto, FX & Gold) reactive atmospheric chip.
    Markets {
        available: bool,
        trend: opentaskbar_widgets::telemetry::MarketTrend,
        symbol: String,
        price: String,
        delta: String,
        status: Option<String>,
    },
    /// `DayProgressWidget.cs`: localized percentage and/or 10-segment progress bar
    DayProgress {
        ratio: f32,
        percent: String,
        unit: String,
        mode: opentaskbar_core::settings::PeriodProgressChipMode,
    },
    /// `TimedWidgetTile.xaml` & `FocusWidget.xaml`: `[Icon 16px] [13px Tabular Time] [26x26 Play/Pause]`
    Timed {
        is_focus: bool,
        running: bool,
        text: String,
    },
    /// Calm monochrome System Stats columns (`CPU | RAM | GPU | GPU °C`) with 2px bottom hairline bars.
    SystemStats { columns: Vec<SystemStatColumn> },
    /// Frameless live-updating dual-channel sparkline + tabular download/upload speed rows.
    NetSpeed {
        down: String,
        up: String,
        down_history: Vec<f32>,
        up_history: Vec<f32>,
        /// Graph-free compact view, independent of the density scale.
        compact: bool,
    },
    /// `BatteryWidget.cs`: full-card horizontal liquid fill gradient + shadowed white `%` + bolt
    BatteryLiquid {
        present: bool,
        percent: u32,
        charging: bool,
        wave_phase: f32,
    },
    /// `BluetoothBatteryWidget.cs`: horizontal connected device tiles (`device-kind icon + %`) or centered `—`
    Bluetooth {
        /// `(kind, percent, low_warning, full_charge)`
        devices: Vec<(
            opentaskbar_widgets::telemetry::BluetoothDeviceKind,
            u32,
            bool,
            bool,
        )>,
    },
    /// `StorageWidget.cs`: `"C: 213 / 476 GB | D: 1.2 / 1.8 TB"` (clean typographic, no bars)
    Storage { drives: Vec<(String, String)> },
    /// `MediaWidget.xaml`: `[29x29 tinted Art] [Title / Artist] [Prev | PlayPause | Next]`
    Media {
        title: String,
        artist: String,
        position_text: String,
        duration_text: String,
        progress: f32,
    },
    /// `AudioWidget.xaml`: `[Speaker 16px] [12.5px SemiBold 67%]` (scroll adjusts, click opens mixer)
    Audio { volume: u32, muted: bool },
    /// Monitorian-style brightness chip: `[Sun 15px] [12px SemiBold 75%]` or icon-only sun pill.
    Brightness {
        /// Primary/representative brightness `0..=100`, or `None` when no controllable monitor exists.
        percent: Option<u8>,
        /// Number of detected monitors (used by details/tooltip).
        monitor_count: u8,
        /// True when Link/Unison mode is active.
        linked: bool,
        /// Mirrors `BrightnessShowPercent` setting (`false` => centered sun icon only).
        show_percent: bool,
    },
    /// `QuickSettingsWidget.xaml`: 3 compact `27x27` toggle pills (`Wi-Fi`, `Bluetooth`, `Night Light/Focus`)
    QuickSettings { pills: [(String, bool); 3] },
    /// Screenshot widget: left-aligned crop icon + 3 compact mode triggers (`Region`, `Window`, `Full screen`).
    Screenshot {
        region_label: String,
        window_label: String,
        fullscreen_label: String,
    },
    /// Keyboard layout pill: left-aligned keyboard icon + code chip (`TR-Q`) + layout name (`Türkçe Q`).
    Keyboard { code: String, display_name: String },
    /// Email compact pill: Gmail/Outlook vector logo + account address + unread badge, or sign-in prompt.
    Email {
        provider: opentaskbar_widgets::telemetry::EmailProvider,
        address: String,
        unread_count: Option<u32>,
        signed_out: bool,
        sign_in_label: String,
        settings_label: String,
    },
    /// Todo compact pill: checkbox icon + active task title + remaining count chip (`3 kalan`).
    Todo {
        active_task: String,
        remaining_label: String,
        has_remaining: bool,
    },
    /// FileDrop compact pill: folder icon + file count (`3 dosya`) + muted monochrome type summary (`PDF · PNG · MD`).
    FileDrop {
        count_label: String,
        types_summary: String,
    },
    /// `AiUsageWidget.cs` dual-bar layout (Claude, Codex, single-row Cursor) with real `Brand.xaml` logo
    AiDual {
        provider_id: &'static str,
        brand_color: Option<Rgb>,
        /// `(short_label, used_01, bar_color, reset_text)`
        rows: Vec<AiQuotaRow>,
        /// Index of the 5-hour session row inside `rows`; the compact chip shows it.
        session_row: usize,
        /// Percent column drawn beside each bar.
        percent: opentaskbar_widgets::telemetry::AiPercentMode,
    },
    /// `AiUsageWidget.cs` triple-column OpenCode layout (`1h | 7d | 30d`)
    AiOpenCode {
        /// `(short_label, pct_text, used_01, bar_color, reset_text)`
        columns: Vec<(String, String, Option<f32>, Rgb, String)>,
    },
    /// `AiUsageWidget.cs` Copilot inline layout (`Logo + Copilot | Value/Meta + 31x4 mini bar`)
    AiCopilot {
        value_text: String,
        meta_text: String,
        used: Option<f32>,
        bar_color: Rgb,
    },
    /// `AiUsageWidget.cs` DeepSeek / OpenRouter tinted balance card (`29x29 circular tinted well + Name / 16px Balance`)
    AiBalance {
        credit_ratio: Option<f32>,
        provider_id: &'static str,
        name: &'static str,
        brand_color: Rgb,
        value_text: String,
    },
    /// Twitch Live: brand mark (violet while live, muted offline) + primary readout
    /// (single-channel viewers/followers or multi-channel live count).
    Twitch {
        live_count: u16,
        configured: bool,
        label: String,
        /// Live primary channel shown by the dock and island pills (avatar, name, viewers).
        live: Option<LiveChannelPill>,
    },
    /// Analytics widget chip (Plausible, DataFast, Dub):
    /// `[Brand Logo] | [Provider · Period / Count + Trend %]` (e.g. `8.2K +16%`)
    Analytics {
        provider_id: &'static str,
        brand_color: Rgb,
        label: String,
        value_text: String,
        trend_text: Option<String>,
        trend_positive: Option<bool>,
        /// Cached visits/clicks exist, so the brand header wash stays lit.
        active: bool,
    },
    /// Social audience counter chip (`YouTube` subscribers) with
    /// 24x24 `brand_paths` vector icon and compact count (e.g. `12.4K`).
    Social {
        widget_id: &'static str,
        brand_color: Rgb,
        label: String,
        value_text: String,
        configured: bool,
        /// Matched YouTube playback shown by the dock and island pills (progress + elapsed).
        playback: Option<VideoPlaybackPill>,
        /// A matched video can have artwork even without a seekable timeline.
        ambient: Option<LiveAmbient>,
    },
    /// Minimal social follower counter pill (Pack 8: Twitch, Kick, YouTube, Instagram, X).
    /// Supports both single-metric (`@handle · 48.2K`) and dual-metric (`@handle · 312 Following | 18.9K Followers`).
    SocialFollowers {
        widget_id: &'static str,
        platform: opentaskbar_widgets::telemetry::SocialFollowerPlatform,
        brand_color: Rgb,
        handle: String,
        primary_count: String,
        primary_label: String,
        secondary_count: Option<String>,
        secondary_label: Option<String>,
        configured: bool,
    },
    /// Kick: brand mark (neon/forest green while live, muted offline) + live viewers / followers / live count.
    Kick {
        live_count: u16,
        configured: bool,
        channel_count: u16,
        primary_viewers: u64,
        primary_followers: Option<u64>,
        /// Live primary channel shown by the dock and island pills (avatar, name, viewers).
        live: Option<LiveChannelPill>,
    },
    /// Clean borderless icon + two-line helper (Stacks, Groups)
    Simple {
        icon: WidgetIcon,
        icon_color: Rgb,
        top: String,
        bottom: String,
    },
    /// Centered icon-only action chip (Screenshot).
    Icon { icon: WidgetIcon, icon_color: Rgb },
    /// User-created widget: icon, value, label and an optional progress bar.
    Custom {
        label: String,
        value: String,
        ratio: Option<f32>,
        icon: WidgetIcon,
        color: Rgb,
        /// Detail rows supplied by the widget for the Dynamic Island panel.
        details: Vec<(String, String)>,
    },
    /// GitHub PR & Issues: `[PR icon + count] | [Issue icon + count]`, zero counts included.
    /// Wide chips also lead with the GitHub mark.
    GitHubPrIssues {
        prs: String,
        issues: String,
        available: bool,
        /// True when the issue count is unknown or stale and should render muted.
        issues_muted: bool,
    },
    /// GitHub Stars: `[Star icon] [1.2k / +14] [mini amber growth sparkline]`.
    GitHubStars {
        stars: String,
        delta: Option<String>,
        /// Normalized `0.0..=1.0` cumulative growth points for the mini sparkline.
        sparkline: Vec<f32>,
        available: bool,
    },
    /// Pure 3x10 activity heatmap grid (GitHub Activity greens / LeetCode warm ambers, no text).
    Heatmap {
        palette: opentaskbar_design::HeatmapPalette,
        /// 30 recent days (oldest to newest), intensity level `0..=4`.
        cells: [u8; 30],
        /// Fallback detail lines for Dynamic Island when expanded.
        summary_lines: Vec<(String, String)>,
    },
    /// Calendar & Next Meeting atmospheric chip.
    Calendar {
        available: bool,
        mood: opentaskbar_widgets::telemetry::CalendarMood,
        primary: String,
        secondary: String,
        has_meeting_link: bool,
    },
    /// Clean 48px-style Dynamic Island compact pill for Developer & Analytics widgets:
    /// left-aligned monochrome vector mark + pure tabular data, zero filler or chevrons.
    IslandDevPill {
        icon: IslandDevIcon,
        primary: String,
        secondary: Option<String>,
        secondary_icon: Option<IslandDevIcon>,
        secondary_positive: bool,
        primary_mono: bool,
        progress: Option<f32>,
        /// 30 recent days (oldest to newest) stacked column-major into 3 rows.
        heatmap_strip: Option<[u8; 30]>,
    },
}

pub const PILL_LOGO_X: f32 = 10.0;
pub const PILL_LOGO_SIZE: f32 = 16.0;
pub const PILL_AVATAR_SIZE: f32 = 22.0;
pub const PILL_NAME_MAX_W: f32 = 140.0;
pub const PILL_GAP: f32 = 8.0;
pub const PILL_RIGHT_PAD: f32 = 10.0;
pub const PILL_CHIP_H: f32 = 20.0;
pub const PILL_CHIP_PAD: f32 = 7.0;
pub const PILL_EYE_W: f32 = 12.0;
pub const PILL_BAR_W: f32 = 56.0;
pub const PILL_BAR_H: f32 = 4.0;

pub const fn pill_name_left() -> f32 {
    PILL_LOGO_X + PILL_LOGO_SIZE + PILL_GAP + PILL_AVATAR_SIZE + PILL_GAP
}

pub fn pill_chip_width(count_w: f32) -> f32 {
    PILL_CHIP_PAD + PILL_EYE_W + 4.0 + count_w + PILL_CHIP_PAD
}

impl WidgetChipSpec {
    pub fn atmosphere(&self) -> Option<crate::atmosphere::SurfaceAtmosphere> {
        use crate::atmosphere::{AnalyticsAtmosphereKind, SurfaceAtmosphere};
        match self {
            Self::Clock { sky_time, .. } => Some(SurfaceAtmosphere::Clock(*sky_time)),
            Self::WorldClock {
                is_night,
                hour_bucket,
                ..
            } => Some(SurfaceAtmosphere::WorldClock {
                active_is_night: *is_night,
                hour_bucket: *hour_bucket,
            }),
            Self::Awake { mood, .. } => Some(SurfaceAtmosphere::Caffeine(*mood)),
            Self::Weather {
                available: true,
                kind,
                sky_time,
                ..
            } => Some(SurfaceAtmosphere::Weather(*kind, *sky_time)),
            Self::Prayer {
                available: true,
                period,
                ..
            } => period.map(SurfaceAtmosphere::Prayer),
            Self::Twitch {
                configured: true,
                live_count,
                ..
            } => Some(SurfaceAtmosphere::LiveStream {
                live_count: *live_count,
            }),
            Self::Analytics {
                provider_id,
                active,
                ..
            } => AnalyticsAtmosphereKind::for_provider(provider_id, *active)
                .map(SurfaceAtmosphere::Analytics),
            Self::Markets {
                available: true,
                trend,
                ..
            } => Some(SurfaceAtmosphere::Market(*trend)),
            Self::Calendar {
                available: true,
                mood,
                ..
            } => Some(SurfaceAtmosphere::Calendar(*mood)),
            Self::Kick {
                configured: true,
                live_count,
                ..
            } => Some(SurfaceAtmosphere::KickLive {
                live_count: *live_count,
            }),
            _ => None,
        }
    }

    /// Both the dock and island consume the same selected channel or matched video.
    pub fn live_ambient(&self) -> Option<LiveAmbient> {
        match self {
            Self::Twitch {
                live: Some(pill), ..
            }
            | Self::Kick {
                live: Some(pill), ..
            } => Some(LiveAmbient {
                palette: pill.ambient,
                playing: true,
            }),
            Self::Social { ambient, .. } => *ambient,
            _ => None,
        }
    }

    pub fn write_dock_surface_key(
        &self,
        out: &mut String,
        (width, height): (f32, f32),
        is_dark: bool,
        (border_rgb, border_width): (Option<Rgb>, f32),
        interaction: WidgetInteraction,
        chrome: ChipChrome,
    ) {
        self.write_cache_key(out);
        if matches!(
            self,
            Self::Clock { .. }
                | Self::WorldClock { .. }
                | Self::Awake { .. }
                | Self::Weather { .. }
                | Self::Prayer { .. }
                | Self::Analytics { .. }
                | Self::Markets { .. }
                | Self::Calendar { .. }
                | Self::Kick { .. }
                | Self::Twitch { .. }
                | Self::Social { .. }
        ) && let Some(colors) = opentaskbar_platform::win32_helpers::forced_window_colors()
        {
            let _ = write!(out, "|hc={colors:?}");
        }
        let _ = write!(
            out,
            "|{width:.1}|{height:.1}|{is_dark}|{border_rgb:?}|{border_width}|{interaction:?}|{chrome:?}",
        );
    }

    /// Writes the spec and any side-channel chip visual hints into a reusable buffer so per-widget
    /// refresh invalidates cached surfaces without extra allocations.
    pub fn write_cache_key(&self, out: &mut String) {
        out.clear();
        let _ = write!(out, "{self:?}");
        match self {
            Self::Timed { is_focus, text, .. } => {
                if *is_focus {
                    let (is_break, ratio) = chip_focus_hint();
                    let _ = write!(out, "|fb={}:r={}", is_break, (ratio * 100.0).round() as u32);
                } else if !text.contains('.') {
                    let r = chip_countdown_ratio();
                    let _ = write!(out, "|cd={}", (r * 100.0).round() as u32);
                }
            }
            Self::Media {
                title,
                artist,
                position_text,
                duration_text,
                ..
            } => {
                // Rewrite key using quantized progress (0.5% steps = 1/200) so fractional
                // progress updates stay smooth without invalidating on sub-pixel float jitter.
                out.clear();
                let hint = chip_media_hint();
                let _ = write!(
                    out,
                    "Media|{title}|{artist}|{position_text}|{duration_text}|m={}:{}:{}:{:?}:{}:{}:{}:{:?}",
                    hint.playing,
                    (hint.progress.clamp(0.0, 1.0) * 200.0).round() as u32,
                    hint.has_media,
                    hint.timeline_status,
                    hint.artwork_revision,
                    hint.cover_path.as_deref().unwrap_or(""),
                    hint.adaptive_backdrop_active,
                    hint.ambient_accent,
                );
            }
            Self::Prayer { period, .. } => {
                // The period participates in the cache key even while the rest of the
                // spec is unchanged: dock atmosphere fills/borders/motifs follow it.
                let _ = write!(out, "|pp={period:?}");
            }
            Self::Storage { drives } => {
                for (letter, _) in drives {
                    let r =
                        chip_storage_ratio(letter).map_or(255u32, |v| (v * 100.0).round() as u32);
                    let _ = write!(out, "|sr={r}");
                }
            }
            Self::AiBalance { credit_ratio, .. } => {
                let r = credit_ratio.map_or(255u32, |v| (v * 100.0).round() as u32);
                let _ = write!(out, "|or={r}");
            }
            _ => {}
        }
    }

    /// Text payload for the Dynamic Island's 246 DIP expanded details panel
    /// (`GetDetails()` on each `TimedWidgetTile` / widget). Kept next to the
    /// chip renderer so the panel never shows data the chip itself could not have.
    pub fn details_lines(&self) -> Vec<(String, String)> {
        // All user-visible island detail labels/values go through `loc::t`.
        // New keys are listed in the localization handoff and added to all locale catalogs.
        let line = |key: &str, value: String| (loc::t(key), value);
        match self {
            Self::Clock {
                time,
                date,
                weekday,
                ..
            } => vec![
                line("WidgetDetailTime", time.clone()),
                line("WidgetDate", date.clone()),
                line("WidgetDetailDay", weekday.clone()),
            ],
            Self::WorldClock {
                city,
                time,
                utc_offset,
                ..
            } => vec![
                line("WidgetDetailPlace", city.clone()),
                line("WidgetDetailTime", time.clone()),
                ("UTC".to_owned(), utc_offset.clone()),
            ],
            Self::Awake {
                mood,
                remaining,
                keep_display,
                ..
            } => {
                let active = mood.is_active();
                vec![
                    line(
                        "AwakeSystemSleep",
                        loc::t(if active {
                            "AwakeSleepBlocked"
                        } else {
                            "AwakeSleepNormal"
                        }),
                    ),
                    line(
                        "AwakeDisplay",
                        loc::t(if active && *keep_display {
                            "AwakeDisplayKeptOn"
                        } else {
                            "AwakeDisplayMayDim"
                        }),
                    ),
                    line(
                        "AwakeRemaining",
                        remaining
                            .clone()
                            .unwrap_or_else(|| loc::t("AwakeRemainingOff")),
                    ),
                ]
            }
            Self::Weather {
                available,
                temp,
                place,
                condition,
                today_range,
                ..
            } => {
                let mut out = vec![
                    line("WidgetDetailTemperature", temp.clone()),
                    line("WidgetDetailPlace", place.clone()),
                    line("WidgetDetailCondition", condition.clone()),
                ];
                if let Some(range) = today_range {
                    out.push(line("WeatherToday", range.clone()));
                }
                if !available {
                    out.push(line("WidgetDetailStatus", loc::t("SystemDataUnavailable")));
                }
                out
            }
            Self::Currency {
                pair,
                rate,
                change,
                status,
                ..
            } => {
                let mut out = vec![line("CurrencyPair", pair.clone())];
                if let Some(rate) = rate {
                    out.push(line("CurrencyRate", rate.clone()));
                }
                if let Some(change) = change {
                    out.push(line("CurrencyChange", change.clone()));
                }
                out.push(line("WidgetDetailStatus", status.clone()));
                out
            }
            Self::Crypto {
                pair,
                price,
                change,
                period,
                status,
                ..
            } => {
                let mut out = vec![line("CryptoPair", pair.clone())];
                if let Some(price) = price {
                    out.push(line("CryptoPrice", price.clone()));
                }
                if let Some(change) = change {
                    out.push(line("CryptoChange", format!("{change} · {period}")));
                }
                out.push(line("WidgetDetailStatus", status.clone()));
                out
            }
            Self::StockMarket {
                symbol,
                price,
                change,
                freshness,
                status,
                ..
            } => {
                let mut out = vec![line("StockMarketTicker", symbol.clone())];
                if let Some(price) = price {
                    out.push(line("StockMarketSmartMid", price.clone()));
                }
                if let Some(change) = change {
                    out.push(line("CurrencyChange", change.clone()));
                }
                if let Some(freshness) = freshness {
                    out.push(line("CryptoAsOf", freshness.clone()));
                }
                out.push(line("WidgetDetailStatus", status.clone()));
                out
            }
            Self::Prayer {
                available,
                period,
                next_name,
                next_time,
                countdown,
                city,
                status,
            } => {
                let mut out = Vec::new();
                if let Some(period) = period {
                    out.push(line("PrayerA11yCurrent", period.localized()));
                }
                if *available {
                    out.push((
                        loc::t("PrayerA11yNext").clone(),
                        format!("{next_name} · {next_time}"),
                    ));
                    if let Some(countdown) = countdown {
                        out.push((loc::t("PrayerRemaining").clone(), countdown.clone()));
                    }
                    if !city.is_empty() {
                        out.push((loc::t("WidgetDetailPlace").clone(), city.clone()));
                    }
                } else if let Some(status) = status {
                    out.push((loc::t("WidgetDetailStatus").clone(), status.clone()));
                }
                out
            }
            Self::DayProgress { percent, unit, .. } => vec![
                line("WidgetDetailElapsed", percent.clone()),
                line("WidgetDetailUnit", unit.clone()),
            ],
            Self::Timed { text, running, .. } => vec![
                line("WidgetDetailTime", text.clone()),
                line(
                    "WidgetDetailState",
                    if *running {
                        loc::t("WidgetDetailRunning")
                    } else {
                        loc::t("WidgetDetailPaused")
                    },
                ),
            ],
            Self::SystemStats { columns } => columns
                .iter()
                .map(|c| line(&c.label, c.value_text.clone()))
                .collect(),
            Self::NetSpeed { down, up, .. } => vec![
                line("NetworkDownload", down.clone()),
                line("NetworkUpload", up.clone()),
            ],
            Self::BatteryLiquid {
                present,
                percent,
                charging,
                ..
            } => vec![
                line("WidgetDetailCharge", format_percent(*percent)),
                line("WidgetDetailState", {
                    if !*present {
                        loc::t("WidgetDetailNoBattery")
                    } else if *charging {
                        loc::t("Charging")
                    } else {
                        loc::t("WidgetDetailOnBattery")
                    }
                }),
            ],
            Self::Bluetooth { devices } => devices
                .iter()
                .map(|(kind, percent, _, _)| {
                    line(
                        "WidgetDetailDevice",
                        format!(
                            "{} {}",
                            opentaskbar_widgets::telemetry::bluetooth_kind_label(*kind),
                            format_percent(*percent)
                        ),
                    )
                })
                .collect(),
            Self::Storage { drives } => drives
                .iter()
                .map(|(name, usage)| line(name, usage.clone()))
                .collect(),
            Self::Media {
                title,
                artist,
                position_text,
                duration_text,
                ..
            } => vec![
                line("WidgetDetailTitle", title.clone()),
                line("WidgetDetailArtist", artist.clone()),
                line(
                    "WidgetDetailElapsed",
                    format!("{position_text} / {duration_text}"),
                ),
            ],
            Self::Audio { volume, muted } => vec![
                line("Volume", format_percent(*volume)),
                line(
                    "WidgetDetailState",
                    if *muted {
                        loc::t("WidgetDetailMuted")
                    } else {
                        loc::t("WidgetDetailOn")
                    },
                ),
            ],
            Self::Brightness {
                percent,
                monitor_count,
                linked,
                ..
            } => {
                let mut out = vec![line(
                    "QuickBrightness",
                    percent.map_or_else(|| "—".to_owned(), |p| format_percent(u32::from(p))),
                )];
                if *monitor_count > 1 {
                    let count_str =
                        loc::t_fmt("BrightnessDisplayCount", &[&monitor_count.to_string()]);
                    let value = if *linked {
                        format!("{count_str} · {}", loc::t("BrightnessLinked"))
                    } else {
                        count_str
                    };
                    out.push(line("WidgetDetailStatus", value));
                }
                out
            }
            Self::QuickSettings { pills } => {
                const KEYS: [&str; 3] = ["WiFi", "Bluetooth", "NightLight"];
                pills
                    .iter()
                    .enumerate()
                    .map(|(i, (_, on))| {
                        line(
                            KEYS.get(i).copied().unwrap_or("WidgetQuickSettings"),
                            if *on {
                                loc::t("WidgetDetailOn")
                            } else {
                                loc::t("WidgetDetailOff")
                            },
                        )
                    })
                    .collect()
            }
            Self::Screenshot {
                region_label,
                window_label,
                fullscreen_label,
            } => vec![line(
                "WidgetScreenshot",
                format!("{region_label} · {window_label} · {fullscreen_label}"),
            )],
            Self::Keyboard { code, display_name } => {
                vec![line(
                    "WidgetKeyboardLayout",
                    format!("{code} · {display_name}"),
                )]
            }
            Self::Email {
                address,
                unread_count,
                signed_out,
                sign_in_label,
                ..
            } => {
                if *signed_out {
                    vec![line("WidgetEmail", sign_in_label.clone())]
                } else {
                    vec![line(
                        "WidgetEmail",
                        format!("{address} · {}", email_count_label(*unread_count)),
                    )]
                }
            }
            Self::Todo {
                active_task,
                remaining_label,
                has_remaining,
            } => vec![line(
                "WidgetTodo",
                if *has_remaining {
                    format!("{active_task} · {remaining_label}")
                } else {
                    active_task.clone()
                },
            )],
            Self::FileDrop {
                count_label,
                types_summary,
            } => {
                let value = if types_summary.is_empty() {
                    count_label.clone()
                } else {
                    format!("{count_label} · {types_summary}")
                };
                vec![line("WidgetFileDrop", value)]
            }
            Self::AiDual { rows, .. } => rows
                .iter()
                .map(|(name, used, _, reset)| {
                    let pct = used.map_or_else(
                        || opentaskbar_core::i18n::t("SystemDataUnavailable"),
                        |value| {
                            format_percent(
                                (opentaskbar_design::remaining_quota_ratio(value) * 100.0).round()
                                    as u32,
                            )
                        },
                    );
                    line(name, format!("{pct} · {reset}"))
                })
                .collect(),
            Self::AiOpenCode { columns } => columns
                .iter()
                .map(|(name, pct, _, _, reset)| line(name, format!("{pct} · {reset}")))
                .collect(),
            Self::AiCopilot {
                value_text,
                meta_text,
                ..
            } => vec![
                line("AiUsageBalance", value_text.clone()),
                line("WidgetDetailWindow", meta_text.clone()),
            ],
            Self::AiBalance {
                name, value_text, ..
            } => vec![line(name, value_text.clone())],
            Self::Twitch {
                live_count,
                configured,
                label,
                ..
            } => {
                let status = if !*configured {
                    loc::t("TwitchUnconfigured")
                } else if *live_count > 0 {
                    loc::t_fmt("TwitchLiveNow", &[&live_count.to_string()])
                } else {
                    loc::t("TwitchAllOffline")
                };
                if *configured && !label.is_empty() && label != "0" && label != "—" {
                    vec![(loc::t("WidgetTwitch"), format!("{status} · {label}"))]
                } else {
                    vec![(loc::t("WidgetTwitch"), status)]
                }
            }
            Self::Analytics {
                label,
                value_text,
                trend_text,
                ..
            } => {
                let mut out = vec![line("WidgetDetailInfo", format!("{label} · {value_text}"))];
                if let Some(trend) = trend_text {
                    out.push(line("AnalyticsTrend", trend.clone()));
                }
                out
            }
            Self::Social {
                label, value_text, ..
            } => vec![
                line("SocialSubscribers", value_text.clone()),
                line("WidgetDetailInfo", label.clone()),
            ],
            Self::SocialFollowers {
                handle,
                primary_count,
                primary_label,
                secondary_count,
                secondary_label,
                ..
            } => {
                let mut out = vec![(primary_label.clone(), primary_count.clone())];
                if let (Some(lbl), Some(val)) = (secondary_label, secondary_count) {
                    out.push((lbl.clone(), val.clone()));
                }
                if !handle.is_empty() {
                    out.push(line("WidgetDetailInfo", handle.clone()));
                }
                out
            }
            Self::Kick {
                live_count,
                configured,
                channel_count,
                primary_viewers,
                primary_followers,
                ..
            } => {
                let status = if !*configured {
                    loc::t("KickUnconfigured")
                } else if *live_count > 0 {
                    if *channel_count == 1 {
                        format!(
                            "{} · {}",
                            loc::t_fmt("KickLiveNow", &["1"]),
                            opentaskbar_widgets::telemetry::format_kick_count(*primary_viewers)
                        )
                    } else {
                        loc::t_fmt("KickLiveNow", &[&live_count.to_string()])
                    }
                } else if *channel_count == 1
                    && let Some(followers) = *primary_followers
                {
                    loc::t_fmt(
                        "KickFollowers",
                        &[&opentaskbar_widgets::telemetry::format_kick_count(
                            followers,
                        )],
                    )
                } else {
                    loc::t("KickAllOffline")
                };
                vec![(loc::t("WidgetKick"), status)]
            }
            Self::Simple { top, bottom, .. } => vec![
                line("WidgetDetailInfo", top.clone()),
                line("WidgetDetailDetail", bottom.clone()),
            ],
            Self::Icon { .. } | Self::IslandProductivity(_) => Vec::new(),
            Self::Markets {
                available,
                symbol,
                price,
                delta,
                status,
                ..
            } => {
                if *available {
                    vec![
                        (symbol.clone(), price.clone()),
                        (loc::t("WidgetDetailStatus"), delta.clone()),
                    ]
                } else {
                    vec![(
                        loc::t("WidgetDetailStatus"),
                        status
                            .clone()
                            .unwrap_or_else(|| loc::t("SystemDataUnavailable")),
                    )]
                }
            }
            Self::Custom {
                label,
                value,
                details,
                ..
            } => {
                if details.is_empty() {
                    vec![
                        line("WidgetDetailInfo", value.clone()),
                        line("WidgetDetailDetail", label.clone()),
                    ]
                } else {
                    details.clone()
                }
            }
            Self::GitHubPrIssues { prs, issues, .. } => vec![
                line("DeveloperOpenPulls", prs.clone()),
                line("DeveloperOpenIssues", issues.clone()),
            ],
            Self::GitHubStars { stars, delta, .. } => {
                let mut out = vec![line("DeveloperStars", stars.clone())];
                if let Some(delta) = delta {
                    out.push(line("DeveloperMonth", delta.clone()));
                }
                out
            }
            Self::Heatmap { summary_lines, .. } => summary_lines.clone(),
            Self::Calendar {
                primary, secondary, ..
            } => {
                let mut rows = vec![line("WidgetCalendar", primary.clone())];
                if !secondary.is_empty() {
                    rows.push(line("WidgetDetailDetail", secondary.clone()));
                }
                rows
            }
            Self::IslandDevPill {
                primary, secondary, ..
            } => {
                let mut rows = vec![line("WidgetCategoryDeveloper", primary.clone())];
                if let Some(sec) = secondary.as_ref().filter(|s| !s.is_empty()) {
                    rows.push(line("WidgetDetailDetail", sec.clone()));
                }
                rows
            }
        }
    }
}

impl WidgetChipSpec {
    /// Share pill geometry across the dock, island and settings preview. Only
    /// text measurement differs between DirectWrite and GPUI.
    pub fn live_pill_width_with(
        &self,
        measure: impl Fn(&str, f32, f32) -> Option<f32>,
    ) -> Option<f32> {
        match self {
            Self::Twitch {
                live: Some(pill), ..
            }
            | Self::Kick {
                live: Some(pill), ..
            } => {
                let name_w = measure(&pill.channel, 13.0, PILL_NAME_MAX_W)?;
                let count_w = measure(&pill.viewers, 11.5, 80.0)?;
                Some(
                    pill_name_left()
                        + name_w
                        + PILL_GAP
                        + pill_chip_width(count_w)
                        + PILL_RIGHT_PAD,
                )
            }
            Self::Social {
                label,
                playback,
                ambient: Some(_),
                ..
            } => {
                let name_w = measure(label, 13.0, PILL_NAME_MAX_W)?;
                let time_w = match playback {
                    Some(p) => measure(&p.elapsed, 11.5, 80.0)?,
                    None => 0.0,
                };
                Some(
                    PILL_LOGO_X
                        + PILL_LOGO_SIZE
                        + PILL_GAP
                        + name_w
                        + PILL_GAP
                        + PILL_BAR_W
                        + PILL_GAP
                        + time_w
                        + PILL_RIGHT_PAD,
                )
            }
            _ => None,
        }
    }
}

impl ProductivityChip {
    /// Primary and secondary text for surfaces without a dedicated capsule.
    pub fn summary(&self) -> (String, String) {
        match self {
            Self::FlipClock {
                hours,
                minutes,
                tooltip,
            } => (format!("{hours}:{minutes}"), tooltip.clone()),
            Self::Notes { latest, count } => (latest.clone(), count.to_string()),
            Self::Clipboard { latest } => (latest.clone(), String::new()),
            Self::Awake { countdown, .. } => (countdown.clone(), String::new()),
        }
    }

    /// Hover tooltip of the capsule, when it hides information.
    pub fn tooltip(&self) -> Option<&str> {
        match self {
            Self::FlipClock { tooltip, .. } => Some(tooltip),
            _ => None,
        }
    }
}

/// Quick Settings chip has six hover/click zones: Wi-Fi toggle, Wi-Fi picker,
/// Bluetooth toggle, Bluetooth picker, Night light, and the full-flyout chevron.
pub const QUICK_SETTINGS_ZONES: u8 = 6;

pub struct QuickSettingsLayout {
    pub scale: f32,
    pub zones: [(f32, f32); QUICK_SETTINGS_ZONES as usize],
}

pub fn quick_settings_layout(width: f32) -> QuickSettingsLayout {
    let width = if width.is_finite() && width > 1.0 {
        width
    } else {
        1.0
    };
    let gap = 10.0;
    let pad = 8.0;
    let icon = 32.0;
    let chevron = 18.0;
    let circle = 30.0;
    let content = (icon + chevron) * 2.0 + gap * 3.0 + circle * 2.0;
    let scale = (width / (content + pad * 2.0)).min(1.0);
    let start = (width - content * scale) * 0.5;
    let mut x = start;
    let zones = [
        (icon, 0.0),
        (chevron, gap),
        (icon, 0.0),
        (chevron, gap),
        (circle, gap),
        (circle, 0.0),
    ]
    .map(|(size, trailing_gap)| {
        let left = x;
        let right = left + size * scale;
        x = right + trailing_gap * scale;
        (left, right)
    });
    QuickSettingsLayout { scale, zones }
}

pub fn quick_settings_zone(rel_x: f32, width: f32) -> u8 {
    let x = if rel_x.is_finite() {
        rel_x.max(0.0)
    } else {
        0.0
    };
    quick_settings_layout(width)
        .zones
        .iter()
        .position(|&(_, right)| x < right)
        .map_or(QUICK_SETTINGS_ZONES - 1, |i| i as u8)
}

/// Resolves chip selection fill and stroke from the active semantic palette so custom theme
/// packs drive selected chip states consistently across renderers.
/// Extra chip width for the optional `AiDual` percent column. It fits `%100` in the
/// column's `scaled_size(10)` text, so it grows with the user's font size instead of
/// trimming the value to `%1…`.
pub fn ai_dual_percent_dips() -> f32 {
    opentaskbar_design::fonts::scaled_size(28.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellButton {
    Start,
    Search,
    TaskView,
}

impl ShellButton {
    pub const ALL: [Self; 3] = [Self::Start, Self::Search, Self::TaskView];

    pub fn label(self) -> String {
        match self {
            Self::Start => loc::t("Start"),
            Self::Search => loc::t("SearchApps"),
            Self::TaskView => loc::t("DesktopTaskView"),
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Start => 0,
            Self::Search => 1,
            Self::TaskView => 2,
        }
    }
}

/// The user's colour for a Start, Search or Task View icon. `None` (unset or
/// unreadable) follows the theme.
pub fn shell_button_color(
    settings: &DockSettings,
    kind: ShellButton,
) -> Option<opentaskbar_design::tokens::Rgba> {
    let value = match kind {
        ShellButton::Start => &settings.start_button_color,
        ShellButton::Search => &settings.search_button_color,
        ShellButton::TaskView => &settings.task_view_button_color,
    };
    value
        .as_deref()
        .and_then(opentaskbar_design::brush::parse_hex)
}

/// Additional chip data normally supplied by the dock's live caches.
pub enum ChipPaintData {
    Live,
    Media(MediaChipHint),
    Storage(HashMap<String, f32>),
}
