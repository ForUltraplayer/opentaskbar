//! Shared widget-chip model types: the exact per-widget chip specs, icon
//! payloads, and telemetry column readouts rendered by both the dock chips
//! and the Dynamic Island productivity capsule.
//!
//! Extracted from the dock's DComp model so the widgets layer can build chip
//! specs without depending on dock internals. The type re-exports in
//! `dock::dcomp` keep every existing path resolving.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{DockSettings, QuickSettingsGroup, QuickSettingsOrder};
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
    pub label: &'static str,
    pub value_text: String,
    pub ratio: f32,
    pub bar_color: Rgb,
    pub warm_text: bool,
}

/// Rich per-drive readout used by opt-in `StorageAppearance` styles.
#[derive(Clone, Debug, PartialEq)]
pub struct StorageChipEntry {
    /// Drive badge label (e.g. `"C:"`).
    pub letter: String,
    /// Full metric text for single-drive / roomy layouts (e.g. `"118 GB free"`).
    pub metric_text: String,
    /// Compact metric text for multi-drive or mini previews (e.g. `"118 GB"`).
    pub compact_text: String,
    /// Capacity pair text for `SplitRatio` (e.g. `"118 / 476 GB"`).
    pub pair_text: String,
    /// Used space ratio `0.0..=1.0`.
    pub used_ratio: f32,
    /// True when this drive is the user's focused drive (or all drives are active).
    pub focused: bool,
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
    Clipboard { count: Option<usize> },
    /// Cup icon, countdown/label and session mood (`Off` shows the toggle switch;
    /// active moods show only the icon and remaining duration or `∞`).
    Awake {
        countdown: String,
        mood: crate::atmosphere::CaffeineMood,
    },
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
    Twitch,
    Kick,
    YouTube,
    Instagram,
    X,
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
#[allow(clippy::struct_excessive_bools)]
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
    /// Opt-in accent of the progress track, taken from the cover art.
    pub progress_accent: Option<Rgb>,
    /// Visual style selected for the Media taskbar chip (`Original` by default).
    pub style: opentaskbar_core::settings::MediaChipStyle,
    /// Title width preset for text-bearing styles.
    pub title_width: opentaskbar_core::settings::MediaTitleWidth,
    /// Whether adaptive album-art tinting is enabled for static surface washes.
    pub adaptive_bg_enabled: bool,
    /// Normalized color intensity (`0..=100`) used by static surface washes.
    pub color_intensity: u32,
}

pub static CHIP_FOCUS_IS_BREAK: AtomicBool = AtomicBool::new(false);
pub static CHIP_FOCUS_RATIO_BITS: AtomicU32 = AtomicU32::new(0);
pub static CHIP_COUNTDOWN_RATIO_BITS: AtomicU32 = AtomicU32::new(0);

// The media and storage hints are side channels from building a chip spec to
// painting it, and both happen on the same dock UI thread. Per-thread state
// keeps docks (and tests) from overwriting each other's hints and needs no
// lock on the render path.
thread_local! {
    pub static CHIP_MEDIA_HINT: RefCell<MediaChipHint> = RefCell::new(MediaChipHint::default());
    pub static CHIP_STORAGE_RATIOS: RefCell<HashMap<String, f32>> = RefCell::new(HashMap::new());
}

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
    CHIP_MEDIA_HINT.with_borrow_mut(|guard| *guard = hint);
}

pub fn chip_media_hint() -> MediaChipHint {
    CHIP_MEDIA_HINT.with_borrow(Clone::clone)
}

pub fn set_chip_storage_ratios<S: std::hash::BuildHasher>(ratios: HashMap<String, f32, S>) {
    CHIP_STORAGE_RATIOS.with_borrow_mut(|guard| *guard = ratios.into_iter().collect());
}

pub fn chip_storage_ratio(letter: &str) -> Option<f32> {
    CHIP_STORAGE_RATIOS.with_borrow(|guard| guard.get(letter).copied())
}

/// Locale-aware percentage formatting (`"{0}%"` in English, `"%{0}"` in Turkish, etc.).
pub fn format_percent(n: u32) -> String {
    loc::t(loc::Key::Percent.arg(&n.to_string()))
}

/// Compact unread-count label for email chips (`–` when unknown).
pub fn email_count_label(count: Option<u32>) -> String {
    count.map_or_else(|| "–".to_owned(), |n| n.to_string())
}

/// One AI quota row: `(label, ratio, accent, value_text)`.
pub type AiQuotaRow = (String, Option<f32>, Rgb, String);

/// Reserve 28 DIPs for the 22 DIP halo and retain eight DIPs of text padding.
pub fn chip_motif_fits(width: f32, content_end: f32, chrome: ChipChrome) -> bool {
    chrome != ChipChrome::Bare && width >= 120.0 && content_end + 36.0 <= width
}

/// One app icon slot inside [`WidgetChipSpec::ScreenTime`]: executable key,
/// localized/resolved display name, tracked seconds today, and optional cached BGRA32 icon bitmap.
#[derive(Clone)]
pub struct ScreenTimeChipApp {
    pub exe_key: String,
    pub display_name: String,
    pub seconds: u64,
    pub icon: Option<(u32, u32, Arc<[u8]>)>,
}

impl std::fmt::Debug for ScreenTimeChipApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScreenTimeChipApp")
            .field("exe_key", &self.exe_key)
            .field("display_name", &self.display_name)
            .field("seconds", &self.seconds)
            .field("icon_dims", &self.icon.as_ref().map(|i| (i.0, i.1)))
            .finish()
    }
}

/// Visual power mode level for the dock pill gauge icon and transitions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PowerModeChipLevel {
    Efficiency,
    #[default]
    Balanced,
    Performance,
}

impl PowerModeChipLevel {
    /// Normalized gauge position in `[0.0, 1.0]`.
    #[must_use]
    pub const fn gauge_ratio(self) -> f32 {
        match self {
            Self::Efficiency => 0.14,
            Self::Balanced => 0.50,
            Self::Performance => 0.88,
        }
    }

    /// 1-based tier index (`1` = Efficiency, `2` = Balanced, `3` = Performance).
    #[must_use]
    pub const fn tier(self) -> u8 {
        match self {
            Self::Efficiency => 1,
            Self::Balanced => 2,
            Self::Performance => 3,
        }
    }

    /// Fill proportion for capsule appearance (`34%` / `67%` / `100%`).
    #[must_use]
    pub const fn fill_ratio(self) -> f32 {
        match self {
            Self::Efficiency => 0.34,
            Self::Balanced => 0.67,
            Self::Performance => 1.0,
        }
    }
}

