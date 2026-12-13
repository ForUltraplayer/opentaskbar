//! Atmosphere scene types and palettes shared by the Dynamic Island, dock
//! chips, and flyout heroes: solar time, per-widget moods, and the WCAG-tuned
//! sky palettes behind every weather/clock/prayer surface.
//!
//! Extracted from the dock's Dynamic Island engine so the flyout layer can
//! carry an `atmosphere` spec field without depending on dock internals. The
//! particle renderer itself stays in `opentaskbar-app`.
// Legacy lint debt carried over from the dock module; new code must satisfy
// the workspace lints.
#![allow(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use opentaskbar_design::Rgb;
use opentaskbar_widgets::media_ambient::AmbientPalette;
use opentaskbar_widgets::telemetry::WeatherKind as WeatherKindT;
use opentaskbar_widgets::telemetry::{
    AnalyticsSnapshot, analytics_snapshot_is_active, canonical_analytics_provider_id,
};
use opentaskbar_widgets::telemetry::{CalendarMood, MarketTrend, PrayerPeriod};

#[allow(unused_imports)]
use WeatherKindT as WeatherKind;

/// Local solar time for cached static surfaces. Only the quarter hour enters surface keys.
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq)]
pub struct SkyTime(u8);

impl SkyTime {
    pub fn from_minutes(minutes: u32) -> Self {
        Self(((minutes % 1440) / 15) as u8)
    }

    pub fn minutes(self) -> u32 {
        u32::from(self.0) * 15
    }
}

/// State-reactive Developer-widget scene. The live reading picks the wash and the header
/// motif, so an idle contribution day, a flat star week or an empty pull-request queue each
/// get their own calibrated (dimmer) surface instead of the active one.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum DevAtmosphereKind {
    GitHubActivity { active_today: bool },
    GitHubStars { rising: bool },
    GitHubPrIssues { has_open: bool },
    LeetCode { active_today: bool },
    Linear,
    Resend,
    Supabase,
}

impl DevAtmosphereKind {
    /// Whether the scene carries live activity, so wash and motif stay at full strength.
    pub const fn is_active(self) -> bool {
        match self {
            Self::GitHubActivity { active_today } | Self::LeetCode { active_today } => active_today,
            Self::GitHubStars { rising } => rising,
            Self::GitHubPrIssues { has_open } => has_open,
            Self::Linear | Self::Resend | Self::Supabase => true,
        }
    }
}

/// Brand family and activity state of one developer analytics widget header.
///
/// The `live_active`/`has_clicks` flag selects between the lit brand wash and the
/// calmer idle wash, so a header reflects cached telemetry without extra polling.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum AnalyticsAtmosphereKind {
    /// Plausible visitor telemetry: royal indigo-violet while visits are live.
    Plausible { live_active: bool },
    /// DataFast conversion telemetry: emerald-cyan funnel.
    DataFast { live_active: bool },
    /// Dub link intelligence: obsidian electric violet.
    Dub { has_clicks: bool },
}

impl AnalyticsAtmosphereKind {
    /// Maps a provider id plus its activity flag onto the header state.
    /// `None` for every widget id that is not one of the three analytics providers.
    pub fn for_provider(provider_id: &str, active: bool) -> Option<Self> {
        match canonical_analytics_provider_id(provider_id)? {
            "dev_plausible" => Some(Self::Plausible {
                live_active: active,
            }),
            "dev_datafast" => Some(Self::DataFast {
                live_active: active,
            }),
            "dev_dub" => Some(Self::Dub { has_clicks: active }),
            _ => None,
        }
    }

    /// Header state for one provider backed by its cached snapshot.
    pub fn for_snapshot(provider_id: &str, snap: &AnalyticsSnapshot) -> Option<Self> {
        Self::for_provider(provider_id, analytics_snapshot_is_active(snap))
    }

    /// Whether the header paints its lit wash instead of the calm idle wash.
    pub const fn is_active(self) -> bool {
        match self {
            Self::Plausible { live_active } | Self::DataFast { live_active } => live_active,
            Self::Dub { has_clicks } => has_clicks,
        }
    }

    /// Brand accent for chip rims, the header specular line, the flyout badge and
    /// the perimeter of the bespoke geometric motif.
    pub fn accent(self, dark: bool) -> Rgb {
        analytics_wash(self, dark).1
    }

