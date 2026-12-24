//! Opt-in widget extras ("insights").
//!
//! Every extra is off by default and stored under its own key in
//! [`DockSettings::extra`], so settings files without these keys keep the
//! established widget looks and start no additional work.

use super::DockSettings;

/// One opt-in widget extra.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WidgetInsight {
    ClockSecondHand,
    WeatherHourly,
    WeatherRainCountdown,
    StatsMiniGraphs,
    StatsTemperature,
    NetDailyUsage,
    NetLatency,
    WirelessParts,
    MediaCoverProgress,
    AiForecast,
    AiComparison,
    CryptoCandles,
    PriceAlerts,
    GitHubContributions,
    ScreenTimeGoalRing,
    ScreenTimeTopApp,
    FocusStreak,
    FocusDailySessions,
    StorageHealth,
    StorageThroughput,
}

impl WidgetInsight {
    pub const ALL: [Self; 20] = [
        Self::ClockSecondHand,
        Self::WeatherHourly,
        Self::WeatherRainCountdown,
        Self::StatsMiniGraphs,
        Self::StatsTemperature,
        Self::NetDailyUsage,
        Self::NetLatency,
        Self::WirelessParts,
        Self::MediaCoverProgress,
        Self::AiForecast,
        Self::AiComparison,
        Self::CryptoCandles,
        Self::PriceAlerts,
        Self::GitHubContributions,
        Self::ScreenTimeGoalRing,
        Self::ScreenTimeTopApp,
        Self::FocusStreak,
        Self::FocusDailySessions,
        Self::StorageHealth,
        Self::StorageThroughput,
    ];

    /// Settings key, which is also the locale key of the row title.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::ClockSecondHand => "ClockSecondHand",
            Self::WeatherHourly => "WeatherHourlyForecast",
            Self::WeatherRainCountdown => "WeatherRainCountdown",
            Self::StatsMiniGraphs => "StatsMiniGraphs",
            Self::StatsTemperature => "StatsTemperatureCard",
            Self::NetDailyUsage => "NetSpeedDailyUsage",
            Self::NetLatency => "NetSpeedLatencyCheck",
            Self::WirelessParts => "WirelessBatteryPartsSummary",
            Self::MediaCoverProgress => "MediaCoverProgress",
            Self::AiForecast => "AiUsageForecast",
            Self::AiComparison => "AiUsageComparison",
            Self::CryptoCandles => "CryptoCandles",
            Self::PriceAlerts => "FinancePriceAlerts",
            Self::GitHubContributions => "GitHubContributionCalendar",
            Self::ScreenTimeGoalRing => "ScreenTimeGoalRingDetails",
            Self::ScreenTimeTopApp => "ScreenTimeMostUsedApp",
            Self::FocusStreak => "FocusStreak",
            Self::FocusDailySessions => "FocusDailySessions",
            Self::StorageHealth => "StorageDiskHealth",
            Self::StorageThroughput => "StorageLiveThroughput",
        }
    }

    /// Locale key of the row description. For extras that send requests it is
    /// the text the user agrees to.
    #[must_use]
    pub const fn description_key(self) -> &'static str {
        match self {
            Self::ClockSecondHand => "SettingDescClockSecondHand",
            Self::WeatherHourly => "SettingDescWeatherHourlyForecast",
            Self::WeatherRainCountdown => "SettingDescWeatherRainCountdown",
            Self::StatsMiniGraphs => "SettingDescStatsMiniGraphs",
            Self::StatsTemperature => "SettingDescStatsTemperatureCard",
            Self::NetDailyUsage => "SettingDescNetSpeedDailyUsage",
            Self::NetLatency => "SettingDescNetSpeedLatencyCheck",
            Self::WirelessParts => "SettingDescWirelessBatteryPartsSummary",
            Self::MediaCoverProgress => "SettingDescMediaCoverProgress",
            Self::AiForecast => "SettingDescAiUsageForecast",
            Self::AiComparison => "SettingDescAiUsageComparison",
            Self::CryptoCandles => "SettingDescCryptoCandles",
            Self::PriceAlerts => "SettingDescFinancePriceAlerts",
            Self::GitHubContributions => "SettingDescGitHubContributionCalendar",
            Self::ScreenTimeGoalRing => "SettingDescScreenTimeGoalRingDetails",
            Self::ScreenTimeTopApp => "SettingDescScreenTimeMostUsedApp",
            Self::FocusStreak => "SettingDescFocusStreak",
            Self::FocusDailySessions => "SettingDescFocusDailySessions",
            Self::StorageHealth => "SettingDescStorageDiskHealth",
            Self::StorageThroughput => "SettingDescStorageLiveThroughput",
        }
    }

    /// Whether this extra belongs to the widget with canonical id `widget_id`.
    #[must_use]
    pub fn applies_to(self, widget_id: &str) -> bool {
        match self {
            Self::ClockSecondHand => widget_id == "clock",
            Self::WeatherHourly | Self::WeatherRainCountdown => widget_id == "weather",
            Self::StatsMiniGraphs | Self::StatsTemperature => widget_id == "stats",
            Self::NetDailyUsage | Self::NetLatency => widget_id == "netspeed",
            Self::WirelessParts => widget_id == "bluetoothbattery",
            Self::MediaCoverProgress => widget_id == "media",
            Self::AiForecast | Self::AiComparison => widget_id.starts_with("aiusage_"),
            Self::CryptoCandles => widget_id == "crypto",
            Self::PriceAlerts => matches!(widget_id, "crypto" | "stockmarket"),
            Self::GitHubContributions => widget_id == "githubactivity",
            Self::ScreenTimeGoalRing | Self::ScreenTimeTopApp => widget_id == "screentime",
            Self::FocusStreak | Self::FocusDailySessions => widget_id == "focus",
            Self::StorageHealth | Self::StorageThroughput => widget_id == "storage",
        }
    }
}