/// Exact reference 1-to-1 dock widget specs ported from `Widgets/*.xaml` and `Widgets/*.cs`.
#[derive(Clone, Debug)]
pub enum WidgetChipSpec {
    /// Local Screen Time pill with 7 selectable visual layouts (`AppStack` default).
    ScreenTime {
        style: opentaskbar_core::settings::ScreenTimeChipStyle,
        total: Arc<str>,
        secondary: Arc<str>,
        /// Unclamped goal progress in thousandths (`1000` = 100%, `> 1000` = goal exceeded).
        goal_ratio_permille: u32,
        paused: bool,
        top_apps: Arc<[ScreenTimeChipApp]>,
        revision: u64,
    },
    /// Dynamic Island capsule of a productivity widget (World Clock, Sticky Notes,
    /// Clipboard History, Keep Awake).
    IslandProductivity(ProductivityChip),
    /// Clock chip with configurable date position, opt-in appearance, and localized text.
    Clock {
        layout: opentaskbar_core::settings::ClockDateLayout,
        appearance: opentaskbar_core::settings::ClockAppearance,
        sky_time: crate::atmosphere::SkyTime,
        time: String,
        date: String,
        weekday: String,
        hour: u8,
        minute: u8,
        second: Option<u8>,
        day: u8,
        month_short: String,
        weekday_full: String,
        year: i32,
        tz_label: String,
        numeric_date: bool,
        font: Option<String>,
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
        label: &'static str,
        remaining: Option<String>,
        keep_display: bool,
    },
    /// Power mode pill: configurable appearance, active mode, label, and power source.
    PowerMode {
        mode: PowerModeChipLevel,
        appearance: opentaskbar_core::settings::PowerModeAppearance,
        color_emphasis: bool,
        label: std::sync::Arc<str>,
        source_label: std::sync::Arc<str>,
        available: bool,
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
        /// Present only for opt-in redesigned appearances; `None` keeps the original chip intact.
        style: Option<Box<crate::weather_style::WeatherChipStyleData>>,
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
    /// Calm monochrome System Stats columns (`CPU | RAM | GPU | GPU °C`) with 2px bottom hairline bars,
    /// plus six opt-in visual appearances.
    SystemStats {
        columns: Vec<SystemStatColumn>,
        appearance: opentaskbar_core::settings::SystemStatsAppearance,
        alert_colors: bool,
        /// Optional formatted GPU temperature chip text (e.g. `"62°C"`), used by opt-in styles.
        temp_text: Option<String>,
        /// Thermal band (`0` normal, `1` warning, `2` danger) for opt-in styles.
        temp_alert: u8,
        /// Recent normalized `[0.0..=1.0]` samples per utilization meter (populated only for `Sparklines`).
        histories: Vec<Vec<f32>>,
    },
    /// Network speed chip with 6 selectable visual appearances.
    NetSpeed {
        down: String,
        up: String,
        down_history: Vec<f32>,
        up_history: Vec<f32>,
        /// Graph-free compact view, independent of the density scale.
        compact: bool,
        /// Selected visual appearance (stacked, horizontal, direction bars, compact columns, filled capsule, single focus).
        appearance: opentaskbar_core::settings::NetSpeedAppearance,
        /// Whether to render the leading connection icon.
        show_icon: bool,
        /// Relative download activity ratio (`0.0..=1.0`) derived from existing history.
        down_ratio: f32,
        /// Relative upload activity ratio (`0.0..=1.0`) derived from existing history.
        up_ratio: f32,
        /// True when download speed is greater than or equal to upload speed.
        down_dominant: bool,
    },
    /// `BatteryWidget.cs`: full-card horizontal liquid fill gradient + shadowed white `%` + bolt
    BatteryLiquid {
        present: bool,
        percent: u32,
        charging: bool,
        wave_phase: f32,
    },
    /// Wireless & Bluetooth Batteries chip across all 6 appearances and 4 taskbar sizes.
    Bluetooth {
        appearance: opentaskbar_core::settings::WirelessBatteryAppearance,
        tier: WirelessBatterySizeTier,
        devices: Vec<BluetoothChipDevice>,
    },
    /// `StorageWidget.cs`: `"C: 213 / 476 GB | D: 1.2 / 1.8 TB"`, plus six opt-in visual appearances.
    Storage {
        drives: Vec<(String, String)>,
        appearance: opentaskbar_core::settings::StorageAppearance,
        /// Rich per-drive entries for opt-in styles (empty for `Original`).
        entries: Vec<StorageChipEntry>,
        /// All fixed drives for `MultiStrip` so unselected drives remain visible alongside focus.
        all_entries: Vec<StorageChipEntry>,
        alert_colors: bool,
        show_all_drives: bool,
    },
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
    QuickSettings {
        pills: [(String, bool); 3],
        /// Button groups from left to right.
        order: QuickSettingsOrder,
    },
    /// Screenshot widget: left-aligned crop icon + 3 compact mode triggers (`Region`, `Window`, `Full screen`).
    Screenshot {
        region_label: &'static str,
        window_label: &'static str,
        fullscreen_label: &'static str,
    },
    /// Keyboard layout pill: left-aligned keyboard icon + code chip (`TR-Q`) + layout name (`Türkçe Q`).
    Keyboard { code: String, display_name: String },
    /// Email compact pill: Gmail/Outlook vector logo + account address + unread badge, or sign-in prompt.
    Email {
        provider: opentaskbar_widgets::telemetry::EmailProvider,
        address: String,
        unread_count: Option<u32>,
        signed_out: bool,
        sign_in_label: &'static str,
        settings_label: &'static str,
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
    /// Opt-in look of a dock chip. `base` is the unchanged spec of the widget, so the
    /// Dynamic Island, tooltips and vertical docks keep their existing path.
    Styled {
        base: Box<Self>,
        look: opentaskbar_core::settings::ChipLook,
        data: crate::chip_look::ChipLookData,
    },
    /// Opt-in appearance of an AI usage chip. `base` is the unchanged spec of the
    /// provider, so island details and every default chip keep their existing path.
    AiStyled {
        base: Box<Self>,
        appearance: opentaskbar_core::settings::AiChipAppearance,
        show_reset: bool,
    },
    /// `AiUsageWidget.cs` OpenCode layout with 6 configurable appearances.
    AiOpenCode {
        /// `(short_label, pct_text, used_01, bar_color, reset_text)`
        columns: Vec<(String, String, Option<f32>, Rgb, String)>,
        appearance: opentaskbar_core::settings::OpenCodeAppearance,
        warning_threshold: u8,
        show_reset: bool,
        compact: bool,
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
        primary_viewers: Option<u64>,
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

/// Marks a surface key with the high contrast pair it was painted in.
pub fn write_system_colors_key(out: &mut String, colors: Option<(Rgb, Rgb)>) {
    if let Some(colors) = colors {
        let _ = write!(out, "|hc={colors:?}");
    }
}

impl WidgetChipSpec {
    pub fn atmosphere(&self) -> Option<crate::atmosphere::SurfaceAtmosphere> {
        use crate::atmosphere::SurfaceAtmosphere;
        match self {
            Self::Twitch {
                configured: true,
                live_count,
                ..
            } => Some(SurfaceAtmosphere::LiveStream {
                live_count: *live_count,
            }),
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

    /// Live ambience of a dock chip. A vertical cell ignores the chip look, so a styled
    /// channel keeps the ambience of its original chip there.
    #[must_use]
    pub fn dock_live_ambient(&self, vertical: bool) -> Option<LiveAmbient> {
        if vertical { self.unstyled() } else { self }.live_ambient()
    }

    /// The chip without the detail columns an expansion adds after it.
    #[must_use]
    pub fn body(&self) -> &Self {
        match self {
            Self::Styled {
                base,
                data: crate::chip_look::ChipLookData::Extended(_),
                ..
            } => base,
            _ => self,
        }
    }

    /// Details and buttons after the body, if there are any.
    #[must_use]
    pub fn tail(&self) -> Option<&crate::chip_look::ChipTail> {
        match self {
            Self::Styled {
                data: crate::chip_look::ChipLookData::Extended(tail),
                ..
            } => Some(tail),
            _ => None,
        }
    }

    /// Puts the Quick Settings buttons in the user's order, whatever look the chip has.
    pub fn order_buttons(&mut self, groups: QuickSettingsOrder) {
        match self {
            Self::QuickSettings { order, .. } => *order = groups,
            Self::Styled { base, data, .. } => {
                if let crate::chip_look::ChipLookData::Controls { order, .. } = data {
                    *order = groups;
                }
                base.order_buttons(groups);
            }
            _ => {}
        }
    }

    /// Room the detail columns take after the body; 0 for a chip that is not extended.
    #[must_use]
    pub fn extension_width_with(
        &self,
        measure: &dyn Fn(&str, f32, bool, bool) -> Option<f32>,
    ) -> f32 {
        let Self::Styled {
            look,
            data: data @ crate::chip_look::ChipLookData::Extended(_),
            ..
        } = self
        else {
            return 0.0;
        };
        let measure =
            |text: &str, size: f32, bold: bool| measure(text, size, bold, false).unwrap_or(0.0);
        crate::chip_look::layout(data, *look, None, &measure).width
    }

    /// Data of the widget without its opt-in dock look.
    #[must_use]
    pub fn unstyled(&self) -> &Self {
        match self {
            Self::Styled { base, .. } | Self::AiStyled { base, .. } => base.unstyled(),
            _ => self,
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
        if self.can_follow_system_colors() {
            write_system_colors_key(
                out,
                opentaskbar_platform::win32_helpers::forced_window_colors(),
            );
        }
        let _ = write!(
            out,
            "|{width:.1}|{height:.1}|{is_dark}|{border_rgb:?}|{border_width}|{interaction:?}|{chrome:?}",
        );
    }

    /// Whether some look of this chip paints the high contrast pair, so its surface key
    /// has to carry it. Other chips skip the system query.
    #[must_use]
    pub const fn can_follow_system_colors(&self) -> bool {
        matches!(
            self,
            Self::Clock { .. }
                | Self::WorldClock { .. }
                | Self::Awake { .. }
                | Self::Weather { .. }
                | Self::Prayer { .. }
                | Self::Analytics { .. }
                | Self::Markets { .. }
                | Self::Kick { .. }
                | Self::Twitch { .. }
                | Self::Social { .. }
                | Self::ScreenTime { .. }
                | Self::PowerMode { .. }
                | Self::Styled { .. }
                | Self::AiStyled { .. }
                | Self::SystemStats { .. }
                | Self::NetSpeed { .. }
                | Self::Storage { .. }
                | Self::Media { .. }
                | Self::AiOpenCode { .. }
        )
    }

    /// Writes the spec and any side-channel chip visual hints into a reusable buffer so per-widget
    /// refresh invalidates cached surfaces without extra allocations.
    pub fn write_cache_key(&self, out: &mut String) {
        out.clear();
        if let Self::ScreenTime {
            style,
            total,
            secondary,
            goal_ratio_permille,
            paused,
            top_apps,
            ..
        } = self
        {
            use opentaskbar_core::settings::ScreenTimeChipStyle;
            if *style == ScreenTimeChipStyle::IconsOnly {
                let _ = write!(out, "ScreenTime|{}|{}", style.as_str(), u8::from(*paused));
            } else {
                let _ = write!(
                    out,
                    "ScreenTime|{}|{total}|{}",
                    style.as_str(),
                    u8::from(*paused),
                );
            }
            match style {
                ScreenTimeChipStyle::AppStack => {
                    for app in top_apps.iter().take(3) {
                        let initial = if app.icon.is_none() {
                            app.display_name
                                .chars()
                                .find(|c| c.is_alphanumeric())
                                .and_then(|c| c.to_uppercase().next())
                                .unwrap_or('A')
                        } else {
                            '_'
                        };
                        let _ = write!(
                            out,
                            "|{}:{}:{initial}",
                            app.exe_key,
                            u8::from(app.icon.is_some())
                        );
                    }
                }
                ScreenTimeChipStyle::IconsOnly => {
                    for app in top_apps
                        .iter()
                        .take(3)
                        .filter(|a| has_valid_screen_time_icon(a))
                    {
                        let _ = write!(out, "|{}:1", app.exe_key);
                    }
                }
                ScreenTimeChipStyle::TimeOnly => {}
                ScreenTimeChipStyle::GoalRing
                | ScreenTimeChipStyle::Remaining
                | ScreenTimeChipStyle::FocusCapsule => {
                    let _ = write!(out, "|{secondary}|{}", (*goal_ratio_permille).min(1001));
                }
                ScreenTimeChipStyle::SegmentedBar => {
                    let _ = write!(out, "|{secondary}");
                    let sum: u64 = top_apps.iter().take(3).map(|a| a.seconds).sum();
                    for app in top_apps.iter().take(3).filter(|a| a.seconds > 0) {
                        if let Some(share) = app.seconds.saturating_mul(200).checked_div(sum) {
                            let _ = write!(out, "|{share}");
                        }
                    }
                }
            }
            return;
        }
        if let Self::NetSpeed {
            down,
            up,
            down_history,
            up_history,
            compact,
            appearance,
            show_icon,
            down_ratio,
            up_ratio,
            down_dominant,
        } = self
        {
            use opentaskbar_core::settings::NetSpeedAppearance as Look;
            let resolved = appearance.resolved();
            let icon_flag = if resolved.is_original() {
                0
            } else {
                u8::from(*show_icon)
            };
            let _ = write!(
                out,
                "NetSpeed|{resolved:?}|{}|{icon_flag}|{down}|{up}",
                u8::from(*compact),
            );
            if resolved.is_original() && !*compact {
                out.push_str("|dh=");
                for &v in down_history {
                    let _ = write!(out, "{},", (v.clamp(0.0, 1.0) * 100.0).round() as u32);
                }
                out.push_str("|uh=");
                for &v in up_history {
                    let _ = write!(out, "{},", (v.clamp(0.0, 1.0) * 100.0).round() as u32);
                }
            }
            if matches!(
                resolved,
                Look::DirectionBars
                    | Look::CompactColumns
                    | Look::FilledCapsule
                    | Look::SingleFocus
            ) {
                let _ = write!(
                    out,
                    "|r={}:{}",
                    (down_ratio.clamp(0.0, 1.0) * 100.0).round() as u32,
                    (up_ratio.clamp(0.0, 1.0) * 100.0).round() as u32,
                );
            }
            if resolved == Look::SingleFocus {
                let _ = write!(out, "|dom={}", u8::from(*down_dominant));
            }
            return;
        }
        if let Self::Styled { base, look, data } = self {
            if let crate::chip_look::ChipLookData::Extended(tail) = data {
                base.write_cache_key(out);
                let _ = write!(out, "|ext={tail:?}");
                return;
            }
            let _ = write!(out, "Styled|{look:?}|{data:?}");
            if matches!(self.unstyled(), Self::Media { .. }) {
                // The card takes its colours, and an arranged chip its cover, from the artwork.
                let hint = chip_media_hint();
                let _ = write!(
                    out,
                    "|{}:{}:{}",
                    hint.adaptive_backdrop_active,
                    hint.artwork_revision,
                    hint.cover_path.as_deref().unwrap_or(""),
                );
            }
            return;
        }
        if let Self::AiStyled {
            base,
            appearance,
            show_reset,
        } = self
        {
            crate::ai_style::write_cache_key(base, *appearance, *show_reset, out);
            return;
        }
        if let Self::AiOpenCode {
            columns,
            appearance,
            warning_threshold,
            show_reset,
            compact,
        } = self
        {
            use opentaskbar_core::settings::OpenCodeAppearance;
            let resolved = appearance.resolved();
            let _ = write!(
                out,
                "AiOpenCode|{resolved:?}|{warning_threshold}|{}|{}",
                u8::from(*show_reset),
                u8::from(*compact),
            );
            // A hidden period can be the only reading keeping the compact
            // chip out of the all-missing placeholder.
            if *compact && self.empty_quota_provider().is_some() {
                out.push_str("|empty");
                return;
            }
            let limit = match resolved {
                OpenCodeAppearance::Focus | OpenCodeAppearance::Reset => 1,
                _ if *compact => 1,
                _ => 3,
            };
            for (lbl, pct, used, col, reset) in columns.iter().take(limit) {
                let permille =
                    used.map_or(u32::MAX, |u| (u.clamp(0.0, 1.0) * 1000.0).round() as u32);
                let _ = write!(out, "|{lbl}:{pct}:{permille}:{col:?}");
                if *show_reset {
                    let _ = write!(out, ":{reset}");
                }
            }
            if !*compact {
                match resolved {
                    OpenCodeAppearance::Focus => {
                        let extra = columns
                            .iter()
                            .skip(1)
                            .filter(|(_, _, used, _, _)| used.is_some())
                            .count();
                        let _ = write!(out, "|+{extra}");
                    }
                    OpenCodeAppearance::Reset => {
                        for (lbl, pct, _, col, _) in columns
                            .iter()
                            .skip(1)
                            .filter(|(_, _, used, _, _)| used.is_some())
                            .take(2)
                        {
                            let _ = write!(out, "|o={lbl}:{pct}:{col:?}");
                        }
                    }
                    _ => {}
                }
            }
            return;
        }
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
                    "Media|{title}|{artist}|{position_text}|{duration_text}|m={}:{}:{}:{:?}:{}:{}:{}:{:?}:{:?}:{}:{}:{}:{}",
                    hint.playing,
                    (hint.progress.clamp(0.0, 1.0) * 200.0).round() as u32,
                    hint.has_media,
                    hint.timeline_status,
                    hint.artwork_revision,
                    hint.cover_path.as_deref().unwrap_or(""),
                    hint.adaptive_backdrop_active,
                    hint.ambient_accent,
                    hint.progress_accent,
                    hint.style.as_str(),
                    hint.title_width.as_str(),
                    hint.adaptive_bg_enabled,
                    hint.color_intensity,
                );
            }
            Self::Prayer { period, .. } => {
                // The period participates in the cache key even while the rest of the
                // spec is unchanged: dock atmosphere fills/borders/motifs follow it.
                let _ = write!(out, "|pp={period:?}");
            }
            Self::Storage { drives, .. } => {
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
        let line = |key: &str, value: String| (loc::t(key).to_owned(), value);
        match self {
            Self::ScreenTime {
                total, top_apps, ..
            } => {
                let mut rows = vec![line("Today", total.to_string())];
                if let Some(first) = top_apps.first() {
                    rows.push(line("WidgetScreenTime", first.display_name.clone()));
                }
                rows
            }
            Self::Clock {
                time,
                date,
                weekday_full,
                ..
            } => vec![
                line("WidgetDetailTime", time.clone()),
                line("WidgetDate", date.clone()),
                line("WidgetDetailDay", weekday_full.clone()),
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
                        })
                        .to_owned(),
                    ),
                    line(
                        "AwakeDisplay",
                        loc::t(if active && *keep_display {
                            "AwakeDisplayKeptOn"
                        } else {
                            "AwakeDisplayMayDim"
                        })
                        .to_owned(),
                    ),
                    line(
                        "AwakeRemaining",
                        remaining
                            .clone()
                            .unwrap_or_else(|| loc::t(loc::Key::AwakeRemainingOff).to_owned()),
                    ),
                ]
            }
            Self::PowerMode {
                label, available, ..
            } => vec![line(
                "WidgetPowerMode",
                if *available {
                    label.to_string()
                } else {
                    loc::t("PowerModeUnavailable").to_owned()
                },
            )],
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
                    out.push(line(
                        "WidgetDetailStatus",
                        loc::t(loc::Key::SystemDataUnavailable).to_owned(),
                    ));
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
                    let period_label = period.localized();
                    out.push((
                        loc::t(loc::Key::PrayerA11yCurrent.args(&[&period_label, next_time])),
                        period_label,
                    ));
                }
                if *available {
                    out.push((
                        loc::t(loc::Key::PrayerA11yNext.args(&[next_name, next_time])),
                        format!("{next_name} · {next_time}"),
                    ));
                    if let Some(countdown) = countdown {
                        out.push((
                            loc::t(loc::Key::PrayerRemaining).to_owned(),
                            countdown.clone(),
                        ));
                    }
                    if !city.is_empty() {
                        out.push((loc::t(loc::Key::WidgetDetailPlace).to_owned(), city.clone()));
                    }
                } else if let Some(status) = status {
                    out.push((
                        loc::t(loc::Key::WidgetDetailStatus).to_owned(),
                        status.clone(),
                    ));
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
                        loc::t(loc::Key::WidgetDetailRunning).to_owned()
                    } else {
                        loc::t(loc::Key::WidgetDetailPaused).to_owned()
                    },
                ),
            ],
            Self::SystemStats { columns, .. } => columns
                .iter()
                .map(|c| line(c.label, c.value_text.clone()))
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
                        loc::t(loc::Key::WidgetDetailNoBattery).to_owned()
                    } else if *charging {
                        loc::t(loc::Key::Charging).to_owned()
                    } else {
                        loc::t(loc::Key::WidgetDetailOnBattery).to_owned()
                    }
                }),
            ],
            Self::Bluetooth { devices, .. } => devices
                .iter()
                .map(|dev| {
                    line(
                        "WidgetDetailDevice",
                        format!(
                            "{} {}",
                            opentaskbar_widgets::telemetry::bluetooth_kind_label(dev.kind),
                            format_percent(dev.percent)
                        ),
                    )
                })
                .collect(),
            Self::Storage { drives, .. } => drives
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
                        loc::t(loc::Key::WidgetDetailMuted).to_owned()
                    } else {
                        loc::t(loc::Key::WidgetDetailOn).to_owned()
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
                    percent.map_or_else(|| "–".to_owned(), |p| format_percent(u32::from(p))),
                )];
                if *monitor_count > 1 {
                    let count_str = loc::t(
                        loc::Key::BrightnessDisplayCount.args(&[&monitor_count.to_string()]),
                    );
                    let value = if *linked {
                        format!("{count_str} · {}", loc::t(loc::Key::BrightnessLinked))
                    } else {
                        count_str
                    };
                    out.push(line("WidgetDetailStatus", value));
                }
                out
            }
            Self::QuickSettings { pills, order } => order
                .iter()
                .filter_map(|group| {
                    let pill = match group {
                        QuickSettingsGroup::WiFi => 0,
                        QuickSettingsGroup::Bluetooth => 1,
                        QuickSettingsGroup::NightLight => 2,
                        QuickSettingsGroup::Panel => return None,
                    };
                    let state = if pills[pill].1 {
                        loc::t(loc::Key::WidgetDetailOn)
                    } else {
                        loc::t(loc::Key::WidgetDetailOff)
                    };
                    Some(line(group.label_key(), state.to_owned()))
                })
                .collect(),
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
                    vec![line("WidgetEmail", (*sign_in_label).to_owned())]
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
                        || {
                            opentaskbar_core::i18n::t(
                                opentaskbar_core::i18n::Key::SystemDataUnavailable,
                            )
                            .to_owned()
                        },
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
            Self::AiStyled { base, .. } | Self::Styled { base, .. } => base.details_lines(),
            Self::AiOpenCode { columns, .. } => columns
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
                    loc::t(loc::Key::TwitchUnconfigured).to_owned()
                } else if *live_count > 0 {
                    loc::t(loc::Key::TwitchLiveNow.args(&[&live_count.to_string()]))
                } else {
                    loc::t(loc::Key::TwitchAllOffline).to_owned()
                };
                if *configured && !label.is_empty() && label != "0" && label != "–" {
                    vec![(
                        loc::t(loc::Key::WidgetTwitch).to_owned(),
                        format!("{status} · {label}"),
                    )]
                } else {
                    vec![(loc::t(loc::Key::WidgetTwitch).to_owned(), status)]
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
                    loc::t(loc::Key::KickUnconfigured).to_owned()
                } else if *live_count > 0 {
                    if *channel_count == 1
                        && let Some(viewers) = primary_viewers
                    {
                        format!(
                            "{} · {}",
                            loc::t(loc::Key::KickLiveNow.args(&["1"])),
                            opentaskbar_widgets::telemetry::format_kick_count(*viewers)
                        )
                    } else {
                        loc::t(loc::Key::KickLiveNow.args(&[&live_count.to_string()]))
                    }
                } else if *channel_count == 1
                    && let Some(followers) = *primary_followers
                {
                    loc::t(loc::Key::KickFollowers.args(&[
                        &opentaskbar_widgets::telemetry::format_kick_count(followers),
                    ]))
                } else {
                    loc::t(loc::Key::KickAllOffline).to_owned()
                };
                vec![(loc::t(loc::Key::WidgetKick).to_owned(), status)]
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
                        (
                            loc::t(loc::Key::WidgetDetailStatus).to_owned(),
                            delta.clone(),
                        ),
                    ]
                } else {
                    vec![(
                        loc::t(loc::Key::WidgetDetailStatus).to_owned(),
                        status
                            .clone()
                            .unwrap_or_else(|| loc::t(loc::Key::SystemDataUnavailable).to_owned()),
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

    /// A single placeholder replaces quota rows only when all periods are absent.
    #[must_use]
    pub fn empty_quota_provider(&self) -> Option<&'static str> {
        match self {
            Self::AiDual {
                provider_id, rows, ..
            } if rows.iter().all(|row| row.1.is_none()) => Some(provider_id),
            Self::AiOpenCode { columns, .. } if columns.iter().all(|column| column.2.is_none()) => {
                Some("aiusage_opencode")
            }
            _ => None,
        }
    }

    #[must_use]
    pub fn show_follower_icon(&self) -> bool {
        matches!(
            self,
            Self::SocialFollowers {
                widget_id: "social_twitch" | "social_kick",
                handle,
                ..
            } if handle.is_empty()
        )
    }

    /// Content-sized width for numeric/count chips, shared across the dock,
    /// Dynamic Island, and settings gallery preview. Only text measurement
    /// differs between DirectWrite and GPUI.
    ///
    /// `measure(text, base_pt, bold, mono)` returns the measured text width in DIPs.
    pub fn count_chip_width_with(
        &self,
        measure: impl Fn(&str, f32, bool, bool) -> Option<f32>,
    ) -> Option<f32> {
        self.count_chip_width_dyn(&measure)
    }

    fn count_chip_width_dyn(
        &self,
        measure: &dyn Fn(&str, f32, bool, bool) -> Option<f32>,
    ) -> Option<f32> {
        if self.empty_quota_provider().is_some() {
            return Some(42.0 + measure("–", 12.0, true, false)?);
        }
        match self {
            Self::AiBalance {
                name, value_text, ..
            } => Some(
                62.0 + measure(name, 12.0, true, false)? + measure(value_text, 12.0, true, false)?,
            ),
            Self::AiOpenCode {
                appearance,
                columns,
                compact: false,
                ..
            } if appearance.resolved() == opentaskbar_core::settings::OpenCodeAppearance::Bars => {
                let mut widest = 0.0_f32;
                for (label, pct, _, _, _) in columns.iter().take(3) {
                    widest = widest.max(
                        measure(label, 10.0, false, false)?
                            + measure(pct, 11.0, true, false)?
                            + 7.0,
                    );
                }
                Some((61.0 + 3.0 * widest).ceil().max(216.0))
            }
            Self::Email {
                signed_out: true,
                sign_in_label,
                ..
            } => Some(44.0 + measure(sign_in_label, 12.0, true, false)?),
            Self::Prayer {
                available: false,
                status: Some(label),
                ..
            } => Some(42.0 + measure(label, 11.0, false, false)?),
            Self::Todo {
                active_task,
                has_remaining: false,
                ..
            } => Some(42.0 + measure(active_task, 11.0, false, false)?),
            Self::Storage {
                drives, appearance, ..
            } if drives.is_empty() && appearance.is_original() => {
                Some(42.0 + measure("–", 11.0, true, false)?)
            }
            Self::NetSpeed {
                down_history,
                up_history,
                down,
                up,
                appearance,
                ..
            } if appearance.resolved().is_original()
                && down_history.len().max(up_history.len()) < 3 =>
            {
                Some(
                    (35.0 + measure(down, 12.0, true, false)?.max(measure(up, 12.0, true, false)?))
                        .max(48.0),
                )
            }
            Self::IslandProductivity(ProductivityChip::Clipboard { count }) => {
                let text = count.map_or_else(|| "–".to_owned(), |n| n.to_string());
                Some(42.0 + measure(&text, 12.5, true, false)?.max(12.0))
            }
            Self::SocialFollowers {
                handle,
                primary_count,
                secondary_count,
                ..
            } => {
                let mut counts = measure(primary_count, 13.0, true, false)?;
                if let Some(sec) = secondary_count {
                    counts +=
                        measure(sec, 13.0, true, false)? + measure("  |  ", 13.0, true, false)?;
                }
                if handle.is_empty() {
                    Some(42.0 + counts + if self.show_follower_icon() { 18.0 } else { 0.0 })
                } else {
                    Some(
                        (50.0 + counts.max(measure(handle, 10.0, false, false)?))
                            .clamp(96.0, 220.0),
                    )
                }
            }
            Self::Styled {
                base,
                data: crate::chip_look::ChipLookData::Extended(_),
                ..
            } => Some(base.count_chip_width_dyn(measure)? + self.extension_width_with(measure)),
            Self::Styled { look, data, .. } => {
                let measure = |text: &str, size: f32, bold: bool| {
                    measure(text, size, bold, false).unwrap_or(0.0)
                };
                Some(crate::chip_look::layout(data, *look, None, &measure).width)
            }
            Self::AiStyled {
                base,
                appearance,
                show_reset,
            } => {
                let view = crate::ai_style::AiStyleView::from_spec(base)?;
                let measure = |text: &str, size: f32, bold: bool| {
                    measure(text, size, bold, false).unwrap_or(0.0)
                };
                let layout =
                    crate::ai_style::layout(&view, *appearance, *show_reset, None, &measure);
                Some(layout.width)
            }
            Self::GitHubPrIssues { prs, issues, .. } => {
                let pr_w = measure(prs, 12.0, true, false)?;
                let issue_w = measure(issues, 12.0, true, false)?;
                Some(pr_issues_chip_width(pr_w, issue_w))
            }
            Self::GitHubStars {
                stars,
                delta,
                sparkline,
                ..
            } => {
                let stars_w = measure(stars, 12.0, true, false)?;
                let delta_w = match delta.as_deref() {
                    Some(d) if !d.is_empty() => measure(d, 10.0, true, false)?,
                    _ => 0.0,
                };
                Some(star_chip_width(stars_w.max(delta_w), !sparkline.is_empty()))
            }
            Self::IslandDevPill {
                primary,
                secondary,
                secondary_icon,
                secondary_positive,
                primary_mono,
                progress,
                heatmap_strip,
                ..
            } => {
                if heatmap_strip.is_some() {
                    return None;
                }
                let sec = secondary.as_deref().filter(|s| !s.is_empty());
                if let (Some(_), Some(sec)) = (secondary_icon, sec) {
                    let pri_w = measure(primary, 12.0, true, false)?;
                    let sec_w = measure(sec, 12.0, true, false)?;
                    return Some(dev_pill_dual_width(pri_w, sec_w));
                }
                let pri_pt = if *primary_mono { 11.5 } else { 12.0 };
                let mut pri_w = measure(primary, pri_pt, true, *primary_mono)?;
                if *primary_mono {
                    pri_w = pri_w.min(DEV_PILL_MONO_MAX_TEXT_W);
                }
                if let Some(sec) = sec {
                    let sec_pt = if *secondary_positive { 11.0 } else { 11.5 };
                    let sec_w = measure(sec, sec_pt, *secondary_positive, false)?;
                    if progress.is_some() {
                        Some(dev_pill_progress_width(pri_w.min(68.0), sec_w))
                    } else {
                        Some(dev_pill_pair_width(pri_w, sec_w))
                    }
                } else {
                    Some(dev_pill_single_width(pri_w))
                }
            }
            Self::Analytics {
                label,
                value_text,
                trend_positive,
                ..
            } => {
                let short_name = label.split(" · ").next().unwrap_or(label).trim();
                let pri_w = measure(short_name, 12.0, true, false)?;
                if value_text.is_empty() {
                    Some(dev_pill_single_width(pri_w))
                } else {
                    let positive = trend_positive.unwrap_or(false);
                    let sec_pt = if positive { 11.0 } else { 11.5 };
                    let sec_w = measure(value_text, sec_pt, positive, false)?;
                    Some(dev_pill_pair_width(pri_w, sec_w))
                }
            }
            Self::Twitch {
                label, live: None, ..
            } => {
                let count_w = measure(label, 15.0, true, false)?;
                Some(stream_count_chip_width(count_w))
            }
            Self::Kick {
                live_count,
                configured,
                channel_count,
                primary_viewers,
                primary_followers,
                live: None,
            } => {
                let label = stream_offline_count_label(
                    *configured,
                    *live_count,
                    *channel_count,
                    *primary_viewers,
                    *primary_followers,
                );
                let count_w = measure(&label, 15.0, true, false)?;
                Some(stream_count_chip_width(count_w))
            }
            Self::ScreenTime {
                style,
                total,
                secondary,
                top_apps,
                ..
            } => {
                if *style == opentaskbar_core::settings::ScreenTimeChipStyle::IconsOnly {
                    let icon_count = top_apps
                        .iter()
                        .take(3)
                        .filter(|a| has_valid_screen_time_icon(a))
                        .count();
                    return Some(screen_time_chip_width_for_style(
                        *style, icon_count, 0.0, 0.0,
                    ));
                }
                let primary_w = measure(total, 12.5, true, false)?;
                let secondary_w = if secondary.is_empty() {
                    0.0
                } else {
                    let (size, bold) = match style {
                        opentaskbar_core::settings::ScreenTimeChipStyle::Remaining => (12.0, true),
                        _ => (10.5, false),
                    };
                    measure(secondary, size, bold, false)?
                };
                Some(screen_time_chip_width_for_style(
                    *style,
                    top_apps.len(),
                    primary_w,
                    secondary_w,
                ))
            }
            Self::Audio { volume, .. } => {
                let txt = format_percent(*volume);
                let text_w = measure(&txt, 12.0, true, false)?;
                Some(audio_chip_width(text_w))
            }
            Self::PowerMode {
                appearance,
                label,
                source_label,
                ..
            } => {
                use opentaskbar_core::settings::PowerModeAppearance as Look;
                let text_w = measure(label, 12.0, true, false)?;
                let opt_text_w = text_w.clamp(0.0, 140.0);
                let width = match appearance.resolved() {
                    Look::GaugeLabel | Look::Unknown => power_mode_chip_width(text_w),
                    Look::IconOnly => 36.0,
                    Look::StepBars => (POWER_MODE_CHIP_PAD
                        + opt_text_w
                        + POWER_MODE_STEP_BARS_GAP
                        + 21.0
                        + POWER_MODE_CHIP_PAD)
                        .max(86.0),
                    Look::SegmentedTier => {
                        let tier_w = measure("3/3", 10.0, false, false).unwrap_or(18.0);
                        (POWER_MODE_CHIP_PAD + opt_text_w + 8.0 + tier_w + POWER_MODE_CHIP_PAD)
                            .max(110.0)
                    }
                    Look::DualStack => {
                        let sub_w = measure(source_label, 10.0, false, false)
                            .unwrap_or(0.0)
                            .clamp(0.0, 140.0);
                        (9.0 + 22.0 + 7.5 + opt_text_w.max(sub_w) + POWER_MODE_CHIP_PAD).max(98.0)
                    }
                    Look::AccentCapsule => (POWER_MODE_CHIP_PAD
                        + 15.0
                        + 6.0
                        + opt_text_w
                        + 8.0
                        + 21.0
                        + POWER_MODE_CHIP_PAD)
                        .max(118.0),
                };
                Some(width)
            }
            _ => None,
        }
    }
}

/// Canonical widget IDs whose dock chip sizes directly to measured count/label text.
#[must_use]
pub fn is_content_sized_count_widget(canonical_id: &str) -> bool {
    canonical_id.starts_with("aiusage_")
        || matches!(
            canonical_id,
            "dev_github_notifications"
                | "githubactivity"
                | "dev_github_overview"
                | "dev_resend"
                | "dev_supabase"
                | "dev_leetcode"
                | "dev_linear"
                | "gitstatus"
                | "dev_plausible"
                | "dev_datafast"
                | "dev_dub"
                | "audio"
                | "screentime"
                | "powermode"
                | "clipboardhistory"
                | "prayer"
                | "netspeed"
                | "storage"
                | "todo"
                | "email"
                | "social_x"
                | "social_twitch"
                | "social_kick"
                | "social_instagram"
        )
}

/// Compact readout for single- or multi-channel offline/count stream chips.
#[must_use]
pub fn stream_offline_count_label(
    configured: bool,
    live_count: u16,
    channel_count: u16,
    primary_viewers: Option<u64>,
    primary_followers: Option<u64>,
) -> String {
    if !configured {
        "–".to_owned()
    } else if channel_count == 1 {
        if live_count > 0 {
            primary_viewers.map_or_else(
                || "● –".to_owned(),
                |viewers| {
                    format!(
                        "● {}",
                        opentaskbar_widgets::telemetry::format_kick_count(viewers)
                    )
                },
            )
        } else {
            primary_followers.map_or_else(
                || "–".to_owned(),
                opentaskbar_widgets::telemetry::format_kick_count,
            )
        }
    } else if live_count > 0 {
        format!("● {live_count}")
    } else {
        "0".to_owned()
    }
}

// ---------------------------------------------------------------------------
// Content-sized count chip layout geometry (equal leading and trailing padding).
// ---------------------------------------------------------------------------

pub const PR_ISSUES_PAD: f32 = 13.0;
pub const PR_ISSUES_ICON: f32 = 12.0;
pub const PR_ISSUES_ICON_GAP: f32 = 4.0;
pub const PR_ISSUES_DIV_GAP: f32 = 7.0;
pub const PR_ISSUES_DIV_WIDTH: f32 = 1.0;
pub const PR_ISSUES_LOGO: f32 = 14.0;
pub const PR_ISSUES_LOGO_GAP: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(clippy::struct_field_names)]
pub struct PrIssuesChipLayout {
    pub logo_x: Option<(f32, f32)>,
    pub pr_icon_x: (f32, f32),
    pub pr_text_x: (f32, f32),
    pub div_x: f32,
    pub issue_icon_x: (f32, f32),
    pub issue_text_x: (f32, f32),
}

