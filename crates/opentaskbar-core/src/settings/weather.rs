//! Weather widget appearance and detail-mode settings.

use serde::{Deserialize, Serialize};

/// Dock chip visual appearance for the Weather widget.
///
/// [`Self::Original`] is the default so existing users keep their exact current
/// drawing, dimensions, and `WeatherCompactMode` behavior unchanged. The six
/// redesigned appearances are opt-in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WeatherAppearance {
    /// Original OpenTaskbar weather chip (tinted icon well, temp, place/condition, Hi/Lo).
    #[default]
    #[serde(alias = "original", alias = "default")]
    Original,
    /// Condition in large type over the temperature and place.
    #[serde(alias = "classic")]
    Classic,
    /// Daily low-to-high temperature range bar with current position dot.
    #[serde(alias = "range")]
    Range,
    /// Semantic weather-tinted rounded capsule with optional city/wind tag.
    #[serde(alias = "pill")]
    Pill,
    /// Temperature + secondary label beside a stacked humidity and wind column.
    #[serde(alias = "metrics")]
    Metrics,
    /// Current temperature alongside compact 3-hour forecast tiles.
    #[serde(alias = "hourly")]
    Hourly,
    /// Narrow circular tinted icon orb with stacked temperature and compact sub-label.
    #[serde(alias = "compact")]
    Compact,
    /// Unrecognised value written by another build; behaves as [`Self::Original`].
    #[serde(other)]
    Unknown,
}

impl WeatherAppearance {
    /// All user-selectable appearances in settings grid order.
    pub const ALL: [Self; 7] = [
        Self::Original,
        Self::Classic,
        Self::Range,
        Self::Pill,
        Self::Metrics,
        Self::Hourly,
        Self::Compact,
    ];

    #[must_use]
    pub const fn resolved(self) -> Self {
        match self {
            Self::Unknown => Self::Original,
            other => other,
        }
    }

    #[must_use]
    pub const fn is_original(self) -> bool {
        matches!(self.resolved(), Self::Original)
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self.resolved() {
            Self::Original | Self::Unknown => "original",
            Self::Classic => "classic",
            Self::Range => "range",
            Self::Pill => "pill",
            Self::Metrics => "metrics",
            Self::Hourly => "hourly",
            Self::Compact => "compact",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "original" | "default" => Some(Self::Original),
            "classic" => Some(Self::Classic),
            "range" => Some(Self::Range),
            "pill" => Some(Self::Pill),
            "metrics" => Some(Self::Metrics),
            "hourly" => Some(Self::Hourly),
            "compact" => Some(Self::Compact),
            _ => None,
        }
    }

    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self.resolved() {
            Self::Original | Self::Unknown => "WeatherAppearanceOriginal",
            Self::Classic => "WeatherAppearanceClassic",
            Self::Range => "WeatherAppearanceRange",
            Self::Pill => "WeatherAppearancePill",
            Self::Metrics => "WeatherAppearanceMetrics",
            Self::Hourly => "WeatherAppearanceHourly",
            Self::Compact => "WeatherAppearanceCompact",
        }
    }

    #[must_use]
    pub const fn desc_key(self) -> &'static str {
        match self.resolved() {
            Self::Original | Self::Unknown => "WeatherAppearanceOriginalDesc",
            Self::Classic => "WeatherAppearanceClassicDesc",
            Self::Range => "WeatherAppearanceRangeDesc",
            Self::Pill => "WeatherAppearancePillDesc",
            Self::Metrics => "WeatherAppearanceMetricsDesc",
            Self::Hourly => "WeatherAppearanceHourlyDesc",
            Self::Compact => "WeatherAppearanceCompactDesc",
        }
    }
}

/// Secondary information shown alongside temperature in styled Weather appearances.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WeatherDetailMode {
    /// City name and weather condition.
    #[default]
    #[serde(alias = "city")]
    City,
    /// Apparent ("feels like") temperature.
    #[serde(alias = "feels", alias = "feels_like", alias = "feels-like")]
    FeelsLike,
    /// Precipitation probability and wind speed.
    #[serde(alias = "precip", alias = "precip_wind", alias = "precip-wind")]
    PrecipWind,
    /// Hide secondary text; show only the essential temperature/visual.
    #[serde(alias = "minimal")]
    Minimal,
    /// Unrecognised value written by another build; behaves as [`Self::City`].
    #[serde(other)]
    Unknown,
}

impl WeatherDetailMode {
    pub const ALL: [Self; 4] = [Self::City, Self::FeelsLike, Self::PrecipWind, Self::Minimal];

    #[must_use]
    pub const fn resolved(self) -> Self {
        match self {
            Self::Unknown => Self::City,
            other => other,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self.resolved() {
            Self::City | Self::Unknown => "city",
            Self::FeelsLike => "feels",
            Self::PrecipWind => "precip",
            Self::Minimal => "minimal",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "city" => Some(Self::City),
            "feels" | "feels_like" | "feels-like" | "feelslike" => Some(Self::FeelsLike),
            "precip" | "precip_wind" | "precip-wind" | "precipwind" => Some(Self::PrecipWind),
            "minimal" => Some(Self::Minimal),
            _ => None,
        }
    }

    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self.resolved() {
            Self::City | Self::Unknown => "WeatherDetailCity",
            Self::FeelsLike => "WeatherDetailFeelsLike",
            Self::PrecipWind => "WeatherDetailPrecipWind",
            Self::Minimal => "WeatherDetailMinimal",
        }
    }
}