/// Which quote feed a [`PriceAlert`] watches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AlertMarket {
    Crypto,
    Stock,
}

impl AlertMarket {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Crypto => "crypto",
            Self::Stock => "stock",
        }
    }

    /// The market of a finance widget, or `None` for every other widget.
    #[must_use]
    pub fn from_widget_id(widget_id: &str) -> Option<Self> {
        match widget_id {
            "crypto" => Some(Self::Crypto),
            "stockmarket" => Some(Self::Stock),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AlertDirection {
    Above,
    Below,
}

/// A user-defined price limit.
#[derive(Clone, Debug, PartialEq)]
pub struct PriceAlert {
    pub market: AlertMarket,
    /// Uppercase ticker or pair without separators.
    pub symbol: String,
    pub direction: AlertDirection,
    pub price: f64,
}

impl PriceAlert {
    /// Parses user input such as `BTCUSDT > 100000` or `AAPL<150.5`.
    #[must_use]
    pub fn parse_input(market: AlertMarket, input: &str) -> Option<Self> {
        let (symbol, direction, price) = if let Some((symbol, price)) = input.split_once('>') {
            (symbol, AlertDirection::Above, price)
        } else {
            let (symbol, price) = input.split_once('<')?;
            (symbol, AlertDirection::Below, price)
        };
        let symbol: String = symbol
            .chars()
            .filter(|ch| !ch.is_whitespace() && *ch != '/')
            .collect::<String>()
            .to_ascii_uppercase();
        let valid_symbol = !symbol.is_empty()
            && symbol.len() <= 20
            && symbol
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '^' | '='));
        let price = price.trim().parse::<f64>().ok()?;
        (valid_symbol && price.is_finite() && price > 0.0).then_some(Self {
            market,
            symbol,
            direction,
            price,
        })
    }

    fn to_stored(&self) -> String {
        let sign = match self.direction {
            AlertDirection::Above => '>',
            AlertDirection::Below => '<',
        };
        format!(
            "{}:{}{sign}{}",
            self.market.as_str(),
            self.symbol,
            self.price
        )
    }

    fn from_stored(text: &str) -> Option<Self> {
        let (market, rest) = text.split_once(':')?;
        let market = match market {
            "crypto" => AlertMarket::Crypto,
            "stock" => AlertMarket::Stock,
            _ => return None,
        };
        Self::parse_input(market, rest)
    }
}

const CLOCK_FONT_KEY: &str = "ClockFontFamily";
const LATENCY_TARGET_KEY: &str = "NetSpeedLatencyTarget";
const PRICE_ALERTS_KEY: &str = "FinancePriceAlertRules";

/// A host name or IPv4 address safe to resolve, or `None`.
#[must_use]
pub fn normalized_latency_target(raw: &str) -> Option<String> {
    let host = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    let valid = !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
        });
    valid.then_some(host)
}

impl DockSettings {
    /// Upper bound on stored price alerts.
    pub const PRICE_ALERTS_MAX: usize = 20;