#[must_use]
pub fn pr_issues_chip_width(pr_text_w: f32, issue_text_w: f32) -> f32 {
    let pr_w = pr_text_w.max(0.0);
    let issue_w = issue_text_w.max(0.0);
    PR_ISSUES_PAD
        + PR_ISSUES_ICON
        + PR_ISSUES_ICON_GAP
        + pr_w
        + PR_ISSUES_DIV_GAP
        + PR_ISSUES_DIV_WIDTH
        + PR_ISSUES_DIV_GAP
        + PR_ISSUES_ICON
        + PR_ISSUES_ICON_GAP
        + issue_w
        + PR_ISSUES_PAD
}

/// Content-sized horizontal layout for dual-count PR & Issues chips.
///
/// At `width_dips == pr_issues_chip_width(pr_w, issue_w)` both leading and trailing
/// paddings equal [`PR_ISSUES_PAD`] and the divider sits symmetrically between the
/// first count and the second icon. Wider surfaces center the block so leading and
/// trailing paddings stay equal (adding the leading mark only when an explicit wide
/// card leaves room for it); narrower overflow-compacted surfaces fall back to compact
/// padding and allocate text spans proportionally.
#[must_use]
pub fn pr_issues_chip_layout(
    width_dips: f32,
    pr_text_w: f32,
    issue_text_w: f32,
) -> PrIssuesChipLayout {
    let pr_w = pr_text_w.max(0.0);
    let issue_w = issue_text_w.max(0.0);
    let natural_w = pr_issues_chip_width(pr_w, issue_w);
    if width_dips >= natural_w - 0.5 {
        let logo_extra = PR_ISSUES_LOGO + PR_ISSUES_LOGO_GAP;
        let show_logo = width_dips >= 126.0 && width_dips >= natural_w + logo_extra;
        let inner_w = (natural_w - 2.0 * PR_ISSUES_PAD) + if show_logo { logo_extra } else { 0.0 };
        let start_x = ((width_dips - inner_w) * 0.5).max(PR_ISSUES_PAD);
        let (logo_x, rx) = if show_logo {
            (
                Some((start_x, start_x + PR_ISSUES_LOGO)),
                start_x + logo_extra,
            )
        } else {
            (None, start_x)
        };
        let pr_icon_x = (rx, rx + PR_ISSUES_ICON);
        let pr_text_l = pr_icon_x.1 + PR_ISSUES_ICON_GAP;
        let pr_text_r = pr_text_l + pr_w;
        let div_x = pr_text_r + PR_ISSUES_DIV_GAP;
        let ix = div_x + PR_ISSUES_DIV_WIDTH + PR_ISSUES_DIV_GAP;
        let issue_icon_x = (ix, ix + PR_ISSUES_ICON);
        let issue_text_l = issue_icon_x.1 + PR_ISSUES_ICON_GAP;
        let issue_text_r = issue_text_l + issue_w;
        return PrIssuesChipLayout {
            logo_x,
            pr_icon_x,
            pr_text_x: (pr_text_l, pr_text_r),
            div_x,
            issue_icon_x,
            issue_text_x: (issue_text_l, issue_text_r),
        };
    }

    // Overflow-compacted fallback when the dock shrinks the chip below its natural width.
    let pad = 6.0_f32;
    let icon_sz = 10.5_f32;
    let icon_gap = 2.5_f32;
    let div_gap = 4.0_f32;
    let fixed = 2.0 * pad + 2.0 * (icon_sz + icon_gap) + 2.0 * div_gap + PR_ISSUES_DIV_WIDTH;
    let avail_text = (width_dips - fixed).max(12.0);
    let weight_pr = pr_w.max(6.0);
    let weight_issue = issue_w.max(6.0);
    let pr_alloc = (avail_text * (weight_pr / (weight_pr + weight_issue))).max(6.0);
    let issue_alloc = (avail_text - pr_alloc).max(6.0);
    let pr_icon_x = (pad, pad + icon_sz);
    let pr_text_l = pr_icon_x.1 + icon_gap;
    let pr_text_r = pr_text_l + pr_alloc;
    let div_x = pr_text_r + div_gap;
    let ix = div_x + PR_ISSUES_DIV_WIDTH + div_gap;
    let issue_icon_x = (ix, ix + icon_sz);
    let issue_text_l = issue_icon_x.1 + icon_gap;
    let issue_text_r = (issue_text_l + issue_alloc).min((width_dips - pad).max(issue_text_l + 1.0));
    PrIssuesChipLayout {
        logo_x: None,
        pr_icon_x,
        pr_text_x: (pr_text_l, pr_text_r),
        div_x,
        issue_icon_x,
        issue_text_x: (issue_text_l, issue_text_r),
    }
}

