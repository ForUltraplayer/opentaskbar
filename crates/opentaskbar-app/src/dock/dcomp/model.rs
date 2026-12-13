// Legacy Win32/DirectComposition/GPUI FFI glue; new unsafe blocks must carry SAFETY comments.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::semicolon_if_nothing_returned)]
use crate::dock::dcomp::*;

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
    pub(crate) const fn factor(self) -> f32 {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandButton {
    Prev,
    Next,
    Expand,
    /// Pin toggle mirrored opposite the expand chevron: a pinned island never auto-collapses.
    Pin,
    /// Clickable page indicator dot (absolute page index).
    Dot(u8),
}

/// Hit-tested buttons of the transient island overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandOverlayButton {
    /// Notification pill `×`.
    Dismiss,
}

impl IslandOverlayButton {
    pub fn label(self) -> String {
        match self {
            Self::Dismiss => String::new(),
        }
    }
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

pub(crate) const GLASS_CHIP_RADIUS_DIPS: f32 = 12.0;

impl ChipChrome {
    pub(crate) fn for_dock(settings: &opentaskbar_core::settings::DockSettings) -> Self {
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

/// Theme-pack widget card overrides resolved once per chip render. `None` fields keep
/// the stock frosted recipe for that layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemedChipCard {
    pub(crate) fill: Option<design::tokens::Rgba>,
    pub(crate) hover: Option<design::tokens::Rgba>,
    pub(crate) pressed: Option<design::tokens::Rgba>,
    pub(crate) stroke: Option<design::tokens::Rgba>,
    pub(crate) radius: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChipCardStyle {
    pub(crate) chrome: ChipChrome,
    pub(crate) orientation: ChipCardOrientation,
    pub(crate) themed: Option<ThemedChipCard>,
    pub(crate) surface: design::theme::SurfaceStyle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChipCardOrientation {
    Horizontal,
    Vertical,
}

impl ChipCardStyle {
    pub(crate) fn resolve(chrome: ChipChrome) -> Self {
        Self::resolve_for(chrome, ChipCardOrientation::Horizontal)
    }

    pub(crate) fn resolve_vertical(chrome: ChipChrome) -> Self {
        Self::resolve_for(chrome, ChipCardOrientation::Vertical)
    }

    fn resolve_for(chrome: ChipChrome, orientation: ChipCardOrientation) -> Self {
        let themed = if design::theme::has_active_theme_customization() {
            let card = ThemedChipCard {
                fill: custom_token_rgba(&["DockWidgetSurface", "WidgetCard"]),
                hover: custom_token_rgba(&["WidgetCardHover"]),
                pressed: custom_token_rgba(&["WidgetCardPressed"]),
                stroke: custom_token_rgba(&["WidgetCardStroke"]),
                radius: custom_token_radius(&["DockWidgetRadius"]),
            };
            let any = card.fill.is_some()
                || card.hover.is_some()
                || card.pressed.is_some()
                || card.stroke.is_some()
                || card.radius.is_some();
            any.then_some(card)
        } else {
            None
        };
        Self {
            chrome,
            orientation,
            themed,
            surface: design::theme::ThemeManager::get_surface(design::theme::SurfaceKind::Widget),
        }
    }

    pub(crate) fn radius(&self, height: f32) -> f32 {
        use opentaskbar_core::settings::SurfaceBackground;

        if self.orientation == ChipCardOrientation::Vertical {
            return self
                .themed
                .and_then(|theme| theme.radius)
                .unwrap_or(9.0)
                .min(height * 0.5);
        }

        if matches!(
            self.surface.background,
            SurfaceBackground::Solid | SurfaceBackground::TrueBlack
        ) {
            island_geo::CHIP_RADIUS_DIPS
        } else if let Some(theme) = self.themed {
            theme
                .radius
                .unwrap_or(island_geo::CHIP_RADIUS_DIPS)
                .min(height * 0.5)
        } else {
            island_geo::CHIP_RADIUS_DIPS
        }
    }
}

pub(crate) fn live_chip_radius(chrome: ChipChrome, vertical: bool, height: f32) -> f32 {
    if vertical {
        return ChipCardStyle::resolve_vertical(chrome).radius(height);
    }
    match chrome {
        ChipChrome::Bare | ChipChrome::FrostedPill => height * 0.5,
        ChipChrome::Glass => GLASS_CHIP_RADIUS_DIPS.min(height * 0.5),
        ChipChrome::Card => preview_chip_radius(height),
    }
}

pub fn preview_chip_radius(height: f32) -> f32 {
    ChipCardStyle::resolve(ChipChrome::Card).radius(height)
}

/// First visible colour carried by a theme-pack / editor override token. The stock
/// `base` and `windows` layers are ignored so Windows Default keeps its own recipe.
pub fn custom_token_rgba(keys: &[&str]) -> Option<design::tokens::Rgba> {
    keys.iter().find_map(|key| {
        design::theme::resolve_custom_token(key)
            .as_ref()
            .and_then(design::theme::token_rgba)
            .filter(|rgba| rgba.a > 0)
    })
}

/// Uniform corner radius (DIP) carried by a theme-pack / editor override token.
pub fn custom_token_radius(keys: &[&str]) -> Option<f32> {
    keys.iter().find_map(|key| {
        let value = match design::theme::resolve_custom_token(key)? {
            design::tokens::TokenValue::CornerRadius(corner) => corner.top_left as f32,
            design::tokens::TokenValue::Double(value) => value as f32,
            _ => return None,
        };
        (value.is_finite() && value >= 0.0).then_some(value.min(64.0))
    })
}

/// Gradient stops for the Start button Windows logo when a theme pack or editor
/// override defines `WindowsLogoBrush`; `None` keeps the stock sky-to-azure logo.
pub fn themed_windows_logo_stops() -> Option<Vec<D2D1_GRADIENT_STOP>> {
    if !design::theme::has_active_theme_customization() {
        return None;
    }
    let stop = |color: design::tokens::Rgba, position: f32| D2D1_GRADIENT_STOP {
        position,
        color: color_rgba(color.r, color.g, color.b, f32::from(color.a) / 255.0),
    };
    let stops: Vec<D2D1_GRADIENT_STOP> =
        match design::theme::resolve_custom_token("WindowsLogoBrush")? {
            design::tokens::TokenValue::Solid(color) | design::tokens::TokenValue::Color(color) => {
                vec![stop(color, 0.0), stop(color, 1.0)]
            }
            design::tokens::TokenValue::Gradient(gradient) => gradient
                .stops
                .iter()
                .map(|s| stop(s.color, s.position.clamp(0.0, 1.0) as f32))
                .collect(),
            design::tokens::TokenValue::RadialGradient(gradient) => gradient
                .stops
                .iter()
                .map(|s| stop(s.color, s.position.clamp(0.0, 1.0) as f32))
                .collect(),
            _ => return None,
        };
    (!stops.is_empty() && stops.iter().any(|s| s.color.a > 0.0)).then_some(stops)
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

/// Exact reference 1-to-1 dock widget specs ported from `Widgets/*.xaml` and `Widgets/*.cs`.
#[derive(Clone, Debug)]
pub enum WidgetChipSpec {
    /// Dynamic Island capsule of a productivity widget (World Clock, Sticky Notes,
    /// Clipboard History, Keep Awake).
    IslandProductivity(crate::widgets::island_productivity::ProductivityChip),
    /// Clock chip with configurable date position and localized text.
    Clock {
        layout: opentaskbar_core::settings::ClockDateLayout,
        sky_time: crate::dock::dynamic_island::SkyTime,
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
        mood: crate::widgets::CaffeineMood,
        label: String,
        remaining: Option<String>,
        keep_display: bool,
    },
    /// `WeatherWidget.cs`: `[Icon 20px] [18px Bold Temp] [Place / Condition] | [Today / High/Low]` or unavailable text
    Weather {
        sky_time: crate::dock::dynamic_island::SkyTime,
        available: bool,
        icon_only: bool,
        icon_color: Rgb,
        kind: crate::widgets::WeatherKind,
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
        period: Option<crate::widgets::telemetry::PrayerPeriod>,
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
        trend: crate::widgets::telemetry::MarketTrend,
        symbol: String,
        price: String,
        delta: String,
        status: Option<String>,
    },
    /// `DayProgressWidget.cs`: `[22px RingMeter (WidgetBlue)] [13px SemiBold %] [11.5px "day"]`
    DayProgress {
        ratio: f32,
        percent: String,
        unit: String,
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
            crate::widgets::telemetry::BluetoothDeviceKind,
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
        provider: crate::widgets::telemetry::EmailProvider,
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
        percent: crate::widgets::telemetry::AiPercentMode,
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
        live: Option<crate::widgets::LiveChannelPill>,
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
        playback: Option<crate::widgets::VideoPlaybackPill>,
        /// A matched video can have artwork even without a seekable timeline.
        ambient: Option<crate::widgets::LiveAmbient>,
    },
    /// Minimal social follower counter pill (Pack 8: Twitch, Kick, YouTube, Instagram, X).
    /// Supports both single-metric (`@handle · 48.2K`) and dual-metric (`@handle · 312 Following | 18.9K Followers`).
    SocialFollowers {
        widget_id: &'static str,
        platform: crate::widgets::telemetry::SocialFollowerPlatform,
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
        live: Option<crate::widgets::LiveChannelPill>,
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
    /// GitHub PR & Issues: `[GitHub icon] [PR icon + count] | [Issue icon + count]`.
    GitHubPrIssues {
        prs: String,
        issues: String,
        available: bool,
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
        palette: design::HeatmapPalette,
        /// 30 recent days (oldest to newest), intensity level `0..=4`.
        cells: [u8; 30],
        /// Fallback detail lines for Dynamic Island when expanded.
        summary_lines: Vec<(String, String)>,
    },
    /// Calendar & Next Meeting atmospheric chip.
    Calendar {
        available: bool,
        mood: crate::widgets::telemetry::CalendarMood,
        primary: String,
        secondary: String,
        has_meeting_link: bool,
    },
    /// Clean 48px-style Dynamic Island compact pill for Developer & Analytics widgets:
    /// left-aligned monochrome vector mark + pure tabular data, zero filler or chevrons.
    IslandDevPill {
        icon: crate::widgets::IslandDevIcon,
        primary: String,
        secondary: Option<String>,
        secondary_positive: bool,
        primary_mono: bool,
        progress: Option<f32>,
        heatmap_strip: Option<[u8; 14]>,
    },
}

pub type AiQuotaRow = (String, Option<f32>, Rgb, String);

pub(crate) fn email_count_label(count: Option<u32>) -> String {
    count.map_or_else(|| "—".to_owned(), |n| n.to_string())
}

impl WidgetChipSpec {
    pub fn atmosphere(&self) -> Option<crate::dock::dynamic_island::SurfaceAtmosphere> {
        use crate::dock::dynamic_island::{AnalyticsAtmosphereKind, SurfaceAtmosphere};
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
    pub(crate) fn live_ambient(&self) -> Option<crate::widgets::LiveAmbient> {
        match self {
            Self::Twitch {
                live: Some(pill), ..
            }
            | Self::Kick {
                live: Some(pill), ..
            } => Some(crate::widgets::LiveAmbient {
                palette: pill.ambient,
                playing: true,
            }),
            Self::Social { ambient, .. } => *ambient,
            _ => None,
        }
    }

    pub(crate) fn write_dock_surface_key(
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
        ) && let Some(colors) = crate::platform::win32::forced_window_colors()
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
                    let (is_break, ratio) = crate::widgets::chip_focus_hint();
                    let _ = write!(out, "|fb={}:r={}", is_break, (ratio * 100.0).round() as u32);
                } else if !text.contains('.') {
                    let r = crate::widgets::chip_countdown_ratio();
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
                let hint = crate::widgets::chip_media_hint();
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
                    let r = crate::widgets::chip_storage_ratio(letter)
                        .map_or(255u32, |v| (v * 100.0).round() as u32);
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
        // New keys are listed in the WS-C handoff; WS-F adds them to all locale catalogs.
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
                line(
                    "WidgetDetailCharge",
                    crate::widgets::format_percent(*percent),
                ),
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
                            crate::widgets::telemetry::bluetooth_kind_label(*kind),
                            crate::widgets::format_percent(*percent)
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
                line("Volume", crate::widgets::format_percent(*volume)),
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
                    percent.map_or_else(
                        || "—".to_owned(),
                        |p| crate::widgets::format_percent(u32::from(p)),
                    ),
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
                            crate::widgets::format_percent(
                                (design::remaining_quota_ratio(value) * 100.0).round() as u32,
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
                            crate::widgets::telemetry::format_kick_count(*primary_viewers)
                        )
                    } else {
                        loc::t_fmt("KickLiveNow", &[&live_count.to_string()])
                    }
                } else if *channel_count == 1
                    && let Some(followers) = *primary_followers
                {
                    loc::t_fmt(
                        "KickFollowers",
                        &[&crate::widgets::telemetry::format_kick_count(followers)],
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellGlyph {
    Start,
    Search,
    TaskView,
    TrayChevron,
    RecycleBinEmpty,
    RecycleBinFull,
}

#[derive(Default)]
pub struct NodeState {
    pub(crate) matrix: Cell<Option<[f32; 7]>>,
    pub(crate) alpha: Cell<Option<f32>>,
    pub(crate) content: Cell<Option<usize>>,
    pub(crate) clip: Cell<Option<usize>>,
}
pub struct ClipState {
    pub(crate) dirty: Weak<Cell<bool>>,
    pub(crate) bounds: [Option<f32>; 4],
    pub(crate) radii: [Option<f32>; 8],
}
pub fn update_clip_value(
    state: &mut Option<&mut ClipState>,
    slot: impl Fn(&mut ClipState) -> &mut Option<f32>,
    value: f32,
    submit: impl FnOnce(f32) -> Result<()>,
) {
    if !value.is_finite() {
        return;
    }
    if let Some(s) = state.as_deref_mut() {
        if *slot(s) != Some(value) && submit(value).is_ok() {
            *slot(s) = Some(value);
            if let Some(dirty) = s.dirty.upgrade() {
                dirty.set(true);
            }
        }
    } else {
        let _ = submit(value);
    }
}

#[derive(Clone)]
pub struct VisualNode {
    pub visual: IDCompositionVisual,
    pub transform: IDCompositionMatrixTransform,
    pub(crate) dirty: Rc<Cell<bool>>,
    pub(crate) state: Rc<NodeState>,
    pub(crate) opacity: Option<IDCompositionVisual3>,
}

/// `[M11, M12, M21, M22, M31, M32]` of a scale, then a translation, then a turn
/// of `angle_degrees` about `center` (row vectors, as Direct2D uses them).
pub fn rotated_matrix(
    sx: f32,
    sy: f32,
    tx: f32,
    ty: f32,
    angle_degrees: f32,
    center: (f32, f32),
) -> [f32; 6] {
    if angle_degrees == 0.0 {
        return [sx, 0.0, 0.0, sy, tx, ty];
    }
    let (sin, cos) = angle_degrees.to_radians().sin_cos();
    let (dx, dy) = (tx - center.0, ty - center.1);
    [
        sx * cos,
        sx * sin,
        -sy * sin,
        sy * cos,
        center.0 + dx * cos - dy * sin,
        center.1 + dx * sin + dy * cos,
    ]
}

impl VisualNode {
    pub fn set_transform(&self, sx: f32, sy: f32, tx: f32, ty: f32) {
        self.set_rotated_transform(sx, sy, tx, ty, 0.0, (0.0, 0.0));
    }

    /// Scales and positions the surface, then turns it `angle_degrees` about
    /// `center` (parent pixels).
    pub fn set_rotated_transform(
        &self,
        sx: f32,
        sy: f32,
        tx: f32,
        ty: f32,
        angle_degrees: f32,
        center: (f32, f32),
    ) {
        if ![sx, sy, tx, ty, angle_degrees, center.0, center.1]
            .iter()
            .all(|n| n.is_finite())
        {
            return;
        }
        let (sx, sy) = (sx.max(0.0), sy.max(0.0));
        // An upright node does not depend on the centre.
        let upright = angle_degrees.rem_euclid(360.0) == 0.0;
        let (angle, center) = if upright {
            (0.0, (0.0, 0.0))
        } else {
            (angle_degrees, center)
        };
        let key = [sx, sy, tx, ty, angle, center.0, center.1];
        if self.state.matrix.get() == Some(key) {
            return;
        }
        let [m11, m12, m21, m22, m31, m32] = rotated_matrix(sx, sy, tx, ty, angle, center);
        let mat = Matrix3x2 {
            M11: m11,
            M12: m12,
            M21: m21,
            M22: m22,
            M31: m31,
            M32: m32,
        };
        // SAFETY: `self.transform` is a live COM object owned by the UI thread.
        unsafe {
            if self.transform.SetMatrix(&mat).is_ok() {
                self.state.matrix.set(Some(key));
                self.dirty.set(true);
            }
        }
    }

    /// Positions a surface using scale and pixel translation and updates its opacity.
    pub fn set_rect_and_opacity(&self, sx: f32, sy: f32, tx: f32, ty: f32, opacity: f32) {
        self.set_transform(sx, sy, tx, ty);
        self.set_opacity(opacity);
    }
    pub fn hide(&self) {
        self.set_transform(0.0, 0.0, -10000.0, -10000.0);
    }

    pub fn set_content(&self, surface: Option<&IDCompositionSurface>) {
        let _ = self.try_set_content(surface);
    }
    pub fn try_set_content(&self, surface: Option<&IDCompositionSurface>) -> Result<()> {
        // SAFETY: `self.visual` is a live COM object owned by the UI thread.
        unsafe {
            let key = surface.map_or(0, |s| s.as_raw() as usize);
            if self.state.content.get() == Some(key) {
                return Ok(());
            }
            match surface {
                Some(s) => self.visual.SetContent(s),
                None => self.visual.SetContent(None),
            }?;
            self.state.content.set(Some(key));
            self.dirty.set(true);
            Ok(())
        }
    }

    pub fn set_opacity(&self, opacity: f32) {
        if !opacity.is_finite() {
            return;
        }
        let opacity = opacity.clamp(0.0, 1.0);
        if self.state.alpha.get() == Some(opacity) {
            return;
        }
        if let Some(visual) = &self.opacity {
            // SAFETY: The visual belongs to the UI thread and opacity is normalized by the caller.
            unsafe {
                if visual.SetOpacity2(opacity).is_ok() {
                    self.state.alpha.set(Some(opacity));
                    self.dirty.set(true);
                }
            }
        }
    }

    pub fn set_clip(&self, clip: &IDCompositionRectangleClip) {
        unsafe {
            let key = clip.as_raw() as usize;
            if self.state.clip.get() != Some(key) && self.visual.SetClip(clip).is_ok() {
                self.state.clip.set(Some(key));
                self.dirty.set(true);
            }
        }
    }

    pub fn remove_all_children(&self) {
        unsafe {
            if self.visual.RemoveAllVisuals().is_ok() {
                self.dirty.set(true);
            }
        }
    }

    pub fn add_child(&self, child: &VisualNode) {
        unsafe {
            if self.visual.AddVisual(&child.visual, false, None).is_ok() {
                self.dirty.set(true);
            }
        }
    }
}

pub struct PillNodes {
    pub left: VisualNode,
    pub center: VisualNode,
    pub right: VisualNode,
    pub cap_w_px: f32,
}

impl PillNodes {
    pub(crate) fn position(&self, x: f32, y: f32, width: f32) {
        let cap = self.cap_w_px.min((width - 1.0).max(0.0) * 0.5);
        let scale = cap / self.cap_w_px;
        self.left.set_transform(scale, 1.0, x, y);
        self.center
            .set_transform((width - 2.0 * cap).max(1.0), 1.0, x + cap, y);
        self.right.set_transform(scale, 1.0, x + width - cap, y);
    }

    pub(crate) fn position_vertical(&self, x: f32, y: f32, width: f32, height: f32) {
        let cap = self.cap_w_px.min((height - 1.0).max(0.0) * 0.5);
        let cap_scale = cap / self.cap_w_px;
        let center_height = (height - cap * 2.0).max(1.0);
        let center_of = |top: f32, main_height: f32| (x + width * 0.5, top + main_height * 0.5);
        let place_rotated_cap = |node: &VisualNode, top: f32| {
            let center = center_of(top, cap);
            node.set_rotated_transform(
                cap_scale,
                1.0,
                center.0 - self.cap_w_px * 0.5,
                center.1 - width * 0.5,
                90.0,
                center,
            );
        };
        place_rotated_cap(&self.left, y);
        place_rotated_cap(&self.right, y + height - cap);

        let center = center_of(y + cap, center_height);
        self.center.set_rotated_transform(
            center_height,
            1.0,
            center.0 - 0.5 * center_height,
            center.1 - width * 0.5,
            90.0,
            center,
        );
    }

    pub(crate) fn hide(&self) {
        self.left.hide();
        self.center.hide();
        self.right.hide();
    }
}

pub struct DcompEngine {
    pub(crate) dirty: Rc<Cell<bool>>,
    pub(crate) root_alpha: Cell<Option<f32>>,
    pub(crate) root_x: Cell<Option<f32>>,
    pub(crate) root_y: Cell<Option<f32>>,
    pub(crate) glyph_formats: RefCell<HashMap<u32, IDWriteTextFormat>>,
    pub(crate) _d3d_device: ID3D11Device,
    pub(crate) d2d_factory: ID2D1Factory1,
    pub(crate) _d2d_device: ID2D1Device,
    pub(crate) dwrite_factory: IDWriteFactory,
    pub(crate) tooltip_format: IDWriteTextFormat,
    pub(crate) fallback_format: IDWriteTextFormat,
    /// Chip typography is a fixed set; creating 21 formats on every chip redraw cost ~300+
    /// COM object constructions/sec during the 15 Hz battery animation.
    pub(crate) text_formats: Mutex<HashMap<(u16, bool, u8), IDWriteTextFormat>>,
    /// Cached OpenType `tnum` (tabular lining figures) typography, immutable for factory lifetime.
    pub(crate) tnum_typo: windows::Win32::Graphics::DirectWrite::IDWriteTypography,
    /// Cached round-cap/round-join stroke style, immutable for D2D factory lifetime.
    pub(crate) round_stroke: ID2D1StrokeStyle,
    pub(crate) dcomp_device: IDCompositionDevice,
    pub(crate) _target: Option<IDCompositionTarget>,
    pub root: IDCompositionVisual,
}

impl Drop for DcompEngine {
    fn drop(&mut self) {
        let owner = Rc::downgrade(&self.dirty);
        let _ = CLIPS.try_with(|clips| {
            clips
                .borrow_mut()
                .retain(|_, state| !state.dirty.ptr_eq(&owner))
        });
    }
}

pub fn color_rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    design::d2d::d2d_color_channels(r, g, b, a)
}

#[inline]
pub fn rrect(l: f32, t: f32, r: f32, b: f32, rad: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect(l, t, r, b),
        radiusX: rad,
        radiusY: rad,
    }
}

pub fn hairline_bounds_dips(center: f32, dpi: f32) -> (f32, f32) {
    let left_px = (center * dpi - 0.5).round();
    (left_px / dpi, (left_px + 1.0) / dpi)
}

pub fn battery_fill_fraction(percent: u32) -> f32 {
    percent.min(100) as f32 / 100.0
}

/// Resolves chip selection fill and stroke from the active semantic palette so custom theme
/// packs drive selected chip states consistently across renderers.
/// Extra chip width for the optional `AiDual` percent column. It fits `%100` in the
/// column's `scaled_size(10)` text, so it grows with the user's font size instead of
/// trimming the value to `%1…`.
pub fn ai_dual_percent_dips() -> f32 {
    design::fonts::scaled_size(28.0)
}

/// Non-overlapping horizontal layout for one `AiDual` row: `(lbl_r, bar_l, bar_w, reset_rect)`.
/// Never produces negative widths or right-edge overflow even on narrow chips.
pub fn ai_dual_row_geometry(width_dips: f32) -> (f32, f32, f32, Option<(f32, f32)>) {
    ai_dual_row_geometry_with_label(width_dips, 21.0)
}

/// Same as [`ai_dual_row_geometry`], but reserves room for the measured short
/// label so localized `5 Std.` / `5 godz.` / `5時間` labels are not clipped.
pub fn ai_dual_row_geometry_with_label(
    width_dips: f32,
    label_w_dips: f32,
) -> (f32, f32, f32, Option<(f32, f32)>) {
    let rx = 38.0_f32;
    let right_edge = (width_dips - 7.0).max(rx + 4.0);
    let avail = (right_edge - rx).max(4.0);
    let lbl_w = label_w_dips.max(21.0).min(avail * 0.35);
    let bar_l = rx + lbl_w + 3.0;
    let rem = (right_edge - bar_l).max(0.0);
    let want_reset = (avail * 0.42).clamp(26.0, 56.0);
    if rem >= 28.0 {
        let reset_w = want_reset.min((rem - 16.0).max(0.0));
        let bar_w = (rem - reset_w - 5.0).clamp(10.0, 44.0).min(rem);
        let reset_l = bar_l + bar_w + 5.0;
        let reset = (right_edge - reset_l >= 14.0).then_some((reset_l, right_edge));
        (rx + lbl_w, bar_l, bar_w, reset)
    } else {
        (rx + lbl_w, bar_l, rem.clamp(0.0, 44.0), None)
    }
}

/// Non-overlapping horizontal layout for `AiCopilot`: `(content_r, bar_w, reset_rect)`.
/// Keeps the quota value + progress bar on the left/middle and the provider reset time on the right.
pub fn ai_copilot_geometry(width_dips: f32) -> (f32, f32, Option<(f32, f32)>) {
    let tx = 39.0_f32;
    let right_edge = (width_dips - 8.0).max(tx + 4.0);
    let avail = (right_edge - tx).max(4.0);
    if avail >= 66.0 {
        let reset_w = (avail * 0.44)
            .clamp(32.0, 54.0)
            .min((avail - 34.0).max(0.0));
        let gap = 6.0_f32;
        let content_r = (right_edge - reset_w - gap).max(tx + 28.0);
        let bar_w = (content_r - tx).clamp(24.0, 46.0);
        let reset_l = content_r + gap;
        let reset = (right_edge - reset_l >= 18.0).then_some((reset_l, right_edge));
        (content_r, bar_w, reset)
    } else {
        (right_edge, avail.clamp(16.0, 44.0), None)
    }
}

/// Non-overlapping column geometry for 3-column `AiOpenCode` chips: `(col_w, lbl_frac, pct_start_frac)`.
pub fn ai_opencode_column_width(width_dips: f32) -> f32 {
    let (start_x, col_gap) = (39.0_f32, 7.0_f32);
    ((width_dips - start_x - 8.0 - col_gap * 2.0) / 3.0).max(1.0)
}

#[cfg(test)]
pub fn chip_selection_colors(pal: &design::Palette, is_dark: bool) -> (D2D1_COLOR_F, D2D1_COLOR_F) {
    let fill_a = if is_dark { 0.26 } else { 0.22 };
    let stroke_a = if is_dark { 0.52 } else { 0.48 };
    (
        color_rgba(
            pal.selected_fill.0,
            pal.selected_fill.1,
            pal.selected_fill.2,
            fill_a,
        ),
        color_rgba(
            pal.selected_stroke.0,
            pal.selected_stroke.1,
            pal.selected_stroke.2,
            stroke_a,
        ),
    )
}

/// Sentinel badge count representing an uncounted unread dot (e.g. `• Discord` / `• Slack`).
pub const NOTIFICATION_BADGE_DOT_SENTINEL: u32 = u32::MAX;

/// Computes notification badge surface dimensions (in DIPs) and optional display label.
/// Returns `(10.0, 10.0, None)` for the unread-dot sentinel, or a height-18 capsule pill
/// (`18`, `22`, or `26` DIP wide) for numbered counts (`1..=99+`).
pub fn notification_badge_layout(count: u32) -> (f32, f32, Option<std::borrow::Cow<'static, str>>) {
    if count == NOTIFICATION_BADGE_DOT_SENTINEL {
        return (10.0, 10.0, None);
    }
    let label: std::borrow::Cow<'static, str> = if count > 99 {
        std::borrow::Cow::Borrowed("99+")
    } else {
        std::borrow::Cow::Owned(count.to_string())
    };
    let width_dips = match label.len() {
        0 | 1 => 18.0,
        2 => 22.0,
        _ => 26.0,
    };
    (width_dips, 18.0, Some(label))
}

pub unsafe fn set_dpi_transform(dc: &ID2D1DeviceContext, dpi: f32) -> Matrix3x2 {
    let mut prev = Matrix3x2::identity();
    unsafe {
        dc.GetTransform(&mut prev);
        dc.SetTransform(&Matrix3x2 {
            M11: dpi,
            M12: 0.0,
            M21: 0.0,
            M22: dpi,
            M31: prev.M31,
            M32: prev.M32,
        });
    }
    prev
}

pub unsafe fn linear_grad_brush(
    dc: &ID2D1DeviceContext,
    start: (f32, f32),
    end: (f32, f32),
    stops: &[(f32, D2D1_COLOR_F)],
) -> Result<ID2D1LinearGradientBrush> {
    let raw: Vec<D2D1_GRADIENT_STOP> = stops
        .iter()
        .map(|&(position, color)| D2D1_GRADIENT_STOP { position, color })
        .collect();
    unsafe {
        let coll = dc.CreateGradientStopCollection(
            &raw,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_BUFFER_PRECISION_8BPC_UNORM,
            D2D1_EXTEND_MODE_CLAMP,
            D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
        )?;
        dc.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 {
                    X: start.0,
                    Y: start.1,
                },
                endPoint: Vector2 { X: end.0, Y: end.1 },
            },
            None,
            &coll,
        )
    }
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_bar(
    dc: &ID2D1DeviceContext,
    l: f32,
    t: f32,
    w: f32,
    h: f32,
    rad: f32,
    ratio: f32,
    min_fill: f32,
    track: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    fill_rgb: Rgb,
    fill_alpha: f32,
) -> Result<()> {
    unsafe {
        dc.FillRoundedRectangle(&rrect(l, t, l + w, t + h, rad), track);
        let fw = (w * ratio.clamp(0.0, 1.0)).min(w);
        if fw >= min_fill {
            let fb = dc.CreateSolidColorBrush(
                &color_rgba(fill_rgb.0, fill_rgb.1, fill_rgb.2, fill_alpha),
                None,
            )?;
            dc.FillRoundedRectangle(&rrect(l, t, l + fw, t + h, rad), &fb);
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_arc_ring(
    factory: &ID2D1Factory1,
    dc: &ID2D1DeviceContext,
    cx: f32,
    cy: f32,
    rad: f32,
    ratio: f32,
    thickness: f32,
    track: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    color: Rgb,
    alpha: f32,
    stroke: &ID2D1StrokeStyle,
) -> Result<()> {
    let clamped = ratio.clamp(0.0, 1.0);
    let ell = D2D1_ELLIPSE {
        point: Vector2 { X: cx, Y: cy },
        radiusX: rad,
        radiusY: rad,
    };
    unsafe {
        dc.DrawEllipse(&ell, track, thickness, None);
        let brush =
            dc.CreateSolidColorBrush(&color_rgba(color.0, color.1, color.2, alpha), None)?;
        if clamped >= 0.995 {
            dc.DrawEllipse(&ell, &brush, thickness, None);
        } else if clamped > 0.005 {
            let end_ang = -std::f32::consts::FRAC_PI_2 + clamped * std::f32::consts::TAU;
            let geom = factory.CreatePathGeometry()?;
            let sink = geom.Open()?;
            sink.BeginFigure(Vector2 { X: cx, Y: cy - rad }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: Vector2 {
                    X: cx + end_ang.cos() * rad,
                    Y: cy + end_ang.sin() * rad,
                },
                size: D2D_SIZE_F {
                    width: rad,
                    height: rad,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if clamped > 0.5 {
                    D2D1_ARC_SIZE_LARGE
                } else {
                    D2D1_ARC_SIZE_SMALL
                },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            dc.DrawGeometry(&geom, &brush, thickness, Some(stroke));
        }
    }
    Ok(())
}