    #[must_use]
    pub fn insight_enabled(&self, insight: WidgetInsight) -> bool {
        self.extra_bool(insight.key(), false)
    }

    pub fn set_insight_enabled(&mut self, insight: WidgetInsight, enabled: bool) {
        self.set_extra_bool(insight.key(), enabled);
    }

    /// The font family used by the clock only; `None` keeps the app font.
    #[must_use]
    pub fn clock_font_family(&self) -> Option<String> {
        let family = self.extra_string(CLOCK_FONT_KEY);
        (!family.is_empty()).then_some(family)
    }

    pub fn set_clock_font_family(&mut self, family: Option<String>) {
        self.set_extra_string(CLOCK_FONT_KEY, family.unwrap_or_default());
    }

    /// The user's ping target; `None` means the default gateway.
    #[must_use]
    pub fn latency_target(&self) -> Option<String> {
        normalized_latency_target(&self.extra_string(LATENCY_TARGET_KEY))
    }

    pub fn set_latency_target(&mut self, target: Option<String>) {
        self.set_extra_string(LATENCY_TARGET_KEY, target.unwrap_or_default());
    }

    #[must_use]
    pub fn price_alerts(&self) -> Vec<PriceAlert> {
        let mut alerts: Vec<PriceAlert> = self
            .extra_string_list(PRICE_ALERTS_KEY)
            .iter()
            .filter_map(|text| PriceAlert::from_stored(text))
            .collect();
        alerts.truncate(Self::PRICE_ALERTS_MAX);
        alerts
    }

    pub fn set_price_alerts(&mut self, alerts: &[PriceAlert]) {
        self.set_extra_string_list(
            PRICE_ALERTS_KEY,
            alerts
                .iter()
                .take(Self::PRICE_ALERTS_MAX)
                .map(PriceAlert::to_stored)
                .collect(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_insight_is_off_by_default_and_round_trips() {
        let mut settings = DockSettings::default();
        for insight in WidgetInsight::ALL {
            assert!(!settings.insight_enabled(insight), "{insight:?}");
            settings.set_insight_enabled(insight, true);
            assert!(settings.insight_enabled(insight), "{insight:?}");
        }
        assert_eq!(settings.clock_font_family(), None);
        assert_eq!(settings.latency_target(), None);
        assert_eq!(settings.price_alerts(), Vec::<PriceAlert>::new());
    }

    #[test]
    fn insight_keys_are_unique() {
        let keys: std::collections::BTreeSet<_> =
            WidgetInsight::ALL.iter().map(|i| i.key()).collect();
        assert_eq!(keys.len(), WidgetInsight::ALL.len());
    }

    #[test]
    fn price_alert_input_is_validated() {
        let parse = |text| PriceAlert::parse_input(AlertMarket::Crypto, text);
        let alert = parse(" btc/usdt > 100000 ").expect("valid alert");
        assert_eq!(alert.symbol, "BTCUSDT");
        assert_eq!(alert.direction, AlertDirection::Above);
        assert_eq!(alert.price, 100_000.0);
        assert_eq!(
            parse("AAPL<150.5").map(|a| a.direction),
            Some(AlertDirection::Below)
        );
        for bad in [
            "",
            "BTC",
            "> 5",
            "BTC > ",
            "BTC > -1",
            "BTC > nan",
            "B$C > 1",
            "BTC > inf",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn price_alerts_round_trip_and_stay_bounded() {
        let mut settings = DockSettings::default();
        let alerts: Vec<PriceAlert> = (1..=30)
            .map(|price| PriceAlert {
                market: AlertMarket::Stock,
                symbol: "ABC".into(),
                direction: AlertDirection::Below,
                price: f64::from(price) + 0.25,
            })
            .collect();
        settings.set_price_alerts(&alerts);
        assert_eq!(
            settings.price_alerts(),
            alerts[..DockSettings::PRICE_ALERTS_MAX]
        );
        settings.set_price_alerts(&[]);
        assert_eq!(settings.price_alerts(), Vec::<PriceAlert>::new());
    }

    #[test]
    fn latency_target_accepts_hosts_only() {
        assert_eq!(
            normalized_latency_target(" Example.COM. ").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            normalized_latency_target("192.168.1.1").as_deref(),
            Some("192.168.1.1")
        );
        for bad in ["", "http://a.b", "a b", "-a.com", "a..b", "::1"] {
            assert_eq!(normalized_latency_target(bad), None, "{bad}");
        }
    }
}