pub const DEV_PILL_PAD: f32 = 10.0;
pub const DEV_PILL_ICON: f32 = 15.0;
pub const DEV_PILL_ICON_GAP: f32 = 8.0;
pub const DEV_PILL_SEC_GAP: f32 = 6.0;
pub const DEV_PILL_BAR_GAP: f32 = 8.0;
pub const DEV_PILL_BAR_WIDTH: f32 = 32.0;
pub const DEV_PILL_MONO_MAX_TEXT_W: f32 = 110.0;

#[must_use]
pub fn dev_pill_single_width(primary_w: f32) -> f32 {
    DEV_PILL_PAD + DEV_PILL_ICON + DEV_PILL_ICON_GAP + primary_w.max(0.0) + DEV_PILL_PAD
}

#[must_use]
pub fn dev_pill_pair_width(primary_w: f32, secondary_w: f32) -> f32 {
    DEV_PILL_PAD
        + DEV_PILL_ICON
        + DEV_PILL_ICON_GAP
        + primary_w.max(0.0)
        + DEV_PILL_SEC_GAP
        + secondary_w.max(0.0)
        + DEV_PILL_PAD
}

#[must_use]
pub fn dev_pill_progress_width(primary_w: f32, secondary_w: f32) -> f32 {
    DEV_PILL_PAD
        + DEV_PILL_ICON
        + DEV_PILL_ICON_GAP
        + primary_w.max(0.0)
        + DEV_PILL_BAR_GAP
        + DEV_PILL_BAR_WIDTH
        + DEV_PILL_BAR_GAP
        + secondary_w.max(0.0)
        + DEV_PILL_PAD
}

pub const DEV_PILL_DUAL_PAD: f32 = 10.0;
pub const DEV_PILL_DUAL_ICON: f32 = 12.0;
pub const DEV_PILL_DUAL_ICON_GAP: f32 = 3.5;
pub const DEV_PILL_DUAL_SEP: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(clippy::struct_field_names)]
pub struct DevPillDualLayout {
    pub compact: bool,
    pub pri_icon_x: (f32, f32),
    pub pri_text_x: (f32, f32),
    pub sep_x: (f32, f32),
    pub sec_icon_x: (f32, f32),
    pub sec_text_x: (f32, f32),
}

#[must_use]
pub fn dev_pill_dual_width(primary_w: f32, secondary_w: f32) -> f32 {
    DEV_PILL_DUAL_PAD
        + DEV_PILL_DUAL_ICON
        + DEV_PILL_DUAL_ICON_GAP
        + primary_w.max(0.0)
        + DEV_PILL_DUAL_SEP
        + DEV_PILL_DUAL_ICON
        + DEV_PILL_DUAL_ICON_GAP
        + secondary_w.max(0.0)
        + DEV_PILL_DUAL_PAD
}

#[must_use]
pub fn dev_pill_dual_layout(
    width_dips: f32,
    primary_w: f32,
    secondary_w: f32,
) -> DevPillDualLayout {
    let pri_w = primary_w.max(0.0);
    let sec_w = secondary_w.max(0.0);
    let natural_w = dev_pill_dual_width(pri_w, sec_w);
    if width_dips >= natural_w - 0.5 {
        let inner_w = natural_w - 2.0 * DEV_PILL_DUAL_PAD;
        let start_x = ((width_dips - inner_w) * 0.5).max(DEV_PILL_DUAL_PAD);
        let pri_icon_x = (start_x, start_x + DEV_PILL_DUAL_ICON);
        let pri_text_l = pri_icon_x.1 + DEV_PILL_DUAL_ICON_GAP;
        let pri_text_r = pri_text_l + pri_w;
        let sep_x = (pri_text_r, pri_text_r + DEV_PILL_DUAL_SEP);
        let sec_icon_x = (sep_x.1, sep_x.1 + DEV_PILL_DUAL_ICON);
        let sec_text_l = sec_icon_x.1 + DEV_PILL_DUAL_ICON_GAP;
        let sec_text_r = sec_text_l + sec_w;
        return DevPillDualLayout {
            compact: false,
            pri_icon_x,
            pri_text_x: (pri_text_l, pri_text_r),
            sep_x,
            sec_icon_x,
            sec_text_x: (sec_text_l, sec_text_r),
        };
    }

    let pad = 6.0_f32;
    let icon_sz = 10.5_f32;
    let icon_gap = 2.5_f32;
    let sep_w = 8.0_f32;
    let fixed = 2.0 * pad + 2.0 * (icon_sz + icon_gap) + sep_w;
    let avail_text = (width_dips - fixed).max(12.0);
    let weight_pri = pri_w.max(6.0);
    let weight_sec = sec_w.max(6.0);
    let pri_alloc = (avail_text * (weight_pri / (weight_pri + weight_sec))).max(6.0);
    let sec_alloc = (avail_text - pri_alloc).max(6.0);
    let pri_icon_x = (pad, pad + icon_sz);
    let pri_text_l = pri_icon_x.1 + icon_gap;
    let pri_text_r = pri_text_l + pri_alloc;
    let sep_x = (pri_text_r, pri_text_r + sep_w);
    let sec_icon_x = (sep_x.1, sep_x.1 + icon_sz);
    let sec_text_l = sec_icon_x.1 + icon_gap;
    let sec_text_r = (sec_text_l + sec_alloc).min((width_dips - pad).max(sec_text_l + 1.0));
    DevPillDualLayout {
        compact: true,
        pri_icon_x,
        pri_text_x: (pri_text_l, pri_text_r),
        sep_x,
        sec_icon_x,
        sec_text_x: (sec_text_l, sec_text_r),
    }
}

pub const STAR_CHIP_PAD: f32 = 10.0;
pub const STAR_CHIP_ICON: f32 = 13.5;
pub const STAR_CHIP_ICON_GAP: f32 = 5.5;
pub const STAR_CHIP_SPARK_GAP: f32 = 6.0;
pub const STAR_CHIP_SPARK_W: f32 = 40.0;

#[must_use]
pub fn star_chip_width(text_w: f32, has_sparkline: bool) -> f32 {
    let spark = if has_sparkline {
        STAR_CHIP_SPARK_GAP + STAR_CHIP_SPARK_W
    } else {
        0.0
    };
    STAR_CHIP_PAD + STAR_CHIP_ICON + STAR_CHIP_ICON_GAP + text_w.max(0.0) + spark + STAR_CHIP_PAD
}

pub const STREAM_COUNT_PAD: f32 = 10.0;
pub const STREAM_COUNT_ICON: f32 = 15.0;
pub const STREAM_COUNT_ICON_GAP: f32 = 6.0;

#[must_use]
pub fn stream_count_chip_width(count_w: f32) -> f32 {
    STREAM_COUNT_PAD
        + STREAM_COUNT_ICON
        + STREAM_COUNT_ICON_GAP
        + count_w.max(0.0)
        + STREAM_COUNT_PAD
}