    /// Segoe Fluent Icons badge glyph shown in the header well; one per brand and
    /// identical to the glyph of the matching Settings widget card.
    pub const fn glyph(self) -> u16 {
        match self {
            Self::Plausible { .. } => 0xE9D2,
            Self::DataFast { .. } => 0xE945,
            Self::Dub { .. } => 0xE71B,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum SurfaceAtmosphere {
    Prayer(PrayerPeriod),
    Clock(SkyTime),
    Weather(WeatherKind, SkyTime),
    /// Broadcast-reactive Twitch wash: vibrant on-air violet while any configured
    /// channel is live, quiet dusk-slate standby otherwise.
    LiveStream {
        live_count: u16,
    },
    WorldClock {
        active_is_night: bool,
        hour_bucket: u8,
    },
    /// Keep Awake espresso atmosphere: a static, single-draw cached surface.
    Caffeine(CaffeineMood),
    Audio(AudioMood),
    Network(NetworkMood),
    Storage(StorageMood),
    Focus(FocusMood),
    Stopwatch(TimerMood),
    Countdown(CountdownMood),
    DayProgress(DayArcPhase),
    ControlCenter {
        night_light: bool,
        focus: bool,
    },
    Battery(BatteryMood),
    Bluetooth(BluetoothMood),
    Thermal(ThermalLoad),
    Brightness(BrightnessMood),
    Developer(DevAtmosphereKind),
    /// Static analytics brand header: a single-draw wash plus a bespoke vector motif,
    /// with no particles, timer ticks or per-frame redraws.
    Analytics(AnalyticsAtmosphereKind),
    Market(MarketTrend),
    /// Media player wash tinted with the most vivid color of the current album cover.
    MediaCover {
        rgb: (u8, u8, u8),
    },
    Calendar(CalendarMood),
    /// Broadcast-reactive Kick wash: neon-green forest canopy while any configured
    /// channel is live, quiet slate standby when all channels are offline.
    KickLive {
        live_count: u16,
    },
}

impl SurfaceAtmosphere {
    pub fn is_clear_night(self) -> bool {
        matches!(self, Self::Weather(WeatherKind::Clear, time) if clear_weather_is_night(time.minutes()))
    }

    pub fn ink(dark: bool) -> Rgb {
        if dark { (255, 255, 255) } else { (18, 18, 18) }
    }

    /// Out-of-month dates still need AA contrast inside a hovered glass cell while
    /// staying visibly softer than in-month primary ink in both themes.
    pub fn secondary_glass_ink(dark: bool, secondary: Rgb) -> Rgb {
        lerp_rgb(secondary, Self::ink(dark), if dark { 0.70 } else { 0.35 })
    }

    /// A translucent neutral base sets a contrast floor over arbitrary wallpaper.
    /// The actual sky and interactive accent rim are composited above this tint.
    pub fn glass_base(dark: bool) -> Rgb {
        if dark { (18, 20, 26) } else { (248, 247, 250) }
    }

    pub const GLASS_BASE_ALPHA: f32 = 0.78;

    /// Opacity of the flyout header wash layer over the surface behind it. Paint and
    /// the contrast tests composite the same value, so AA ink stays AA in every theme.
    pub const fn header_wash_alpha(dark: bool) -> f32 {
        if dark { 0.42 } else { 0.26 }
    }

    /// Height of the header wash band in DIPs. Analytics bands stop below the title
    /// rows so the metric blocks sit on the clean flyout surface.
    pub const fn header_band_dips(self) -> f32 {
        match self {
            Self::Analytics(_) => 72.0,
            // Reaches past the cover and title so the whole player reads as tinted.
            Self::MediaCover { .. } => 380.0,
            _ => 150.0,
        }
    }

    pub fn palette(self, dark: bool) -> AmbientPalette {
        let mut sky = match self {
            Self::Prayer(period) => return prayer_ambient_palette(period, dark),
            Self::LiveStream { live_count } => live_stream_palette(live_count),
            Self::Caffeine(mood) => return caffeine_ambient_palette(mood, dark),
            Self::Developer(kind) => return developer_ambient_palette(kind, dark),
            Self::Analytics(kind) => return analytics_ambient_palette(kind, dark),
            Self::Calendar(mood) => return calendar_ambient_palette(mood, dark),
            Self::KickLive { live_count } => return kick_ambient_palette(live_count, dark),
            Self::Clock(time) => clock_sky_palette(time.minutes()),
            Self::Weather(kind, time) => {
                let mut sky = weather_ambient_palette(kind, time.minutes());
                if kind != WeatherKind::Clear {
                    let daylight = clock_sky_palette(time.minutes());
                    for (stop, tint) in sky.colors.iter_mut().zip(daylight.colors) {
                        *stop = lerp_rgb(*stop, tint, 0.22);
                    }
                }
                sky
            }
            Self::WorldClock {
                active_is_night,
                hour_bucket,
            } => world_clock_ambient_palette(active_is_night, hour_bucket),
            Self::Market(trend) => market_ambient_palette(trend),
            builtin => {
                if let Some(colors) = builtin.builtin_colors() {
                    return builtin_palette(colors, dark);
                }
                clock_sky_palette(0)
            }
        };
        // Preserve hue and the optical accent while keeping every stop on the
        // same side of the ink luminance threshold, including bright midday ice.
        if dark {
            sky.colors = sky.colors.map(|rgb| lerp_rgb(rgb, (10, 15, 28), 0.46));
        } else {
            sky.colors = sky.colors.map(|rgb| lerp_rgb(rgb, (255, 249, 245), 0.61));
            sky.accent = lerp_rgb(sky.accent, (30, 38, 64), 0.38);
        }
        sky
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn lerp_rgb(a: Rgb, b: Rgb, t: f32) -> Rgb {
    (
        lerp(f32::from(a.0), f32::from(b.0), t)
            .round()
            .clamp(0.0, 255.0) as u8,
        lerp(f32::from(a.1), f32::from(b.1), t)
            .round()
            .clamp(0.0, 255.0) as u8,
        lerp(f32::from(a.2), f32::from(b.2), t)
            .round()
            .clamp(0.0, 255.0) as u8,
    )
}

pub fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: a.clamp(0.0, 1.0),
    }
}

pub(crate) fn clear_weather_is_night(minutes_of_day: u32) -> bool {
    !(324..1212).contains(&(minutes_of_day % 1440))
}

/// Three-stop trading-floor mesh gradient palette for the Markets widget:
/// - `Bullish`: deep emerald wash (`#063b2a -> #059669 -> #34d399`)
/// - `Bearish`: deep burgundy-rose selloff wash (`#4c0d1c -> #be123c -> #fb7185`)
/// - `Flat`: calm slate-gold equilibrium wash (`#1e293b -> #475569 -> #eab308`)
#[must_use]
pub fn market_ambient_palette(trend: MarketTrend) -> AmbientPalette {
    match trend {
        MarketTrend::Bullish => AmbientPalette {
            colors: [(0x06, 0x3b, 0x2a), (0x05, 0x96, 0x69), (0x34, 0xd3, 0x99)],
            accent: (0x34, 0xd3, 0x99),
            is_monochrome: false,
        },
        MarketTrend::Bearish => AmbientPalette {
            colors: [(0x4c, 0x0d, 0x1c), (0xbe, 0x12, 0x3c), (0xfb, 0x71, 0x85)],
            accent: (0xfb, 0x71, 0x85),
            is_monochrome: false,
        },
        MarketTrend::Flat => AmbientPalette {
            colors: [(0x1e, 0x29, 0x3b), (0x47, 0x55, 0x69), (0xea, 0xb3, 0x08)],
            accent: (0xea, 0xb3, 0x08),
            is_monochrome: false,
        },
    }
}

/// Returns the 3-layer GPU mesh gradient palette for the Weather widget, adapting
/// Clear skies cleanly between daylight azure and clear-night indigo.
#[must_use]
pub fn weather_ambient_palette(kind: WeatherKind, minutes_of_day: u32) -> AmbientPalette {
    let is_night = clear_weather_is_night(minutes_of_day);
    match kind {
        WeatherKind::Clear if is_night => AmbientPalette {
            colors: [(0x16, 0x1b, 0x4c), (0x31, 0x2e, 0x81), (0x0f, 0x17, 0x2a)],
            accent: (0x81, 0x8c, 0xf8),
            is_monochrome: false,
        },
        WeatherKind::Clear => AmbientPalette {
            colors: [(0x1d, 0x63, 0xc6), (0x38, 0x98, 0xec), (0x0e, 0xa5, 0xe9)],
            accent: (0xfb, 0xbf, 0x24),
            is_monochrome: false,
        },
        WeatherKind::Cloudy => AmbientPalette {
            colors: [(0x33, 0x41, 0x55), (0x64, 0x74, 0x8b), (0x1e, 0x29, 0x3b)],
            accent: (0x94, 0xa3, 0xb8),
            is_monochrome: false,
        },
        WeatherKind::Rain => AmbientPalette {
            colors: [(0x1d, 0x4e, 0xd8), (0x02, 0x84, 0xc7), (0x1e, 0x29, 0x3b)],
            accent: (0x38, 0xbd, 0xf8),
            is_monochrome: false,
        },
        WeatherKind::Storm => AmbientPalette {
            colors: [(0x31, 0x2e, 0x81), (0x63, 0x66, 0xf1), (0x0f, 0x17, 0x2a)],
            accent: (0x81, 0x8c, 0xf8),
            is_monochrome: false,
        },
        WeatherKind::Snow => AmbientPalette {
            colors: [(0x3b, 0x69, 0x98), (0x7a, 0xa2, 0xc4), (0x1e, 0x2f, 0x44)],
            accent: (0xba, 0xe6, 0xfd),
            is_monochrome: false,
        },
    }
}

/// Twitch broadcast-reactive palette: vibrant on-air violet while at least one
/// configured channel is live, a quiet dusk-slate standby wash otherwise.
#[must_use]
pub fn live_stream_palette(live_count: u16) -> AmbientPalette {
    if live_count > 0 {
        AmbientPalette {
            colors: [(0x2e, 0x10, 0x65), (0x6d, 0x28, 0xd9), (0xc0, 0x84, 0xfc)],
            accent: (0xc0, 0x84, 0xfc),
            is_monochrome: false,
        }
    } else {
        AmbientPalette {
            colors: [(0x18, 0x18, 0x1b), (0x27, 0x27, 0x2a), (0x52, 0x52, 0x5b)],
            accent: (0xa1, 0xa1, 0xaa),
            is_monochrome: false,
        }
    }
}
/// Broadcast-reactive palette for the Kick widget: deep neon-green forest canopy in
/// dark mode / crisp mint wash with AA forest accent in light mode while any channel is
/// live, and a quiet slate standby wash when offline.
#[must_use]
pub fn kick_ambient_palette(live_count: u16, dark_family: bool) -> AmbientPalette {
    match (dark_family, live_count > 0) {
        (true, true) => AmbientPalette {
            colors: [(0x07, 0x1c, 0x10), (0x0f, 0x45, 0x1c), (0x1e, 0x7a, 0x2a)],
            accent: (0x53, 0xfc, 0x18),
            is_monochrome: false,
        },
        (true, false) => AmbientPalette {
            colors: [(0x13, 0x17, 0x1d), (0x20, 0x27, 0x31), (0x33, 0x3e, 0x4c)],
            accent: (0x94, 0xa3, 0xb8),
            is_monochrome: false,
        },
        (false, true) => AmbientPalette {
            colors: [(0xec, 0xfd, 0xf5), (0xd1, 0xfa, 0xe5), (0xbb, 0xf7, 0xd0)],
            accent: (0x15, 0x80, 0x3d),
            is_monochrome: false,
        },
        (false, false) => AmbientPalette {
            colors: [(0xf1, 0xf5, 0xf9), (0xe2, 0xe8, 0xf0), (0xcb, 0xd5, 0xe1)],
            accent: (0x47, 0x55, 0x69),
            is_monochrome: false,
        },
    }
}

/// Smooth 24-hour celestial sky palette for the Clock widget, interpolating cleanly
/// across Night -> Dawn -> Morning -> Noon -> Sunset -> Dusk -> Night.
#[must_use]
pub fn clock_sky_palette(minutes_of_day: u32) -> AmbientPalette {
    struct SkyKey {
        hour: f32,
        colors: [Rgb; 3],
        accent: Rgb,
    }
    const KEYS: [SkyKey; 8] = [
        SkyKey {
            hour: 0.0,
            colors: [(18, 24, 62), (39, 42, 108), (12, 18, 36)],
            accent: (0x81, 0x8c, 0xf8),
        },
        SkyKey {
            hour: 5.0,
            colors: [(28, 27, 70), (67, 56, 120), (23, 37, 84)],
            accent: (0xa5, 0xb4, 0xfc),
        },
        SkyKey {
            hour: 6.5,
            colors: [(212, 108, 88), (240, 148, 72), (64, 82, 138)],
            accent: (0xfb, 0x92, 0x3c),
        },
        SkyKey {
            hour: 9.5,
            colors: [(30, 98, 196), (56, 162, 238), (125, 211, 252)],
            accent: (0x38, 0xbd, 0xf8),
        },
        SkyKey {
            hour: 14.0,
            colors: [(29, 88, 206), (56, 168, 244), (96, 185, 250)],
            accent: (0x60, 0xa5, 0xfa),
        },
        SkyKey {
            hour: 18.5,
            colors: [(217, 84, 24), (245, 158, 11), (109, 40, 217)],
            accent: (0xf5, 0x9e, 0x0b),
        },
        SkyKey {
            hour: 21.0,
            colors: [(62, 28, 128), (29, 64, 168), (22, 24, 64)],
            accent: (0xa7, 0x8b, 0xfa),
        },
        SkyKey {
            hour: 24.0,
            colors: [(18, 24, 62), (39, 42, 108), (12, 18, 36)],
            accent: (0x81, 0x8c, 0xf8),
        },
    ];
    let h = (minutes_of_day % 1440) as f32 / 60.0;
    let mut pair = (&KEYS[0], &KEYS[1]);
    for w in KEYS.windows(2) {
        if h >= w[0].hour && h <= w[1].hour {
            pair = (&w[0], &w[1]);
            break;
        }
    }
    let span = (pair.1.hour - pair.0.hour).max(0.001);
    let t = ((h - pair.0.hour) / span).clamp(0.0, 1.0);
    AmbientPalette {
        colors: [
            lerp_rgb(pair.0.colors[0], pair.1.colors[0], t),
            lerp_rgb(pair.0.colors[1], pair.1.colors[1], t),
            lerp_rgb(pair.0.colors[2], pair.1.colors[2], t),
        ],
        accent: lerp_rgb(pair.0.accent, pair.1.accent, t),
        is_monochrome: false,
    }
}

/// Cartographic twilight globe palette for the World Clock widget.
/// Daytime cities paint a warm horizon azure-gold wash (`#0c4a6e -> #0284c7 -> #f59e0b`);
/// nighttime cities paint a deep indigo-violet meridian wash (`#13113c -> #312e81 -> #6366f1`),
/// with subtle hour-bucket progression across morning, midday, dusk, and deep night.
#[must_use]
pub fn world_clock_ambient_palette(active_is_night: bool, hour_bucket: u8) -> AmbientPalette {
    let hour = hour_bucket % 24;
    if active_is_night {
        let mut colors = [(0x13, 0x11, 0x3c), (0x31, 0x2e, 0x81), (0x63, 0x66, 0xf1)];
        if (19..=22).contains(&hour) {
            colors[2] = lerp_rgb(colors[2], (0x7c, 0x3a, 0xed), 0.14);
        }
        AmbientPalette {
            colors,
            accent: (0x81, 0x8c, 0xf8),
            is_monochrome: false,
        }
    } else {
        let mut colors = [(0x0c, 0x4a, 0x6e), (0x02, 0x84, 0xc7), (0xf5, 0x9e, 0x0b)];
        if (6..=9).contains(&hour) {
            colors[2] = lerp_rgb(colors[2], (0xfb, 0xbf, 0x24), 0.12);
        } else if (16..=18).contains(&hour) {
            colors[1] = lerp_rgb(colors[1], (0x03, 0x69, 0xa1), 0.18);
        }
        AmbientPalette {
            colors,
            accent: (0xf5, 0x9e, 0x0b),
            is_monochrome: false,
        }
    }
}

/// Bespoke three-stop wash and accent for one [`DevAtmosphereKind`]. The dark family keeps
/// the approved brand-dark stops verbatim; the light family lifts the same hues toward the
/// paper tint so primary ink keeps AA contrast under the header wash.
#[must_use]
pub fn developer_ambient_palette(kind: DevAtmosphereKind, dark: bool) -> AmbientPalette {
    use DevAtmosphereKind as Kind;
    let (colors, accent): ([Rgb; 3], Rgb) = match kind {
        // GitHub contribution matrix: emerald wash with a dim obsidian-slate nudge when
        // the user has not contributed today.
        Kind::GitHubActivity { active_today: true } => (
            [(0x0a, 0x36, 0x22), (0x19, 0x6c, 0x2e), (0x46, 0xa7, 0x58)],
            (0x7e, 0xe7, 0x9b),
        ),
        Kind::GitHubActivity {
            active_today: false,
        } => (
            [(0x16, 0x1b, 0x22), (0x21, 0x26, 0x2d), (0x30, 0x36, 0x3d)],
            (0x7d, 0x85, 0x90),
        ),
        // Stellar gold-indigo nebula while the star counts are still climbing.
        Kind::GitHubStars { rising: true } => (
            [(0x23, 0x1c, 0x42), (0x6d, 0x4c, 0x17), (0xfb, 0xbf, 0x24)],
            (0xfb, 0xbf, 0x24),
        ),
        Kind::GitHubStars { rising: false } => (
            [(0x18, 0x18, 0x38), (0x2f, 0x2b, 0x5e), (0x8b, 0x8f, 0xb8)],
            (0xb4, 0xba, 0xd6),
        ),
        // Violet-indigo git graph: bright while the queue has open work.
        Kind::GitHubPrIssues { has_open: true } => (
            [(0x1e, 0x16, 0x42), (0x4c, 0x1d, 0x95), (0xa7, 0x8b, 0xfa)],
            (0xa7, 0x8b, 0xfa),
        ),
        Kind::GitHubPrIssues { has_open: false } => (
            [(0x1a, 0x1a, 0x2a), (0x2c, 0x2a, 0x4a), (0x6b, 0x6b, 0x8f)],
            (0x9c, 0x9c, 0xc0),
        ),
        // Warm amber-obsidian forge.
        Kind::LeetCode { active_today: true } => (
            [(0x2e, 0x1c, 0x0a), (0x92, 0x40, 0x0e), (0xfb, 0xbf, 0x24)],
            (0xff, 0xb8, 0x30),
        ),
        Kind::LeetCode {
            active_today: false,
        } => (
            [(0x22, 0x1a, 0x12), (0x4a, 0x2e, 0x16), (0x9a, 0x74, 0x2c)],
            (0xd8, 0xa5, 0x4a),
        ),
        Kind::Linear => (
            [(0x19, 0x1a, 0x3d), (0x37, 0x30, 0xa3), (0x81, 0x8c, 0xf8)],
            (0x81, 0x8c, 0xf8),
        ),
        Kind::Resend => (
            [(0x0e, 0x24, 0x20), (0x11, 0x5e, 0x59), (0x2d, 0xd4, 0xbf)],
            (0x2d, 0xd4, 0xbf),
        ),
        Kind::Supabase => (
            [(0x09, 0x2e, 0x20), (0x05, 0x96, 0x69), (0x3e, 0xcf, 0x8e)],
            (0x3e, 0xcf, 0x8e),
        ),
    };
    if dark {
        AmbientPalette {
            colors,
            accent,
            is_monochrome: false,
        }
    } else {
        AmbientPalette {
            colors: colors.map(|stop| lerp_rgb(stop, (255, 252, 250), 0.74)),
            accent: lerp_rgb(accent, (18, 22, 38), 0.34),
            is_monochrome: false,
        }
    }
}

/// Espresso atmosphere for the Keep Awake widget, tuned per theme family.
///
/// Every stop keeps the surface ink ([`SurfaceAtmosphere::ink`]) at WCAG AA or better, so
/// the luminous crema tones live in the accent (halo, steam, rim) instead of text plates.
/// - Off: velvety midnight slate (dark) / cool porcelain (light), quiet slate accent.
/// - Brewing (timed): dark roast melting into amber crema / sunlit cream-honey paper.
/// - Overdrive (indefinite): obsidian mahogany into copper / warm apricot-copper paper.
#[must_use]
pub fn caffeine_ambient_palette(mood: CaffeineMood, dark_family: bool) -> AmbientPalette {
    let (colors, accent) = match (mood, dark_family) {
        (CaffeineMood::Off, true) => (
            [(0x12, 0x16, 0x22), (0x1e, 0x26, 0x38), (0x33, 0x41, 0x55)],
            (0x94, 0xa3, 0xb8),
        ),
        (CaffeineMood::Off, false) => (
            [(0xee, 0xf2, 0xf7), (0xdc, 0xe4, 0xef), (0xcb, 0xd5, 0xe1)],
            (0x47, 0x55, 0x69),
        ),
        (CaffeineMood::ActiveTimed, true) => (
            [(0x22, 0x11, 0x07), (0x7c, 0x38, 0x10), (0xa8, 0x50, 0x0a)],
            (0xf5, 0x9e, 0x0b),
        ),
        (CaffeineMood::ActiveTimed, false) => (
            [(0xff, 0xf8, 0xeb), (0xfd, 0xe9, 0xc0), (0xf9, 0xcf, 0x7d)],
            (0xb4, 0x53, 0x09),
        ),
        (CaffeineMood::ActiveIndefinite, true) => (
            [(0x20, 0x0c, 0x08), (0x9a, 0x34, 0x12), (0xb8, 0x3f, 0x0c)],
            (0xfb, 0x92, 0x3c),
        ),
        (CaffeineMood::ActiveIndefinite, false) => (
            [(0xff, 0xf3, 0xea), (0xfe, 0xdc, 0xbf), (0xfc, 0xbf, 0x8a)],
            (0xc2, 0x41, 0x0c),
        ),
    };
    AmbientPalette {
        colors,
        accent,
        is_monochrome: false,
    }
}

/// Approved three-stop sRGB mesh palette and accent for one of the six prayer periods.
/// `dark_family` selects the dark stops whenever the island paints on a dark family
/// surface (Dark, or True Black even under a light system theme).
///
/// The stops are the reviewed per-plate values from the approved design spec; the
/// accent tints the row marker, progress track fill, celestial halo and chip rim.
#[must_use]
pub fn prayer_ambient_palette(period: PrayerPeriod, dark_family: bool) -> AmbientPalette {
    use PrayerPeriod;
    if dark_family {
        match period {
            PrayerPeriod::Fajr => AmbientPalette {
                colors: [(0x31, 0x26, 0x80), (0x74, 0x4b, 0xc2), (0xab, 0x68, 0xd7)],
                accent: (0xd9, 0xbb, 0xff),
                is_monochrome: false,
            },
            PrayerPeriod::Sunrise => AmbientPalette {
                colors: [(0xbd, 0x51, 0x12), (0xf5, 0x91, 0x19), (0xf4, 0xb7, 0x4c)],
                accent: (0xff, 0xd1, 0x7d),
                is_monochrome: false,
            },
            PrayerPeriod::Dhuhr => AmbientPalette {
                colors: [(0x07, 0x58, 0xb5), (0x14, 0x8f, 0xdd), (0x23, 0xb9, 0xe9)],
                accent: (0x8d, 0xe9, 0xff),
                is_monochrome: false,
            },
            PrayerPeriod::Asr => AmbientPalette {
                colors: [(0x06, 0x6e, 0x73), (0x15, 0x9b, 0x86), (0xa0, 0xbf, 0x62)],
                accent: (0xaf, 0xee, 0xa9),
                is_monochrome: false,
            },
            PrayerPeriod::Maghrib => AmbientPalette {
                colors: [(0x84, 0x24, 0x5c), (0xd6, 0x3b, 0x69), (0xf2, 0x5e, 0x50)],
                accent: (0xff, 0xa1, 0xae),
                is_monochrome: false,
            },
            PrayerPeriod::Isha => AmbientPalette {
                colors: [(0x0b, 0x16, 0x4b), (0x19, 0x35, 0x82), (0x26, 0x4b, 0xac)],
                accent: (0xa7, 0xbe, 0xff),
                is_monochrome: false,
            },
        }
    } else {
        match period {
            PrayerPeriod::Fajr => AmbientPalette {
                colors: [(0x51, 0x30, 0xae), (0x80, 0x43, 0xc7), (0xbc, 0x60, 0xc2)],
                accent: (0x65, 0x30, 0x9c),
                is_monochrome: false,
            },
            PrayerPeriod::Sunrise => AmbientPalette {
                colors: [(0xde, 0x62, 0x11), (0xf4, 0x94, 0x12), (0xf1, 0xaf, 0x23)],
                accent: (0x93, 0x40, 0x00),
                is_monochrome: false,
            },
            PrayerPeriod::Dhuhr => AmbientPalette {
                colors: [(0x00, 0x65, 0xc8), (0x00, 0x8f, 0xdb), (0x10, 0xae, 0xda)],
                accent: (0x00, 0x56, 0x9a),
                is_monochrome: false,
            },
            PrayerPeriod::Asr => AmbientPalette {
                colors: [(0x00, 0x7e, 0x79), (0x16, 0x9a, 0x78), (0x95, 0xb8, 0x45)],
                accent: (0x00, 0x63, 0x4d),
                is_monochrome: false,
            },
            PrayerPeriod::Maghrib => AmbientPalette {
                colors: [(0x99, 0x23, 0x5d), (0xd3, 0x28, 0x61), (0xf3, 0x4d, 0x52)],
                accent: (0x96, 0x24, 0x4b),
                is_monochrome: false,
            },
            PrayerPeriod::Isha => AmbientPalette {
                colors: [(0x11, 0x2d, 0x78), (0x24, 0x43, 0x9d), (0x3d, 0x5b, 0xb6)],
                accent: (0x22, 0x3f, 0x83),
                is_monochrome: false,
            },
        }
    }
}

/// Three-stop brand wash plus accent for one analytics header state.
///
/// Dark stops are the deep brand plates the header name sits on; light stops are the
/// hue-preserving paper lift that keeps the same family against light surfaces. The
/// idle plates are the calmer, desaturated variants used while a widget has no cached
/// activity, so state changes stay visible without changing the brand hue.
fn analytics_wash(kind: AnalyticsAtmosphereKind, dark: bool) -> ([Rgb; 3], Rgb) {
    use AnalyticsAtmosphereKind::{DataFast, Dub, Plausible};
    match (kind, dark) {
        (Plausible { live_active: true }, true) => (
            [(0x17, 0x13, 0x3a), (0x4f, 0x46, 0xe5), (0x81, 0x8c, 0xf8)],
            (0x81, 0x8c, 0xf8),
        ),
        (Plausible { live_active: false }, true) => (
            [(0x16, 0x1a, 0x2e), (0x2b, 0x33, 0x5c), (0x4a, 0x55, 0x8f)],
            (0x93, 0x9f, 0xdd),
        ),
        (Plausible { live_active: true }, false) => (
            [(0xee, 0xf0, 0xff), (0xdf, 0xe3, 0xff), (0xc7, 0xd2, 0xfe)],
            (0x4f, 0x46, 0xe5),
        ),
        (Plausible { live_active: false }, false) => (
            [(0xf2, 0xf3, 0xf9), (0xe6, 0xe8, 0xf2), (0xd6, 0xdb, 0xea)],
            (0x4c, 0x51, 0x7a),
        ),
        (DataFast { live_active: true }, true) => (
            [(0x06, 0x2c, 0x2b), (0x0d, 0x94, 0x88), (0x34, 0xd3, 0x99)],
            (0x34, 0xd3, 0x99),
        ),
        (DataFast { live_active: false }, true) => (
            [(0x0c, 0x22, 0x22), (0x17, 0x4a, 0x45), (0x24, 0x6b, 0x60)],
            (0x5c, 0xa8, 0x9b),
        ),
        (DataFast { live_active: true }, false) => (
            [(0xec, 0xfd, 0xf5), (0xcc, 0xfb, 0xe7), (0xa7, 0xf3, 0xd0)],
            (0x0f, 0x76, 0x6e),
        ),
        (DataFast { live_active: false }, false) => (
            [(0xef, 0xf6, 0xf4), (0xdd, 0xec, 0xe8), (0xc7, 0xdd, 0xd7)],
            (0x1f, 0x5c, 0x54),
        ),
        (Dub { has_clicks: true }, true) => (
            [(0x1e, 0x10, 0x36), (0x7c, 0x3a, 0xed), (0xc0, 0x84, 0xfc)],
            (0xc0, 0x84, 0xfc),
        ),
        (Dub { has_clicks: false }, true) => (
            [(0x1b, 0x18, 0x24), (0x35, 0x2d, 0x47), (0x4f, 0x43, 0x66)],
            (0x9d, 0x8e, 0xbd),
        ),
        (Dub { has_clicks: true }, false) => (
            [(0xf6, 0xf0, 0xff), (0xea, 0xdc, 0xff), (0xd8, 0xc4, 0xfe)],
            (0x6d, 0x28, 0xd9),
        ),
        (Dub { has_clicks: false }, false) => (
            [(0xf4, 0xf2, 0xf8), (0xe8, 0xe4, 0xf1), (0xd9, 0xd2, 0xe6)],
            (0x4a, 0x3d, 0x66),
        ),
    }
}

/// Approved three-stop brand wash and accent for one analytics header state.
#[must_use]
pub fn analytics_ambient_palette(kind: AnalyticsAtmosphereKind, dark: bool) -> AmbientPalette {
    let (colors, accent) = analytics_wash(kind, dark);
    AmbientPalette {
        colors,
        accent,
        is_monochrome: false,
    }
}

/// Three-stop sRGB ambient palette and accent for each Calendar urgency mood.
///
/// Every stop in both dark and light families maintains WCAG AA (>= 4.5:1) contrast against
/// [`SurfaceAtmosphere::ink`] directly and when composited over [`SurfaceAtmosphere::glass_base`].
#[must_use]
pub fn calendar_ambient_palette(mood: CalendarMood, dark_family: bool) -> AmbientPalette {
    use CalendarMood;
    if dark_family {
        match mood {
            // Rich executive emerald-teal focus (`#052e26 -> #0d9488 -> #2dd4bf` family).
            CalendarMood::InMeeting => AmbientPalette {
                colors: [(0x05, 0x2e, 0x26), (0x0a, 0x5c, 0x53), (0x0d, 0x7a, 0x70)],
                accent: (0x2d, 0xd4, 0xbf),
                is_monochrome: false,
            },
            // Urgent warm amber-coral alert (`#3b1507 -> #ea580c -> #fbbf24` family).
            CalendarMood::UpcomingSoon => AmbientPalette {
                colors: [(0x3b, 0x15, 0x07), (0x8c, 0x30, 0x08), (0xb8, 0x45, 0x0b)],
                accent: (0xfb, 0xbf, 0x24),
                is_monochrome: false,
            },
            // Crisp editorial cobalt-indigo (`#0e1e40 -> #2563eb -> #60a5fa` family).
            CalendarMood::UpcomingLater => AmbientPalette {
                colors: [(0x0e, 0x1e, 0x40), (0x1b, 0x43, 0x99), (0x25, 0x56, 0xc4)],
                accent: (0x60, 0xa5, 0xfa),
                is_monochrome: false,
            },
            // Calm serene dusk-violet (`#181533 -> #4f46e5 -> #a5b4fc` family).
            CalendarMood::Free => AmbientPalette {
                colors: [(0x18, 0x15, 0x33), (0x36, 0x2e, 0x8a), (0x46, 0x3d, 0xb5)],
                accent: (0xa5, 0xb4, 0xfc),
                is_monochrome: false,
            },
        }
    } else {
        match mood {
            // Clean seafoam paper lift.
            CalendarMood::InMeeting => AmbientPalette {
                colors: [(0xd8, 0xf3, 0xed), (0xe6, 0xf8, 0xf4), (0xc7, 0xec, 0xe4)],
                accent: (0x0f, 0x76, 0x6e),
                is_monochrome: false,
            },
            // Warm sunlit amber lift.
            CalendarMood::UpcomingSoon => AmbientPalette {
                colors: [(0xfe, 0xec, 0xd8), (0xfe, 0xf3, 0xe2), (0xfd, 0xe2, 0xc4)],
                accent: (0xc2, 0x41, 0x0c),
                is_monochrome: false,
            },
            // Clean sky paper lift.
            CalendarMood::UpcomingLater => AmbientPalette {
                colors: [(0xdb, 0xea, 0xfe), (0xeb, 0xf3, 0xff), (0xcf, 0xe2, 0xfc)],
                accent: (0x1d, 0x4e, 0xd8),
                is_monochrome: false,
            },
            // Soft lavender-mist lift.
            CalendarMood::Free => AmbientPalette {
                colors: [(0xe8, 0xe6, 0xfd), (0xf1, 0xf0, 0xfe), (0xdd, 0xda, 0xfb)],
                accent: (0x43, 0x38, 0xca),
                is_monochrome: false,
            },
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum AudioMood {
    Muted,
    Quiet,
    Balanced,
    Loud,
}

impl AudioMood {
    #[must_use]
    pub const fn from_output(volume: u32, muted: bool) -> Self {
        match (muted, volume) {
            (true, _) | (_, 0) => Self::Muted,
            (_, 1..=35) => Self::Quiet,
            (_, 36..=75) => Self::Balanced,
            _ => Self::Loud,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum NetworkMood {
    Offline,
    Idle,
    Active,
    HighThroughput,
}

impl NetworkMood {
    #[must_use]
    pub fn from_sample(download: Option<u64>, upload: Option<u64>, testing: bool) -> Self {
        // The network sampler reports bytes per second. Use decimal MB/s.
        let combined = download.unwrap_or(0).saturating_add(upload.unwrap_or(0));
        if testing || combined >= 25_000_000 {
            Self::HighThroughput
        } else if combined >= 1_000_000 {
            Self::Active
        } else if download.is_some() || upload.is_some() {
            Self::Idle
        } else {
            Self::Offline
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum StorageMood {
    Healthy,
    Filling,
    Critical,
}

impl StorageMood {
    #[must_use]
    pub fn from_usage(ratio: f64) -> Self {
        if ratio >= 0.90 {
            Self::Critical
        } else if ratio >= 0.75 {
            Self::Filling
        } else {
            Self::Healthy
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum FocusMood {
    Idle,
    Focusing,
    Break,
    Paused,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum TimerMood {
    Idle,
    Running,
    Paused,
}

impl TimerMood {
    #[must_use]
    pub const fn from_stopwatch(running: bool, has_elapsed: bool) -> Self {
        match (running, has_elapsed) {
            (true, _) => Self::Running,
            (false, true) => Self::Paused,
            (false, false) => Self::Idle,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum CountdownMood {
    Idle,
    Running,
    FinalMinute,
    Finished,
}

impl CountdownMood {
    #[must_use]
    pub const fn from_remaining(running: bool, remaining: u64, total: u64) -> Self {
        match (running, remaining) {
            (_, 0) if total > 0 => Self::Finished,
            (true, 1..=60) => Self::FinalMinute,
            (true, _) => Self::Running,
            (false, _) => Self::Idle,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum DayArcPhase {
    Dawn,
    Morning,
    Midday,
    Sunset,
    Night,
}

impl DayArcPhase {
    #[must_use]
    pub const fn from_hour(hour: u32) -> Self {
        match hour {
            5..=8 => Self::Dawn,
            9..=11 => Self::Morning,
            12..=16 => Self::Midday,
            17..=20 => Self::Sunset,
            _ => Self::Night,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum BatteryMood {
    Charging,
    Healthy,
    Low,
    Critical,
    PowerSaver,
}

impl BatteryMood {
    #[must_use]
    pub const fn from_telemetry(percent: u32, charging: bool, power_saver: bool) -> Self {
        if charging {
            Self::Charging
        } else if power_saver {
            Self::PowerSaver
        } else if percent < 20 {
            Self::Critical
        } else if percent < 50 {
            Self::Low
        } else {
            Self::Healthy
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum BluetoothMood {
    Connected,
    LowDevice,
    Idle,
}

impl BluetoothMood {
    #[must_use]
    pub fn from_percents(percents: &[u32]) -> Self {
        if percents.is_empty() {
            Self::Idle
        } else if percents.iter().any(|&pct| pct < 20) {
            Self::LowDevice
        } else {
            Self::Connected
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum ThermalLoad {
    Cool,
    Active,
    Hot,
}

impl ThermalLoad {
    #[must_use]
    pub const fn from_metrics(cpu_pct: u32, gpu_pct: u32, gpu_temp_c: Option<u32>) -> Self {
        let peak_load = if cpu_pct >= gpu_pct { cpu_pct } else { gpu_pct };
        let temp_hot = matches!(gpu_temp_c, Some(t) if t >= 80);
        let temp_active = matches!(gpu_temp_c, Some(t) if t >= 65);
        if peak_load > 80 || temp_hot {
            Self::Hot
        } else if peak_load >= 50 || temp_active {
            Self::Active
        } else {
            Self::Cool
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum BrightnessMood {
    Dim,
    Balanced,
    Bright,
    NightWarm,
}

impl BrightnessMood {
    #[must_use]
    pub fn from_levels(levels: impl Iterator<Item = u8>, night_light: bool) -> Self {
        if night_light {
            return Self::NightWarm;
        }
        let (sum, count) = levels.fold((0_u32, 0_u32), |(sum, count), level| {
            (sum + u32::from(level), count + 1)
        });
        if count == 0 {
            return Self::Balanced;
        }
        match (sum + count / 2) / count {
            0..=30 => Self::Dim,
            31..=74 => Self::Balanced,
            _ => Self::Bright,
        }
    }
}

impl SurfaceAtmosphere {
    /// Source colors double as the identity of each mood. The accent retains more
    /// chroma than the wash because the renderer keeps it in a dedicated pocket.
    pub fn builtin_colors(self) -> Option<[u32; 3]> {
        use SurfaceAtmosphere::{
            Audio, Battery, Bluetooth, Brightness, Clock, ControlCenter, Countdown, DayProgress,
            Focus, Network, Prayer, Stopwatch, Storage, Thermal, Weather, WorldClock,
        };
        Some(match self {
            Audio(AudioMood::Muted) => [0x0016_1b26, 0x0033_4155, 0x0064_748b],
            Audio(AudioMood::Quiet) => [0x000b_2832, 0x000e_7490, 0x0022_d3ee],
            Audio(AudioMood::Balanced) => [0x0018_143b, 0x004f_46e5, 0x0081_8cf8],
            Audio(AudioMood::Loud) => [0x003b_0d2c, 0x00db_2777, 0x00fb_7185],
            Network(NetworkMood::Offline) => [0x001a_1c24, 0x003b_4252, 0x0071_798c],
            Network(NetworkMood::Idle) => [0x000c_1b33, 0x001d_4ed8, 0x0060_a5fa],
            Network(NetworkMood::Active) => [0x0006_2c3d, 0x0002_84c7, 0x0038_bdf8],
            Network(NetworkMood::HighThroughput) => [0x0005_2e2b, 0x000d_9488, 0x002d_d4bf],
            Storage(StorageMood::Healthy) => [0x000a_2922, 0x0005_9669, 0x0034_d399],
            Storage(StorageMood::Filling) => [0x0033_2009, 0x00d9_7706, 0x00fb_bf24],
            Storage(StorageMood::Critical) => [0x003f_0c17, 0x00dc_2626, 0x00f8_7171],
            Focus(FocusMood::Idle) => [0x001b_1930, 0x0043_38ca, 0x00a5_b4fc],
            Focus(FocusMood::Focusing) => [0x0036_1019, 0x00be_123c, 0x00fb_7185],
            Focus(FocusMood::Break) => [0x0007_2c22, 0x0005_9669, 0x006e_e7b7],
            Focus(FocusMood::Paused) => [0x002d_220e, 0x00b4_5309, 0x00fc_d34d],
            Stopwatch(TimerMood::Idle) => [0x0013_1c2e, 0x0025_63eb, 0x0093_c5fd],
            Stopwatch(TimerMood::Running) => [0x0006_302d, 0x000d_9488, 0x005e_ead4],
            Stopwatch(TimerMood::Paused) => [0x002e_200c, 0x00d9_7706, 0x00fc_d34d],
            Countdown(CountdownMood::Idle) => [0x0017_1a30, 0x004f_46e5, 0x00a5_b4fc],
            Countdown(CountdownMood::Running) => [0x001a_133d, 0x007c_3aed, 0x00c4_b5fd],
            Countdown(CountdownMood::FinalMinute) => [0x0043_1407, 0x00ea_580c, 0x00fb_923c],
            Countdown(CountdownMood::Finished) => [0x003f_0d1c, 0x00e1_1d48, 0x00fb_bf24],
            DayProgress(DayArcPhase::Dawn) => [0x0033_1727, 0x00e1_1d48, 0x00fd_ba74],
            DayProgress(DayArcPhase::Morning) => [0x000c_2f4f, 0x0002_84c7, 0x007d_d3fc],
            DayProgress(DayArcPhase::Midday) => [0x000f_2e59, 0x0025_63eb, 0x00fd_e047],
            DayProgress(DayArcPhase::Sunset) => [0x002e_1233, 0x00c2_410c, 0x00fb_923c],
            DayProgress(DayArcPhase::Night) => [0x000b_1026, 0x0031_2e81, 0x0081_8cf8],
            // Focus takes priority for the wash. Both toggles still appear in the motif.
            ControlCenter { focus: true, .. } => [0x0021_1038, 0x006d_28d9, 0x00c0_84fc],
            ControlCenter {
                night_light: true, ..
            } => [0x002b_1b0e, 0x00b4_5309, 0x00fb_bf24],
            ControlCenter { .. } => [0x000f_172a, 0x001e_3a8a, 0x0038_bdf8],
            Battery(BatteryMood::Charging) => [0x0008_4c41, 0x000d_9488, 0x002d_d4bf],
            Battery(BatteryMood::Healthy) => [0x000b_3b2c, 0x0015_803d, 0x004a_de80],
            Battery(BatteryMood::Low) => [0x0042_2507, 0x00b4_5309, 0x00fb_bf24],
            Battery(BatteryMood::Critical) => [0x0045_0f16, 0x00be_123c, 0x00fb_7185],
            Battery(BatteryMood::PowerSaver) => [0x000f_3b3e, 0x000f_766e, 0x005e_ead4],
            Bluetooth(BluetoothMood::Connected) => [0x000c_2a5c, 0x001d_4ed8, 0x0060_a5fa],
            Bluetooth(BluetoothMood::LowDevice) => [0x001e_1b4b, 0x009f_1239, 0x00fb_7185],
            Bluetooth(BluetoothMood::Idle) => [0x001e_293b, 0x0033_4155, 0x0064_748b],
            Thermal(ThermalLoad::Cool) => [0x000b_2e3d, 0x000e_7490, 0x0038_bdf8],
            Thermal(ThermalLoad::Active) => [0x003b_1d5e, 0x007c_3aed, 0x00f5_9e0b],
            Thermal(ThermalLoad::Hot) => [0x0048_1016, 0x00c2_410c, 0x00fb_923c],
            Brightness(BrightnessMood::Dim) => [0x0011_132b, 0x0031_2e81, 0x0081_8cf8],
            Brightness(BrightnessMood::Balanced) => [0x002b_1e0a, 0x00b4_5309, 0x00fb_bf24],
            Brightness(BrightnessMood::Bright) => [0x000c_2d52, 0x0002_84c7, 0x00fd_e047],
            Brightness(BrightnessMood::NightWarm) => [0x002c_1408, 0x00c2_410c, 0x00fb_923c],
            Prayer(_)
            | Clock(_)
            | Weather(..)
            | WorldClock { .. }
            | SurfaceAtmosphere::Caffeine(_)
            | SurfaceAtmosphere::Developer(_)
            | SurfaceAtmosphere::Analytics(_)
            | SurfaceAtmosphere::Market(_)
            | SurfaceAtmosphere::MediaCover { .. }
            | SurfaceAtmosphere::Calendar(_)
            | SurfaceAtmosphere::KickLive { .. }
            | SurfaceAtmosphere::LiveStream { .. } => return None,
        })
    }

    #[must_use]
    pub(crate) fn has_builtin_header(self) -> bool {
        self.builtin_colors().is_some()
    }

    #[must_use]
    pub(crate) fn builtin_subtitle_ink(dark: bool) -> Rgb {
        if dark { (226, 233, 245) } else { (53, 61, 77) }
    }
}

pub fn builtin_palette(source: [u32; 3], dark: bool) -> AmbientPalette {
    let [base, middle, accent] = source.map(|rgb| {
        let [_, r, g, b] = rgb.to_be_bytes();
        (r, g, b)
    });
    let (colors, accent) = if dark {
        let shadow = (10, 15, 28);
        (
            [
                base,
                lerp_rgb(middle, shadow, 0.45),
                lerp_rgb(accent, shadow, 0.62),
            ],
            lerp_rgb(accent, (255, 255, 255), 0.28),
        )
    } else {
        let paper = (252, 250, 248);
        (
            [
                lerp_rgb(base, paper, 0.91),
                lerp_rgb(middle, paper, 0.77),
                lerp_rgb(accent, paper, 0.62),
            ],
            lerp_rgb(middle, (20, 24, 40), 0.42),
        )
    };
    AmbientPalette {
        colors,
        accent,
        is_monochrome: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_widgets::media_ambient::wcag_contrast_ratio;

    #[test]
    fn all_builtin_headers_preserve_three_stops_and_aa_ink() {
        use SurfaceAtmosphere::{
            Audio, Battery, Bluetooth, Brightness, ControlCenter, Countdown, DayProgress, Focus,
            Network, Stopwatch, Storage, Thermal,
        };
        let moods = [
            Audio(AudioMood::Muted),
            Audio(AudioMood::Quiet),
            Audio(AudioMood::Balanced),
            Audio(AudioMood::Loud),
            Network(NetworkMood::Offline),
            Network(NetworkMood::Idle),
            Network(NetworkMood::Active),
            Network(NetworkMood::HighThroughput),
            Storage(StorageMood::Healthy),
            Storage(StorageMood::Filling),
            Storage(StorageMood::Critical),
            Focus(FocusMood::Idle),
            Focus(FocusMood::Focusing),
            Focus(FocusMood::Break),
            Focus(FocusMood::Paused),
            Stopwatch(TimerMood::Idle),
            Stopwatch(TimerMood::Running),
            Stopwatch(TimerMood::Paused),
            Countdown(CountdownMood::Idle),
            Countdown(CountdownMood::Running),
            Countdown(CountdownMood::FinalMinute),
            Countdown(CountdownMood::Finished),
            DayProgress(DayArcPhase::Dawn),
            DayProgress(DayArcPhase::Morning),
            DayProgress(DayArcPhase::Midday),
            DayProgress(DayArcPhase::Sunset),
            DayProgress(DayArcPhase::Night),
            ControlCenter {
                night_light: false,
                focus: false,
            },
            ControlCenter {
                night_light: true,
                focus: false,
            },
            ControlCenter {
                night_light: false,
                focus: true,
            },
            ControlCenter {
                night_light: true,
                focus: true,
            },
            Battery(BatteryMood::Charging),
            Battery(BatteryMood::Healthy),
            Battery(BatteryMood::Low),
            Battery(BatteryMood::Critical),
            Battery(BatteryMood::PowerSaver),
            Bluetooth(BluetoothMood::Connected),
            Bluetooth(BluetoothMood::LowDevice),
            Bluetooth(BluetoothMood::Idle),
            Thermal(ThermalLoad::Cool),
            Thermal(ThermalLoad::Active),
            Thermal(ThermalLoad::Hot),
            Brightness(BrightnessMood::Dim),
            Brightness(BrightnessMood::Balanced),
            Brightness(BrightnessMood::Bright),
            Brightness(BrightnessMood::NightWarm),
        ];
        for scene in moods {
            assert!(scene.has_builtin_header());
            for dark in [false, true] {
                let sky = scene.palette(dark);
                assert!(!sky.is_monochrome);
                assert_ne!(sky.colors[0], sky.colors[1]);
                assert_ne!(sky.colors[1], sky.colors[2]);

                for pair in sky.colors.windows(2) {
                    for step in 0..=100 {
                        let bg = lerp_rgb(pair[0], pair[1], step as f32 / 100.0);
                        for ink in [
                            SurfaceAtmosphere::ink(dark),
                            SurfaceAtmosphere::builtin_subtitle_ink(dark),
                        ] {
                            assert!(
                                wcag_contrast_ratio(ink, bg) >= 4.5,
                                "{scene:?}, dark={dark}, ink={ink:?}, background={bg:?}",
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn reactive_mood_classifiers_follow_live_thresholds() {
        assert_eq!(AudioMood::from_output(95, true), AudioMood::Muted);
        assert_eq!(AudioMood::from_output(0, false), AudioMood::Muted);
        assert_eq!(AudioMood::from_output(35, false), AudioMood::Quiet);
        assert_eq!(AudioMood::from_output(75, false), AudioMood::Balanced);
        assert_eq!(AudioMood::from_output(76, false), AudioMood::Loud);

        assert_eq!(
            NetworkMood::from_sample(None, None, false),
            NetworkMood::Offline
        );
        assert_eq!(
            NetworkMood::from_sample(Some(500_000), None, false),
            NetworkMood::Idle
        );
        assert_eq!(
            NetworkMood::from_sample(Some(2_000_000), None, false),
            NetworkMood::Active
        );
        assert_eq!(
            NetworkMood::from_sample(None, None, true),
            NetworkMood::HighThroughput
        );

        assert_eq!(StorageMood::from_usage(0.74), StorageMood::Healthy);
        assert_eq!(StorageMood::from_usage(0.75), StorageMood::Filling);
        assert_eq!(StorageMood::from_usage(0.90), StorageMood::Critical);

        assert_eq!(
            CountdownMood::from_remaining(false, 0, 300),
            CountdownMood::Finished
        );
        assert_eq!(
            CountdownMood::from_remaining(true, 60, 300),
            CountdownMood::FinalMinute
        );
        assert_eq!(
            CountdownMood::from_remaining(true, 61, 300),
            CountdownMood::Running
        );

        assert_eq!(DayArcPhase::from_hour(6), DayArcPhase::Dawn);
        assert_eq!(DayArcPhase::from_hour(10), DayArcPhase::Morning);
        assert_eq!(DayArcPhase::from_hour(14), DayArcPhase::Midday);
        assert_eq!(DayArcPhase::from_hour(19), DayArcPhase::Sunset);
        assert_eq!(DayArcPhase::from_hour(23), DayArcPhase::Night);

        assert_eq!(
            BatteryMood::from_telemetry(15, true, true),
            BatteryMood::Charging
        );
        assert_eq!(
            BatteryMood::from_telemetry(80, false, true),
            BatteryMood::PowerSaver
        );
        assert_eq!(
            BatteryMood::from_telemetry(19, false, false),
            BatteryMood::Critical
        );
        assert_eq!(
            BatteryMood::from_telemetry(49, false, false),
            BatteryMood::Low
        );
        assert_eq!(
            BatteryMood::from_telemetry(50, false, false),
            BatteryMood::Healthy
        );

        assert_eq!(BluetoothMood::from_percents(&[]), BluetoothMood::Idle);
        assert_eq!(
            BluetoothMood::from_percents(&[85, 15]),
            BluetoothMood::LowDevice
        );
        assert_eq!(
            BluetoothMood::from_percents(&[85, 60]),
            BluetoothMood::Connected
        );

        assert_eq!(
            ThermalLoad::from_metrics(20, 30, Some(50)),
            ThermalLoad::Cool
        );
        assert_eq!(
            ThermalLoad::from_metrics(55, 20, Some(55)),
            ThermalLoad::Active
        );
        assert_eq!(
            ThermalLoad::from_metrics(15, 10, Some(82)),
            ThermalLoad::Hot
        );

        assert_eq!(
            BrightnessMood::from_levels([20].into_iter(), false),
            BrightnessMood::Dim
        );
        assert_eq!(
            BrightnessMood::from_levels([60].into_iter(), false),
            BrightnessMood::Balanced
        );
        assert_eq!(
            BrightnessMood::from_levels([90].into_iter(), false),
            BrightnessMood::Bright
        );
        assert_eq!(
            BrightnessMood::from_levels([90].into_iter(), true),
            BrightnessMood::NightWarm
        );
    }
}

/// Visual mood shared by the dock chip, Dynamic Island and flyout atmosphere.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaffeineMood {
    /// Sleeping normally: resting porcelain cup, no steam.
    Off,
    /// A timed session is brewing.
    ActiveTimed,
    /// An indefinite session is running.
    ActiveIndefinite,
}

impl CaffeineMood {
    pub fn is_active(self) -> bool {
        self != Self::Off
    }
}