pub const AUDIO_CHIP_PAD: f32 = 10.0;
pub const AUDIO_CHIP_ICON: f32 = 16.0;
pub const AUDIO_CHIP_ICON_GAP: f32 = 4.0;

#[must_use]
pub fn audio_chip_width(text_w: f32) -> f32 {
    AUDIO_CHIP_PAD + AUDIO_CHIP_ICON + AUDIO_CHIP_ICON_GAP + text_w.max(0.0) + AUDIO_CHIP_PAD
}

pub const SCREEN_TIME_PILL_PAD: f32 = 10.0;
pub const SCREEN_TIME_PILL_ICON: f32 = 18.0;
pub const SCREEN_TIME_PILL_STEP: f32 = 11.0;
pub const SCREEN_TIME_PILL_EMPTY_ICON: f32 = 16.0;
pub const SCREEN_TIME_PILL_GAP: f32 = 7.0;
pub const SCREEN_TIME_RING_SIZE: f32 = 20.0;
pub const SCREEN_TIME_SUB_GAP: f32 = 5.0;
pub const SCREEN_TIME_SEG_MIN_WIDTH: f32 = 118.0;
pub const SCREEN_TIME_CAP_MIN_WIDTH: f32 = 122.0;

/// Width in DIPs of the overlapping top-app icon stack (up to 3 icons, or the
/// fallback Screen Time glyph when no apps have been recorded yet).
#[must_use]
pub fn screen_time_stack_width(icon_count: usize) -> f32 {
    let clamped = icon_count.min(3);
    if clamped == 0 {
        SCREEN_TIME_PILL_EMPTY_ICON
    } else {
        SCREEN_TIME_PILL_ICON + (clamped - 1) as f32 * SCREEN_TIME_PILL_STEP
    }
}

/// Content-sized dock pill width in DIPs for [`WidgetChipSpec::ScreenTime`] (`AppStack` layout).
#[must_use]
pub fn screen_time_chip_width(icon_count: usize, text_w: f32) -> f32 {
    SCREEN_TIME_PILL_PAD
        + screen_time_stack_width(icon_count)
        + SCREEN_TIME_PILL_GAP
        + text_w.max(0.0)
        + SCREEN_TIME_PILL_PAD
}

fn has_valid_screen_time_icon(app: &ScreenTimeChipApp) -> bool {
    let Some((w, h, pixels)) = app.icon.as_ref() else {
        return false;
    };
    let Some(pitch) = w.checked_mul(4) else {
        return false;
    };
    let Some(needed) = (pitch as usize).checked_mul(*h as usize) else {
        return false;
    };
    needed != 0 && needed <= pixels.len()
}

/// Content-sized dock pill width in DIPs across all 7 [`ScreenTimeChipStyle`] layouts.
#[must_use]
pub fn screen_time_chip_width_for_style(
    style: opentaskbar_core::settings::ScreenTimeChipStyle,
    icon_count: usize,
    primary_w: f32,
    secondary_w: f32,
) -> f32 {
    use opentaskbar_core::settings::ScreenTimeChipStyle;
    let primary_w = primary_w.max(0.0);
    let secondary_w = secondary_w.max(0.0);
    match style {
        ScreenTimeChipStyle::AppStack => screen_time_chip_width(icon_count, primary_w),
        ScreenTimeChipStyle::IconsOnly => {
            SCREEN_TIME_PILL_PAD + screen_time_stack_width(icon_count) + SCREEN_TIME_PILL_PAD
        }
        ScreenTimeChipStyle::TimeOnly => {
            SCREEN_TIME_PILL_PAD
                + SCREEN_TIME_PILL_EMPTY_ICON
                + SCREEN_TIME_PILL_GAP
                + primary_w
                + SCREEN_TIME_PILL_PAD
        }
        ScreenTimeChipStyle::GoalRing => {
            SCREEN_TIME_PILL_PAD
                + SCREEN_TIME_RING_SIZE
                + SCREEN_TIME_PILL_GAP
                + primary_w
                + SCREEN_TIME_SUB_GAP
                + secondary_w
                + SCREEN_TIME_PILL_PAD
        }
        ScreenTimeChipStyle::SegmentedBar => {
            (SCREEN_TIME_PILL_PAD + primary_w + 8.0 + secondary_w.min(68.0) + SCREEN_TIME_PILL_PAD)
                .max(SCREEN_TIME_SEG_MIN_WIDTH)
        }
        ScreenTimeChipStyle::Remaining => {
            SCREEN_TIME_PILL_PAD
                + SCREEN_TIME_PILL_EMPTY_ICON
                + SCREEN_TIME_PILL_GAP
                + secondary_w
                + SCREEN_TIME_PILL_PAD
        }
        ScreenTimeChipStyle::FocusCapsule => (SCREEN_TIME_PILL_PAD
            + SCREEN_TIME_PILL_EMPTY_ICON
            + 6.0
            + primary_w
            + 8.0
            + secondary_w
            + SCREEN_TIME_PILL_PAD)
            .max(SCREEN_TIME_CAP_MIN_WIDTH),
    }
}

pub const POWER_MODE_CHIP_PAD: f32 = 11.0;
pub const POWER_MODE_CHIP_GAUGE: f32 = 16.0;
pub const POWER_MODE_CHIP_GAP: f32 = 6.5;
/// Room between the profile name and the tall bars of the step bars look.
pub const POWER_MODE_STEP_BARS_GAP: f32 = 9.0;

#[must_use]
pub fn power_mode_chip_width(text_w: f32) -> f32 {
    (POWER_MODE_CHIP_PAD
        + POWER_MODE_CHIP_GAUGE
        + POWER_MODE_CHIP_GAP
        + text_w.max(0.0)
        + POWER_MODE_CHIP_PAD)
        .max(82.0)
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
            Self::Clipboard { count } => (
                count.map_or_else(|| "–".to_owned(), |n| n.to_string()),
                String::new(),
            ),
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
/// A zone keeps its number wherever the user puts its button.
pub const QUICK_SETTINGS_ZONES: u8 = 6;

pub struct QuickSettingsLayout {
    pub scale: f32,
    /// Left and right edge of each button, by zone number.
    pub zones: [(f32, f32); QUICK_SETTINGS_ZONES as usize],
}

/// Zone numbers in the order they are drawn, left to right.
#[must_use]
pub fn quick_settings_drawn_zones(
    order: &QuickSettingsOrder,
) -> [u8; QUICK_SETTINGS_ZONES as usize] {
    let zones = order.iter().flat_map(|group| match group {
        QuickSettingsGroup::WiFi => &[0_u8, 1][..],
        QuickSettingsGroup::Bluetooth => &[2, 3],
        QuickSettingsGroup::NightLight => &[4],
        QuickSettingsGroup::Panel => &[5],
    });
    let mut drawn = [0; QUICK_SETTINGS_ZONES as usize];
    for (slot, zone) in drawn.iter_mut().zip(zones) {
        *slot = *zone;
    }
    drawn
}

pub fn quick_settings_layout(width: f32, order: &QuickSettingsOrder) -> QuickSettingsLayout {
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
    let mut x = (width - content * scale) * 0.5;
    let mut zones = [(0.0, 0.0); QUICK_SETTINGS_ZONES as usize];
    for zone in quick_settings_drawn_zones(order) {
        let (size, trailing_gap) = match zone {
            0 | 2 => (icon, 0.0),
            1 | 3 => (chevron, gap),
            _ => (circle, gap),
        };
        let right = x + size * scale;
        zones[usize::from(zone)] = (x, right);
        x = right + trailing_gap * scale;
    }
    QuickSettingsLayout { scale, zones }
}

/// Zone number of the button under `rel_x`. A gap belongs to the button after it.
pub fn quick_settings_zone(rel_x: f32, width: f32, order: &QuickSettingsOrder) -> u8 {
    let x = if rel_x.is_finite() {
        rel_x.max(0.0)
    } else {
        0.0
    };
    let zones = quick_settings_layout(width, order).zones;
    let drawn = quick_settings_drawn_zones(order);
    drawn
        .into_iter()
        .find(|zone| x < zones[usize::from(*zone)].1)
        .unwrap_or(drawn[drawn.len() - 1])
}

/// Resolves chip selection fill and stroke from the active semantic palette so custom theme
/// packs drive selected chip states consistently across renderers.
/// Extra chip width for the optional `AiDual` percent column. It fits `%100` in the
/// column's `scaled_size(10)` text, so it grows with the user's font size instead of
/// trimming the value to `%1…`.
pub fn ai_dual_percent_dips() -> f32 {
    opentaskbar_design::fonts::scaled_size(28.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShellButton {
    Start,
    Search,
    TaskView,
    NotificationCenter,
}

impl ShellButton {
    pub const ALL: [Self; 4] = [
        Self::Start,
        Self::Search,
        Self::TaskView,
        Self::NotificationCenter,
    ];

    pub fn label(self) -> String {
        match self {
            Self::Start => loc::t(loc::Key::Start),
            Self::Search => loc::t(loc::Key::SearchApps),
            Self::TaskView => loc::t(loc::Key::DesktopTaskView),
            Self::NotificationCenter => loc::t(loc::Key::NotificationCenter),
        }
        .to_owned()
    }

    pub fn index(self) -> usize {
        match self {
            Self::Start => 0,
            Self::Search => 1,
            Self::TaskView => 2,
            Self::NotificationCenter => 3,
        }
    }
}

/// The user's colour for a Start, Search or Task View icon. `None` (unset,
/// unreadable, or Notification Center which always follows the theme) follows
/// the theme.
pub fn shell_button_color(
    settings: &DockSettings,
    kind: ShellButton,
) -> Option<opentaskbar_design::tokens::Rgba> {
    let value = match kind {
        ShellButton::Start => &settings.start_button_color,
        ShellButton::Search => &settings.search_button_color,
        ShellButton::TaskView => &settings.task_view_button_color,
        ShellButton::NotificationCenter => return None,
    };
    value
        .as_deref()
        .and_then(opentaskbar_design::brush::parse_hex)
}

/// Snapshot of the Keep Awake chip's visible content for smooth crossfade
/// transitions between OFF, timed ON, and unlimited ON states.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AwakeVisualState {
    pub mood: crate::atmosphere::CaffeineMood,
    pub text: String,
}

impl AwakeVisualState {
    /// Extracts the visible mood and text from a Keep Awake chip spec.
    #[must_use]
    pub fn from_spec(spec: &WidgetChipSpec) -> Option<Self> {
        let WidgetChipSpec::Awake {
            mood,
            label,
            remaining,
            ..
        } = spec
        else {
            return None;
        };
        let text = if mood.is_active() {
            remaining.clone().unwrap_or_else(|| (*label).to_owned())
        } else {
            (*label).to_owned()
        };
        Some(Self { mood: *mood, text })
    }
}

/// Active content crossfade between two Keep Awake states (`progress` in `0.0..=1.0`).
#[derive(Clone, Debug, PartialEq)]
pub struct AwakeChipCrossfade {
    pub from: AwakeVisualState,
    pub to: AwakeVisualState,
    pub progress: f32,
}

/// Snapshot of the Power Mode chip's visible state for external-change animations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerModeVisualState {
    pub mode: PowerModeChipLevel,
    pub label: std::sync::Arc<str>,
    pub available: bool,
}

impl PowerModeVisualState {
    /// Extracts the visible mode and label from a Power Mode chip spec.
    #[must_use]
    pub fn from_spec(spec: &WidgetChipSpec) -> Option<Self> {
        let WidgetChipSpec::PowerMode {
            mode,
            label,
            available,
            ..
        } = spec
        else {
            return None;
        };
        Some(Self {
            mode: *mode,
            label: label.clone(),
            available: *available,
        })
    }
}

/// Active transition state for the Power Mode dock pill: spring-driven needle ratio
/// plus crossfade progress (`0.0..=1.0`) between the previous and next labels.
#[derive(Clone, Debug, PartialEq)]
pub struct PowerModeChipTransition {
    pub from_label: std::sync::Arc<str>,
    pub to_label: std::sync::Arc<str>,
    pub needle_ratio: f32,
    pub progress: f32,
    pub from_available: bool,
    pub available: bool,
}

/// Semantic battery display state shared by the 6 taskbar appearances and flyout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WirelessChipState {
    #[default]
    Normal,
    Low,
    Critical,
    Charging,
    Sleeping,
    Disconnected,
}

impl WirelessChipState {
    /// Priority rank used by `WirelessBatteryAppearance::SingleFocus` (lowest wins).
    #[must_use]
    pub const fn focus_priority(self) -> u8 {
        match self {
            Self::Critical => 0,
            Self::Low => 1,
            Self::Charging => 2,
            Self::Normal => 3,
            Self::Sleeping => 4,
            Self::Disconnected => 5,
        }
    }

    #[must_use]
    pub const fn has_side_badge(self) -> bool {
        !matches!(self, Self::Normal)
    }
}

/// Taskbar shelf size tier driving `RingPercent` and `SingleFocus` fallbacks
/// at 32 / 40 / 48 / 58 px taskbar profiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WirelessBatterySizeTier {
    /// 32 px shelf (`DockSize::ExtraSmall`).
    ExtraSmall,
    /// 40 px shelf (`DockSize::Small`).
    Small,
    /// 48 px shelf (`DockSize::Compact`).
    #[default]
    Compact,
    /// 58 px+ shelf (`DockSize::Medium` and larger).
    Medium,
}

impl WirelessBatterySizeTier {
    #[must_use]
    pub fn from_shelf_dips(shelf_dips: f32) -> Self {
        if !shelf_dips.is_finite() || shelf_dips <= 34.0 {
            Self::ExtraSmall
        } else if shelf_dips <= 43.0 {
            Self::Small
        } else if shelf_dips <= 52.0 {
            Self::Compact
        } else {
            Self::Medium
        }
    }
}

/// One device tile carried by [`WidgetChipSpec::Bluetooth`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BluetoothChipDevice {
    pub id: String,
    pub name: String,
    pub kind: opentaskbar_widgets::telemetry::BluetoothDeviceKind,
    pub is_earbuds: bool,
    pub percent: u32,
    pub state: WirelessChipState,
    /// Exact pre-redesign low flag (`live && low_threshold > 0 && percent <= low_threshold`)
    /// so `WirelessBatteryAppearance::Classic` renders identically to today.
    pub classic_low: bool,
    pub coarse: bool,
}

impl BluetoothChipDevice {
    /// Convenience constructor preserving legacy tuple fields for tests and previews.
    #[must_use]
    pub fn simple(
        id: impl Into<String>,
        name: impl Into<String>,
        kind: opentaskbar_widgets::telemetry::BluetoothDeviceKind,
        percent: u32,
        state: WirelessChipState,
    ) -> Self {
        let classic_low = matches!(state, WirelessChipState::Low | WirelessChipState::Critical);
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            is_earbuds: false,
            percent: percent.min(100),
            state,
            classic_low,
            coarse: false,
        }
    }
}

/// Active bounded motion snapshot for the Wireless & Bluetooth Batteries chip.
/// Drops to `None` as soon as every channel settles (zero idle repaints).
#[derive(Clone, Debug, PartialEq)]
pub struct WirelessChipMotionState {
    /// Spring-smoothed level ratios (`0.0..=1.0`) for up to 6 visible tiles.
    pub ratios: [f32; 6],
    /// Crossfade progress (`0.0..=1.0`) on appearance switch.
    pub switch_alpha: f32,
    /// Bounded charging sheen glide (`0.0..=1.0`) on plug-in or flyout open, `None` when settled.
    pub charge_sheen: Option<f32>,
}

/// Returns the indices into `devices` sorted by `SingleFocus` priority
/// (Critical > Low > Charging > Normal > Sleeping > Disconnected, tie-break lowest percent).
#[must_use]
pub fn bluetooth_priority_order(devices: &[BluetoothChipDevice]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..devices.len()).collect();
    order.sort_by(|&a, &b| {
        let da = &devices[a];
        let db = &devices[b];
        da.state
            .focus_priority()
            .cmp(&db.state.focus_priority())
            .then_with(|| da.percent.cmp(&db.percent))
            .then_with(|| a.cmp(&b))
    });
    order
}

/// Returns `(shown_indices, overflow_count, overflow_alert_state)` for a given
/// appearance and taskbar size tier.
#[must_use]
pub fn bluetooth_visible_selection(
    appearance: opentaskbar_core::settings::WirelessBatteryAppearance,
    tier: WirelessBatterySizeTier,
    devices: &[BluetoothChipDevice],
) -> (Vec<usize>, usize, Option<WirelessChipState>) {
    use opentaskbar_core::settings::WirelessBatteryAppearance;
    match appearance.resolved() {
        WirelessBatteryAppearance::Classic | WirelessBatteryAppearance::Unknown => {
            let connected: Vec<usize> = devices
                .iter()
                .enumerate()
                .filter(|(_, d)| d.state != WirelessChipState::Disconnected)
                .map(|(i, _)| i)
                .collect();
            let shown: Vec<usize> = connected.iter().copied().take(3).collect();
            // Report the devices beyond the third tile so a user with four or
            // more paired devices sees an overflow indicator instead of a silent
            // cap at three.
            let rest = &connected[shown.len()..];
            let alert = overflow_alert_for(devices, rest);
            (shown, rest.len(), alert)
        }
        WirelessBatteryAppearance::SingleFocus => {
            let order = bluetooth_priority_order(devices);
            if order.is_empty() {
                return (Vec::new(), 0, None);
            }
            let shown = vec![order[0]];
            let rest = &order[1..];
            let alert = overflow_alert_for(devices, rest);
            (shown, rest.len(), alert)
        }
        WirelessBatteryAppearance::Ring => take_with_overflow(devices, 6),
        WirelessBatteryAppearance::RingPercent => {
            let max_tiles = if tier == WirelessBatterySizeTier::ExtraSmall {
                6
            } else {
                4
            };
            take_with_overflow(devices, max_tiles)
        }
        WirelessBatteryAppearance::CompactColumns => take_with_overflow(devices, 6),
        WirelessBatteryAppearance::FilledCapsule => take_with_overflow(devices, 4),
    }
}

fn take_with_overflow(
    devices: &[BluetoothChipDevice],
    max_tiles: usize,
) -> (Vec<usize>, usize, Option<WirelessChipState>) {
    let shown: Vec<usize> = (0..devices.len().min(max_tiles)).collect();
    let rest: Vec<usize> = (shown.len()..devices.len()).collect();
    let alert = overflow_alert_for(devices, &rest);
    (shown, rest.len(), alert)
}

fn overflow_alert_for(
    devices: &[BluetoothChipDevice],
    hidden_indices: &[usize],
) -> Option<WirelessChipState> {
    if hidden_indices
        .iter()
        .any(|&i| devices[i].state == WirelessChipState::Critical)
    {
        Some(WirelessChipState::Critical)
    } else if hidden_indices
        .iter()
        .any(|&i| devices[i].state == WirelessChipState::Low)
    {
        Some(WirelessChipState::Low)
    } else {
        None
    }
}

/// Computes tile `(left, width)` spans in pre-`fit` DIP coordinates for
/// [`bluetooth_chip_width_dips`] and hover hit-testing so painter and tooltips
/// stay 100% aligned across all 6 appearances and all 4 taskbar sizes.
#[must_use]
pub fn bluetooth_chip_layout_dips(
    appearance: opentaskbar_core::settings::WirelessBatteryAppearance,
    tier: WirelessBatterySizeTier,
    devices: &[BluetoothChipDevice],
) -> (f32, Vec<(usize, f32, f32)>, Option<f32>) {
    use opentaskbar_core::settings::WirelessBatteryAppearance;
    let resolved = appearance.resolved();
    let (shown, overflow, _) = bluetooth_visible_selection(resolved, tier, devices);

    if shown.is_empty() {
        let empty_w = match resolved {
            WirelessBatteryAppearance::SingleFocus
                if tier != WirelessBatterySizeTier::ExtraSmall =>
            {
                104.0
            }
            _ => 72.0,
        };
        return (empty_w, Vec::new(), None);
    }

    let more_w = if overflow > 0 { 26.0 } else { 0.0 };
    let more_gap = if overflow > 0 { 4.0 } else { 0.0 };

    match (resolved, tier) {
        (WirelessBatteryAppearance::Classic | WirelessBatteryAppearance::Unknown, _) => {
            let n = shown.len().min(3);
            let width = (n as f32 * 74.0 + 14.0).max(88.0);
            let inset = 6.0;
            let tile_w = (width - inset * 2.0) / n as f32;
            let spans = shown
                .into_iter()
                .enumerate()
                .map(|(slot, dev_idx)| (dev_idx, inset + slot as f32 * tile_w, tile_w))
                .collect();
            (width, spans, None)
        }
        (WirelessBatteryAppearance::Ring, _)
        | (WirelessBatteryAppearance::RingPercent, WirelessBatterySizeTier::ExtraSmall) => {
            let pad_x = 6.0_f32;
            let gap = 3.0_f32;
            let ring_d = match tier {
                WirelessBatterySizeTier::Medium => 28.0,
                WirelessBatterySizeTier::ExtraSmall => 26.0,
                _ => 24.0,
            };
            let mut x = pad_x;
            let mut spans = Vec::with_capacity(shown.len());
            for (slot, dev_idx) in shown.into_iter().enumerate() {
                if slot > 0 {
                    x += gap;
                }
                let has_badge = devices[dev_idx].state.has_side_badge();
                let tile_w = ring_d + 6.0 + if has_badge { 12.0 } else { 0.0 };
                spans.push((dev_idx, x, tile_w));
                x += tile_w;
            }
            let more_x = (overflow > 0).then_some(x + more_gap);
            let total = x + if overflow > 0 { more_gap + more_w } else { 0.0 } + pad_x;
            (total, spans, more_x)
        }
        (WirelessBatteryAppearance::RingPercent, _) => {
            let pad_x = 6.0_f32;
            let mut x = pad_x;
            let mut spans = Vec::with_capacity(shown.len());
            let inline = tier == WirelessBatterySizeTier::Small;
            for (slot, dev_idx) in shown.into_iter().enumerate() {
                if slot > 0 {
                    x += 3.0;
                }
                let dev = &devices[dev_idx];
                let tile_w = if inline {
                    let badge_w = if dev.state.has_side_badge() {
                        12.0
                    } else {
                        0.0
                    };
                    let tilde_w = if dev.state == WirelessChipState::Sleeping || dev.coarse {
                        6.0
                    } else {
                        0.0
                    };
                    22.0 + 5.0 + 28.0 + badge_w + tilde_w + 10.0
                } else {
                    let base = if tier == WirelessBatterySizeTier::Medium {
                        50.0
                    } else {
                        46.0
                    };
                    let extra = if dev.state.has_side_badge() { 6.0 } else { 0.0 }
                        + if dev.state == WirelessChipState::Sleeping || dev.coarse {
                            5.0
                        } else {
                            0.0
                        };
                    base + extra
                };
                spans.push((dev_idx, x, tile_w));
                x += tile_w;
            }
            let more_x = (overflow > 0).then_some(x + more_gap);
            let total = x + if overflow > 0 { more_gap + more_w } else { 0.0 } + pad_x;
            (total, spans, more_x)
        }
        (WirelessBatteryAppearance::SingleFocus, _) => {
            let dev_idx = shown[0];
            let dev = &devices[dev_idx];
            let pad_x = 6.0_f32;
            let crit_extra = if dev.state == WirelessChipState::Critical {
                6.0
            } else {
                0.0
            };
            let badge_extra = if dev.state.has_side_badge() {
                13.0
            } else {
                0.0
            };
            let core_w = match tier {
                WirelessBatterySizeTier::ExtraSmall => 104.0 + crit_extra + badge_extra,
                WirelessBatterySizeTier::Small => 142.0 + crit_extra + badge_extra,
                WirelessBatterySizeTier::Compact => 152.0 + crit_extra + badge_extra,
                WirelessBatterySizeTier::Medium => 164.0 + crit_extra + badge_extra,
            };
            let spans = vec![(dev_idx, pad_x, core_w)];
            let x = pad_x + core_w;
            let more_x = (overflow > 0).then_some(x + more_gap);
            let total = x + if overflow > 0 { more_gap + more_w } else { 0.0 } + pad_x;
            (total, spans, more_x)
        }
        (WirelessBatteryAppearance::CompactColumns, _) => {
            let pad_x = 6.0_f32;
            let tile_w = match tier {
                WirelessBatterySizeTier::Medium => 34.0,
                _ => 31.0,
            };
            let mut x = pad_x;
            let mut spans = Vec::with_capacity(shown.len());
            for (slot, dev_idx) in shown.into_iter().enumerate() {
                if slot > 0 {
                    x += 3.0;
                }
                spans.push((dev_idx, x, tile_w));
                x += tile_w;
            }
            let more_x = (overflow > 0).then_some(x + more_gap);
            let total = x + if overflow > 0 { more_gap + more_w } else { 0.0 } + pad_x;
            (total, spans, more_x)
        }
        (WirelessBatteryAppearance::FilledCapsule, _) => {
            let pad_x = 5.0_f32;
            let gap = 4.0_f32;
            let mut x = pad_x;
            let mut spans = Vec::with_capacity(shown.len());
            for (slot, dev_idx) in shown.into_iter().enumerate() {
                if slot > 0 {
                    x += gap;
                }
                let dev = &devices[dev_idx];
                let base = if tier == WirelessBatterySizeTier::Medium {
                    62.0
                } else {
                    56.0
                };
                let badge_w = if dev.state.has_side_badge() {
                    12.0
                } else {
                    0.0
                };
                let tilde_w = if dev.state == WirelessChipState::Sleeping || dev.coarse {
                    6.0
                } else {
                    0.0
                };
                let crit_w = if dev.state == WirelessChipState::Critical {
                    3.0
                } else {
                    0.0
                };
                let tile_w = base + badge_w + tilde_w + crit_w;
                spans.push((dev_idx, x, tile_w));
                x += tile_w;
            }
            let more_x = (overflow > 0).then_some(x + more_gap);
            let total = x + if overflow > 0 { more_gap + more_w } else { 0.0 } + pad_x;
            (total, spans, more_x)
        }
    }
}

/// Width in pre-`fit` DIPs of the Wireless & Bluetooth Batteries dock chip.
#[must_use]
pub fn bluetooth_chip_width_dips(
    appearance: opentaskbar_core::settings::WirelessBatteryAppearance,
    tier: WirelessBatterySizeTier,
    devices: &[BluetoothChipDevice],
) -> f32 {
    bluetooth_chip_layout_dips(appearance, tier, devices).0
}

/// Index into `devices` under chip-relative `rel_x` DIPs, or `None` when empty.
#[must_use]
pub fn bluetooth_chip_tile_at(
    appearance: opentaskbar_core::settings::WirelessBatteryAppearance,
    tier: WirelessBatterySizeTier,
    devices: &[BluetoothChipDevice],
    rel_x: f32,
    rendered_width: f32,
) -> Option<usize> {
    let (natural_w, spans, _) = bluetooth_chip_layout_dips(appearance, tier, devices);
    if spans.is_empty() {
        return None;
    }
    let scale = if natural_w > 0.0 && rendered_width > 0.0 {
        rendered_width / natural_w
    } else {
        1.0
    };
    let x = rel_x / scale.max(0.1);
    for &(dev_idx, left, tile_w) in &spans {
        if x >= left && x <= left + tile_w {
            return Some(dev_idx);
        }
    }
    // x fell in a gap between tiles or past the last one: target the nearest
    // tile instead of always the last, so hovering a gap names the closer
    // device rather than the final one.
    let distance = |left: f32, tile_w: f32| -> f32 {
        if x < left {
            left - x
        } else if x > left + tile_w {
            x - (left + tile_w)
        } else {
            0.0
        }
    };
    spans
        .iter()
        .map(|&(dev_idx, left, tile_w)| (distance(left, tile_w), dev_idx))
        .min_by(|(da, _), (db, _)| da.partial_cmp(db).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(_, dev_idx)| dev_idx)
}

/// Additional chip data normally supplied by the dock's live caches.
pub enum ChipPaintData {
    Live,
    Media(MediaChipHint),
    Storage(HashMap<String, f32>),
    AwakeTransition(AwakeChipCrossfade),
    PowerModeTransition(PowerModeChipTransition),
    WirelessMotion(WirelessChipMotionState),
    ClockHand { lag_degrees: f32 },
}

#[cfg(test)]
mod count_chip_layout_tests {
    use super::*;

    fn synthetic_measure(text: &str, base_pt: f32, _bold: bool, _mono: bool) -> Option<f32> {
        let digit_w = (base_pt * 0.6).ceil();
        let width: f32 = text
            .chars()
            .map(|c| match c {
                '.' => (base_pt * 0.25).ceil(),
                ' ' => (base_pt * 0.3).ceil(),
                _ => digit_w,
            })
            .sum();
        Some(width)
    }

    #[test]
    fn compact_opencode_cache_tracks_the_last_reading_outside_the_pinned_period() {
        for appearance in opentaskbar_core::settings::OpenCodeAppearance::ALL {
            let key = |usage: Option<f32>| {
                let text = usage.map_or_else(
                    || "–".to_owned(),
                    |used| format_percent((used * 100.0).round() as u32),
                );
                let spec = WidgetChipSpec::AiOpenCode {
                    columns: vec![
                        ("5h".into(), "–".into(), None, (0, 0, 0), "–".into()),
                        ("7d".into(), text, usage, (0, 0, 0), "–".into()),
                    ],
                    appearance,
                    warning_threshold: 75,
                    show_reset: true,
                    compact: true,
                };
                assert_eq!(spec.empty_quota_provider().is_some(), usage.is_none());
                let mut key = String::new();
                spec.write_cache_key(&mut key);
                key
            };
            assert_ne!(key(None), key(Some(0.0)), "{appearance:?}");
            assert_eq!(key(Some(0.0)), key(Some(0.5)), "{appearance:?}");
        }
    }

    #[test]
    fn quota_collapses_only_when_all_periods_are_missing() {
        let make = |usage| WidgetChipSpec::AiOpenCode {
            columns: vec![
                ("5 sa".into(), "–".into(), None, (0, 0, 0), "–".into()),
                ("7 gün".into(), "%0".into(), usage, (0, 0, 0), "–".into()),
            ],
            appearance: opentaskbar_core::settings::OpenCodeAppearance::Bars,
            warning_threshold: 80,
            show_reset: true,
            compact: false,
        };
        let empty = make(None);
        let zero = make(Some(0.0));
        assert_eq!(empty.empty_quota_provider(), Some("aiusage_opencode"));
        assert_eq!(zero.empty_quota_provider(), None);
        assert!(
            empty.count_chip_width_with(synthetic_measure).unwrap()
                < zero.count_chip_width_with(synthetic_measure).unwrap()
        );
    }

    #[test]
    fn single_count_pill_grows_with_digits_and_keeps_equal_side_padding() {
        let values = ["0", "2", "10", "100", "728", "9999"];
        let mut widths = Vec::new();
        for val in values {
            let spec = WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::Star,
                primary: val.to_owned(),
                secondary: None,
                secondary_icon: None,
                secondary_positive: false,
                primary_mono: false,
                progress: None,
                heatmap_strip: None,
            };
            let text_w = synthetic_measure(val, 12.0, true, false).unwrap();
            let width = spec.count_chip_width_with(synthetic_measure).unwrap();
            let expected = DEV_PILL_PAD + DEV_PILL_ICON + DEV_PILL_ICON_GAP + text_w + DEV_PILL_PAD;
            assert!(
                (width - expected).abs() < 1e-4,
                "value {val}: {width} != {expected}"
            );
            let trailing = width - (DEV_PILL_PAD + DEV_PILL_ICON + DEV_PILL_ICON_GAP + text_w);
            assert!((trailing - DEV_PILL_PAD).abs() < 1e-4);
            widths.push(width);
        }
        // "0" == "2" < "10" < "100" == "728" < "9999"
        assert_eq!(widths[0], widths[1]);
        assert!(widths[1] < widths[2]);
        assert!(widths[2] < widths[3]);
        assert_eq!(widths[3], widths[4]);
        assert!(widths[4] < widths[5]);
    }

    #[test]
    fn dual_count_pr_issues_chip_grows_with_counts_and_keeps_equal_padding() {
        let pairs = [
            ("0", "2"),
            ("0", "10"),
            ("10", "100"),
            ("100", "728"),
            ("728", "9999"),
        ];
        let mut widths = Vec::new();
        for (prs, issues) in pairs {
            let spec = WidgetChipSpec::GitHubPrIssues {
                prs: prs.to_owned(),
                issues: issues.to_owned(),
                available: true,
                issues_muted: false,
            };
            let pr_w = synthetic_measure(prs, 12.0, true, false).unwrap();
            let issue_w = synthetic_measure(issues, 12.0, true, false).unwrap();
            let width = spec.count_chip_width_with(synthetic_measure).unwrap();
            let expected = PR_ISSUES_PAD
                + PR_ISSUES_ICON
                + PR_ISSUES_ICON_GAP
                + pr_w
                + PR_ISSUES_DIV_GAP
                + PR_ISSUES_DIV_WIDTH
                + PR_ISSUES_DIV_GAP
                + PR_ISSUES_ICON
                + PR_ISSUES_ICON_GAP
                + issue_w
                + PR_ISSUES_PAD;
            assert!((width - expected).abs() < 1e-4);

            let layout = pr_issues_chip_layout(width, pr_w, issue_w);
            assert_eq!(layout.logo_x, None);
            let leading = layout.pr_icon_x.0;
            let trailing = width - layout.issue_text_x.1;
            assert!((leading - PR_ISSUES_PAD).abs() < 1e-4);
            assert!((trailing - leading).abs() < 1e-4);
            // Divider sits symmetrically between the first count and second icon.
            let left_div_gap = layout.div_x - layout.pr_text_x.1;
            let right_div_gap = layout.issue_icon_x.0 - (layout.div_x + PR_ISSUES_DIV_WIDTH);
            assert!((left_div_gap - right_div_gap).abs() < 1e-4);
            widths.push(width);
        }
        for pair in widths.windows(2) {
            assert!(
                pair[0] < pair[1],
                "expected strictly growing widths: {widths:?}"
            );
        }
    }

    #[test]
    fn other_count_chips_size_to_measured_text_with_equal_padding() {
        // Dual-icon island pill
        let mut dual_widths = Vec::new();
        for (a, b) in [("0", "2"), ("10", "100"), ("728", "9999")] {
            let spec = WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::PullRequest,
                primary: a.to_owned(),
                secondary: Some(b.to_owned()),
                secondary_icon: Some(IslandDevIcon::Issue),
                secondary_positive: false,
                primary_mono: false,
                progress: None,
                heatmap_strip: None,
            };
            let aw = synthetic_measure(a, 12.0, true, false).unwrap();
            let bw = synthetic_measure(b, 12.0, true, false).unwrap();
            let width = spec.count_chip_width_with(synthetic_measure).unwrap();
            let layout = dev_pill_dual_layout(width, aw, bw);
            assert!(!layout.compact);
            assert!((layout.pri_icon_x.0 - DEV_PILL_DUAL_PAD).abs() < 1e-4);
            assert!(((width - layout.sec_text_x.1) - DEV_PILL_DUAL_PAD).abs() < 1e-4);
            dual_widths.push(width);
        }
        assert!(dual_widths[0] < dual_widths[1] && dual_widths[1] < dual_widths[2]);

        // Offline stream count chips
        let mut stream_widths = Vec::new();
        for val in ["0", "10", "728", "9999"] {
            let spec = WidgetChipSpec::Twitch {
                live_count: 0,
                configured: true,
                label: val.to_owned(),
                live: None,
            };
            let tw = synthetic_measure(val, 15.0, true, false).unwrap();
            let width = spec.count_chip_width_with(synthetic_measure).unwrap();
            let expected = STREAM_COUNT_PAD
                + STREAM_COUNT_ICON
                + STREAM_COUNT_ICON_GAP
                + tw
                + STREAM_COUNT_PAD;
            assert!((width - expected).abs() < 1e-4);
            stream_widths.push(width);
        }
        for pair in stream_widths.windows(2) {
            assert!(pair[0] < pair[1]);
        }

        // Audio volume chip
        let w_0 = WidgetChipSpec::Audio {
            volume: 0,
            muted: false,
        }
        .count_chip_width_with(synthetic_measure)
        .unwrap();
        let w_50 = WidgetChipSpec::Audio {
            volume: 50,
            muted: false,
        }
        .count_chip_width_with(synthetic_measure)
        .unwrap();
        let w_100 = WidgetChipSpec::Audio {
            volume: 100,
            muted: false,
        }
        .count_chip_width_with(synthetic_measure)
        .unwrap();
        assert!(w_0 < w_50 && w_50 < w_100);
    }

    #[test]
    fn cache_keys_ignore_unpainted_fields_for_netspeed_screen_time_and_opencode() {
        use opentaskbar_core::settings::{
            NetSpeedAppearance, OpenCodeAppearance, ScreenTimeChipStyle,
        };

        // NetSpeed Original invalidates on history changes when non-compact and ignores show_icon.
        let mut orig_a = WidgetChipSpec::NetSpeed {
            down: "12.4 MB/s".into(),
            up: "3.2 MB/s".into(),
            down_history: vec![0.1, 0.2],
            up_history: vec![0.3, 0.4],
            compact: false,
            appearance: NetSpeedAppearance::Original,
            show_icon: false,
            down_ratio: 0.25,
            up_ratio: 0.10,
            down_dominant: true,
        };
        let mut orig_b = orig_a.clone();
        if let WidgetChipSpec::NetSpeed { show_icon, .. } = &mut orig_b {
            *show_icon = true;
        }
        let (mut koa, mut kob) = (String::new(), String::new());
        orig_a.write_cache_key(&mut koa);
        orig_b.write_cache_key(&mut kob);
        assert_eq!(koa, kob);
        if let WidgetChipSpec::NetSpeed { down_history, .. } = &mut orig_b {
            *down_history = vec![0.9, 0.8];
        }
        orig_a.write_cache_key(&mut koa);
        orig_b.write_cache_key(&mut kob);
        assert_ne!(koa, kob);
        if let WidgetChipSpec::NetSpeed { compact, .. } = &mut orig_a {
            *compact = true;
        }
        if let WidgetChipSpec::NetSpeed { compact, .. } = &mut orig_b {
            *compact = true;
        }
        orig_a.write_cache_key(&mut koa);
        orig_b.write_cache_key(&mut kob);
        assert_eq!(koa, kob);

        // NetSpeed Stacked ignores history vectors and ratios when text is unchanged.
        let mut net_a = WidgetChipSpec::NetSpeed {
            down: "12.4 MB/s".into(),
            up: "3.2 MB/s".into(),
            down_history: vec![0.1, 0.2],
            up_history: vec![0.3, 0.4],
            compact: false,
            appearance: NetSpeedAppearance::Stacked,
            show_icon: true,
            down_ratio: 0.25,
            up_ratio: 0.10,
            down_dominant: true,
        };
        let mut net_b = net_a.clone();
        if let WidgetChipSpec::NetSpeed {
            down_history,
            down_ratio,
            down_dominant,
            ..
        } = &mut net_b
        {
            *down_history = vec![0.9, 0.8, 0.7];
            *down_ratio = 0.99;
            *down_dominant = false;
        }
        let (mut ka, mut kb) = (String::new(), String::new());
        net_a.write_cache_key(&mut ka);
        net_b.write_cache_key(&mut kb);
        assert_eq!(ka, kb);

        // NetSpeed DirectionBars invalidates when ratio changes materially, not on history alone.
        if let WidgetChipSpec::NetSpeed { appearance, .. } = &mut net_a {
            *appearance = NetSpeedAppearance::DirectionBars;
        }
        if let WidgetChipSpec::NetSpeed { appearance, .. } = &mut net_b {
            *appearance = NetSpeedAppearance::DirectionBars;
        }
        net_a.write_cache_key(&mut ka);
        net_b.write_cache_key(&mut kb);
        assert_ne!(ka, kb);

        // ScreenTime TimeOnly ignores top_apps, revision, and goal_ratio_permille.
        let st_a = WidgetChipSpec::ScreenTime {
            style: ScreenTimeChipStyle::TimeOnly,
            total: "2h 15m".into(),
            secondary: "".into(),
            goal_ratio_permille: 300,
            paused: false,
            top_apps: Arc::default(),
            revision: 1,
        };
        let st_b = WidgetChipSpec::ScreenTime {
            style: ScreenTimeChipStyle::TimeOnly,
            total: "2h 15m".into(),
            secondary: "".into(),
            goal_ratio_permille: 800,
            paused: false,
            top_apps: Arc::from([ScreenTimeChipApp {
                exe_key: "code.exe".into(),
                display_name: "VS Code".into(),
                icon: None,
                seconds: 1200,
            }]),
            revision: 99,
        };
        st_a.write_cache_key(&mut ka);
        st_b.write_cache_key(&mut kb);
        assert_eq!(ka, kb);

        // ScreenTime IconsOnly sizes strictly to loaded icons and ignores total text.
        assert_eq!(
            screen_time_chip_width_for_style(ScreenTimeChipStyle::IconsOnly, 0, 80.0, 40.0),
            SCREEN_TIME_PILL_PAD + SCREEN_TIME_PILL_EMPTY_ICON + SCREEN_TIME_PILL_PAD
        );
        assert_eq!(
            screen_time_chip_width_for_style(ScreenTimeChipStyle::IconsOnly, 1, 80.0, 40.0),
            SCREEN_TIME_PILL_PAD + SCREEN_TIME_PILL_ICON + SCREEN_TIME_PILL_PAD
        );
        assert_eq!(
            screen_time_chip_width_for_style(ScreenTimeChipStyle::IconsOnly, 2, 80.0, 40.0),
            SCREEN_TIME_PILL_PAD
                + SCREEN_TIME_PILL_ICON
                + SCREEN_TIME_PILL_STEP
                + SCREEN_TIME_PILL_PAD
        );
        assert_eq!(
            screen_time_chip_width_for_style(ScreenTimeChipStyle::IconsOnly, 3, 80.0, 40.0),
            SCREEN_TIME_PILL_PAD
                + SCREEN_TIME_PILL_ICON
                + 2.0 * SCREEN_TIME_PILL_STEP
                + SCREEN_TIME_PILL_PAD
        );
        assert_eq!(
            screen_time_chip_width_for_style(ScreenTimeChipStyle::IconsOnly, 5, 80.0, 40.0),
            screen_time_chip_width_for_style(ScreenTimeChipStyle::IconsOnly, 3, 0.0, 0.0)
        );
        let mk_icon_app = |key: &str, has_icon: bool| ScreenTimeChipApp {
            exe_key: key.into(),
            display_name: key.into(),
            icon: has_icon.then(|| (1, 1, Arc::from([255u8; 4]))),
            seconds: 600,
        };
        let io_none = WidgetChipSpec::ScreenTime {
            style: ScreenTimeChipStyle::IconsOnly,
            total: "9h 59m".into(),
            secondary: "".into(),
            goal_ratio_permille: 500,
            paused: false,
            top_apps: Arc::from([mk_icon_app("a.exe", false)]),
            revision: 1,
        };
        let io_two = WidgetChipSpec::ScreenTime {
            style: ScreenTimeChipStyle::IconsOnly,
            total: "0m".into(),
            secondary: "".into(),
            goal_ratio_permille: 100,
            paused: false,
            top_apps: Arc::from([
                mk_icon_app("a.exe", true),
                mk_icon_app("b.exe", false),
                mk_icon_app("c.exe", true),
            ]),
            revision: 2,
        };
        let measure_fails = |_: &str, _: f32, _: bool, _: bool| -> Option<f32> {
            panic!("IconsOnly must not measure text");
        };
        assert_eq!(
            io_none.count_chip_width_with(measure_fails),
            Some(screen_time_chip_width_for_style(
                ScreenTimeChipStyle::IconsOnly,
                0,
                0.0,
                0.0
            ))
        );
        assert_eq!(
            io_two.count_chip_width_with(measure_fails),
            Some(screen_time_chip_width_for_style(
                ScreenTimeChipStyle::IconsOnly,
                2,
                0.0,
                0.0
            ))
        );
        let io_none_alt = WidgetChipSpec::ScreenTime {
            style: ScreenTimeChipStyle::IconsOnly,
            total: "0m".into(),
            secondary: "".into(),
            goal_ratio_permille: 900,
            paused: false,
            top_apps: Arc::default(),
            revision: 9,
        };
        io_none.write_cache_key(&mut ka);
        io_none_alt.write_cache_key(&mut kb);
        assert_eq!(ka, kb);
        io_two.write_cache_key(&mut kb);
        assert_ne!(ka, kb);

        // AiOpenCode with show_reset=false ignores ticking reset_txt.
        let oc_a = WidgetChipSpec::AiOpenCode {
            columns: vec![
                (
                    "5h".into(),
                    "82%".into(),
                    Some(0.82),
                    (1, 2, 3),
                    "1h 42m".into(),
                ),
                (
                    "7d".into(),
                    "54%".into(),
                    Some(0.54),
                    (4, 5, 6),
                    "4d 11h".into(),
                ),
            ],
            appearance: OpenCodeAppearance::Bars,
            warning_threshold: 75,
            show_reset: false,
            compact: false,
        };
        let oc_b = WidgetChipSpec::AiOpenCode {
            columns: vec![
                (
                    "5h".into(),
                    "82%".into(),
                    Some(0.82),
                    (1, 2, 3),
                    "1h 41m".into(),
                ),
                (
                    "7d".into(),
                    "54%".into(),
                    Some(0.54),
                    (4, 5, 6),
                    "4d 10h".into(),
                ),
            ],
            appearance: OpenCodeAppearance::Bars,
            warning_threshold: 75,
            show_reset: false,
            compact: false,
        };
        oc_a.write_cache_key(&mut ka);
        oc_b.write_cache_key(&mut kb);
        assert_eq!(ka, kb);
    }

    #[test]
    fn media_cache_key_invalidates_on_style_width_and_adaptive_changes() {
        use opentaskbar_core::settings::{MediaChipStyle, MediaTitleWidth};
        let spec = WidgetChipSpec::Media {
            title: "Track".into(),
            artist: "Artist".into(),
            position_text: "1:00".into(),
            duration_text: "3:00".into(),
            progress: 0.33,
        };
        let key_for = |hint: MediaChipHint| {
            set_chip_media_hint(hint);
            let mut out = String::new();
            spec.write_cache_key(&mut out);
            out
        };
        let base = MediaChipHint {
            has_media: true,
            playing: true,
            progress: 0.33,
            style: MediaChipStyle::Original,
            title_width: MediaTitleWidth::Standard,
            adaptive_bg_enabled: true,
            color_intensity: 100,
            ..Default::default()
        };
        let k_orig = key_for(base.clone());
        let k_ring = key_for(MediaChipHint {
            style: MediaChipStyle::CoverRing,
            ..base.clone()
        });
        let k_wide = key_for(MediaChipHint {
            style: MediaChipStyle::CoverRing,
            title_width: MediaTitleWidth::Wide,
            ..base.clone()
        });
        let k_intensity = key_for(MediaChipHint {
            style: MediaChipStyle::CoverRing,
            title_width: MediaTitleWidth::Wide,
            color_intensity: 35,
            ..base.clone()
        });
        let k_progress = key_for(MediaChipHint {
            progress_accent: Some((10, 20, 30)),
            ..base
        });
        assert_ne!(k_orig, k_progress);
        assert_ne!(k_orig, k_ring);
        assert_ne!(k_ring, k_wide);
        assert_ne!(k_wide, k_intensity);
    }

    #[test]
    fn wireless_battery_appearances_layout_fallbacks_and_priority_order() {
        use opentaskbar_core::settings::WirelessBatteryAppearance;
        use opentaskbar_widgets::telemetry::BluetoothDeviceKind;

        let devs = vec![
            BluetoothChipDevice::simple(
                "mouse",
                "Wireless Mouse",
                BluetoothDeviceKind::Mouse,
                84,
                WirelessChipState::Normal,
            ),
            BluetoothChipDevice::simple(
                "headset",
                "Wireless Headset",
                BluetoothDeviceKind::Headphones,
                16,
                WirelessChipState::Low,
            ),
            BluetoothChipDevice::simple(
                "kbd",
                "Wireless Keyboard",
                BluetoothDeviceKind::Keyboard,
                68,
                WirelessChipState::Charging,
            ),
            BluetoothChipDevice::simple(
                "pad",
                "Game Controller",
                BluetoothDeviceKind::Gamepad,
                8,
                WirelessChipState::Critical,
            ),
            BluetoothChipDevice::simple(
                "sleep",
                "Secondary Mouse",
                BluetoothDeviceKind::Mouse,
                54,
                WirelessChipState::Sleeping,
            ),
        ];

        // Priority order for SingleFocus puts Critical > Low > Charging > Normal > Sleeping.
        let order = bluetooth_priority_order(&devs);
        assert_eq!(order, vec![3, 1, 2, 0, 4]);

        // Classic matches legacy width (max 3 tiles: 3 * 74 + 14 = 236).
        assert_eq!(
            bluetooth_chip_width_dips(
                WirelessBatteryAppearance::Classic,
                WirelessBatterySizeTier::Compact,
                &devs
            ),
            236.0
        );

        // RingPercent shows 4 tiles + overflow at 48/40 px, and falls back to 6 ring-only tiles at 32 px.
        let (shown_48, over_48, alert_48) = bluetooth_visible_selection(
            WirelessBatteryAppearance::RingPercent,
            WirelessBatterySizeTier::Compact,
            &devs,
        );
        assert_eq!(shown_48.len(), 4);
        assert_eq!(over_48, 1);
        assert_eq!(alert_48, None);

        let (shown_32, over_32, _) = bluetooth_visible_selection(
            WirelessBatteryAppearance::RingPercent,
            WirelessBatterySizeTier::ExtraSmall,
            &devs,
        );
        assert_eq!(shown_32.len(), 5);
        assert_eq!(over_32, 0);

        // SingleFocus picks the critical controller as hero and exposes +4 overflow.
        let (shown_f, over_f, alert_f) = bluetooth_visible_selection(
            WirelessBatteryAppearance::SingleFocus,
            WirelessBatterySizeTier::Compact,
            &devs,
        );
        assert_eq!(shown_f, vec![3]);
        assert_eq!(over_f, 4);
        assert_eq!(alert_f, Some(WirelessChipState::Low));

        // Hit-testing maps positions across every appearance.
        for ap in WirelessBatteryAppearance::ALL {
            let (w, spans, _) =
                bluetooth_chip_layout_dips(ap, WirelessBatterySizeTier::Compact, &devs);
            assert!(w > 0.0);
            for &(dev_idx, left, tile_w) in &spans {
                assert_eq!(
                    bluetooth_chip_tile_at(
                        ap,
                        WirelessBatterySizeTier::Compact,
                        &devs,
                        left + tile_w * 0.5,
                        w
                    ),
                    Some(dev_idx)
                );
            }
        }
    }

    #[test]
    fn classic_reports_overflow_beyond_three_tiles() {
        use opentaskbar_core::settings::WirelessBatteryAppearance;
        use opentaskbar_widgets::telemetry::BluetoothDeviceKind;

        let devs = vec![
            BluetoothChipDevice::simple(
                "a",
                "Mouse",
                BluetoothDeviceKind::Mouse,
                80,
                WirelessChipState::Normal,
            ),
            BluetoothChipDevice::simple(
                "b",
                "Headset",
                BluetoothDeviceKind::Headphones,
                70,
                WirelessChipState::Normal,
            ),
            BluetoothChipDevice::simple(
                "c",
                "Keyboard",
                BluetoothDeviceKind::Keyboard,
                60,
                WirelessChipState::Normal,
            ),
            BluetoothChipDevice::simple(
                "d",
                "Pad",
                BluetoothDeviceKind::Gamepad,
                8,
                WirelessChipState::Critical,
            ),
        ];

        // Regression: Classic used to hardcode `(shown, 0, None)`, silently
        // capping at three tiles. The fourth device now surfaces as overflow
        // and its critical state as the alert.
        let (shown, overflow, alert) = bluetooth_visible_selection(
            WirelessBatteryAppearance::Classic,
            WirelessBatterySizeTier::Compact,
            &devs,
        );
        assert_eq!(shown, vec![0, 1, 2]);
        assert_eq!(overflow, 1);
        assert_eq!(alert, Some(WirelessChipState::Critical));

        // Three or fewer connected devices keep the legacy silent cap.
        let (shown, overflow, alert) = bluetooth_visible_selection(
            WirelessBatteryAppearance::Classic,
            WirelessBatterySizeTier::Compact,
            &devs[..3],
        );
        assert_eq!(shown, vec![0, 1, 2]);
        assert_eq!(overflow, 0);
        assert_eq!(alert, None);
    }

    #[test]
    fn tile_hit_test_targets_the_nearest_tile_in_a_gap() {
        use opentaskbar_core::settings::WirelessBatteryAppearance;
        use opentaskbar_widgets::telemetry::BluetoothDeviceKind;

        let devs = vec![
            BluetoothChipDevice::simple(
                "a",
                "Mouse",
                BluetoothDeviceKind::Mouse,
                80,
                WirelessChipState::Normal,
            ),
            BluetoothChipDevice::simple(
                "b",
                "Headset",
                BluetoothDeviceKind::Headphones,
                70,
                WirelessChipState::Normal,
            ),
            BluetoothChipDevice::simple(
                "c",
                "Keyboard",
                BluetoothDeviceKind::Keyboard,
                60,
                WirelessChipState::Normal,
            ),
        ];
        let (w, spans, _) = bluetooth_chip_layout_dips(
            WirelessBatteryAppearance::Ring,
            WirelessBatterySizeTier::Compact,
            &devs,
        );
        assert_eq!(spans.len(), 3);
        // Regression: a click in the gap between tiles used to resolve to the
        // last tile; it now names the closer device.
        let (_, first_left, first_w) = spans[0];
        let (_, second_left, _) = spans[1];
        let gap_x = (first_left + first_w + second_left) / 2.0 + 1.0;
        assert_eq!(
            bluetooth_chip_tile_at(
                WirelessBatteryAppearance::Ring,
                WirelessBatterySizeTier::Compact,
                &devs,
                gap_x,
                w
            ),
            Some(1)
        );
        // Past the last tile still resolves to the last device.
        assert_eq!(
            bluetooth_chip_tile_at(
                WirelessBatteryAppearance::Ring,
                WirelessBatterySizeTier::Compact,
                &devs,
                w + 50.0,
                w
            ),
            Some(2)
        );
    }

    #[test]
    fn clock_cache_key_changes_with_second_and_font() {
        let make = |second: Option<u8>, font: Option<&str>| {
            let spec = WidgetChipSpec::Clock {
                layout: opentaskbar_core::settings::ClockDateLayout::Beside,
                appearance: opentaskbar_core::settings::ClockAppearance::AnalogDial,
                sky_time: crate::atmosphere::SkyTime::from_minutes(10 * 60),
                time: "10:00".to_owned(),
                date: "24 Dec".to_owned(),
                weekday: "Thu".to_owned(),
                hour: 10,
                minute: 0,
                second,
                day: 24,
                month_short: "Dec".to_owned(),
                weekday_full: "Thursday".to_owned(),
                year: 2026,
                tz_label: "UTC+0".to_owned(),
                numeric_date: false,
                font: font.map(str::to_owned),
            };
            let mut key = String::new();
            spec.write_cache_key(&mut key);
            key
        };

        assert_ne!(make(None, None), make(Some(0), None));
        assert_ne!(make(Some(12), None), make(Some(13), None));
        assert_ne!(make(None, None), make(None, Some("Consolas")));
        assert_ne!(make(None, Some("Consolas")), make(None, Some("Georgia")));
        assert_eq!(
            make(Some(30), Some("Consolas")),
            make(Some(30), Some("Consolas"))
        );
    }
}
