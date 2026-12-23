//! Builds [`WeatherChipStyleData`] from the existing [`telemetry::WeatherCache`]
//! with zero extra network queries and graceful missing-data fallbacks.

use opentaskbar_core::settings::{
    DockSettings, TemperatureUnit, WeatherAppearance, WeatherDetailMode,
};
use opentaskbar_ui::chip_spec::format_percent;
use opentaskbar_ui::weather_style::{WeatherChipStyleData, WeatherHourlyChipPoint};

use crate::island::weather_unit;
use crate::telemetry::{self, WeatherCache, WeatherKind};

fn format_degree_only(celsius: f64, unit: TemperatureUnit) -> String {
    let value = match unit {
        TemperatureUnit::Fahrenheit => (celsius * 9.0 / 5.0 + 32.0).round() as i32,
        TemperatureUnit::Celsius | TemperatureUnit::Unknown => celsius.round() as i32,
    };
    format!("{value}°")
}

fn format_cached_humidity(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    if let Ok(pct) = digits.parse::<u32>() {
        Some(format_percent(pct.min(100)))
    } else {
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    }
}

fn compute_range_permille(
    temp_c: Option<f64>,
    lo_c: Option<f64>,
    hi_c: Option<f64>,
) -> Option<u16> {
    let (temp, lo, hi) = (temp_c?, lo_c?, hi_c?);
    if !temp.is_finite() || !lo.is_finite() || !hi.is_finite() {
        return None;
    }
    let span = hi - lo;
    if span <= f64::EPSILON {
        return Some(if temp > hi {
            940
        } else if temp < lo {
            60
        } else {
            500
        });
    }
    let ratio = ((temp - lo) / span).clamp(0.06, 0.94);
    Some((ratio * 1000.0).round() as u16)
}

fn short_hour_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((hour, _)) = trimmed.split_once(':') {
        hour.trim().to_owned()
    } else {
        trimmed.chars().take(2).collect()
    }
}

/// Builds the opt-in style payload for `WidgetChipSpec::Weather`.
///
/// Returns `None` when [`WeatherAppearance::Original`] is active so the legacy
/// weather chip path runs with zero extra allocations or layout changes.
#[must_use]
pub fn build_weather_style_data(
    snap: &WeatherCache,
    settings: &DockSettings,
) -> Option<Box<WeatherChipStyleData>> {
    let appearance = settings.weather_appearance.resolved();
    if appearance.is_original() {
        return None;
    }
    let unit = weather_unit(settings);
    let detail = settings.weather_detail_mode.resolved();
    let temp_short = snap
        .temp_c_val
        .map(|c| format_degree_only(c, unit))
        .unwrap_or_else(|| snap.temp_c.clone());
    let feels_like = snap
        .feels_like_c_val
        .map(|c| format_degree_only(c, unit))
        .or_else(|| {
            let trimmed = snap.feels_like.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        });
    let lo_label = snap.today_lo_c.map(|c| format_degree_only(c, unit));
    let hi_label = snap.today_hi_c.map(|c| format_degree_only(c, unit));
    let range_permille = compute_range_permille(snap.temp_c_val, snap.today_lo_c, snap.today_hi_c);
    let humidity = format_cached_humidity(&snap.humidity);
    let wind = {
        let formatted = snap.formatted_wind(unit);
        let trimmed = formatted.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    };
    let precip_prob = snap.hourly.first().and_then(|pt| pt.precip_prob);
    let hourly = snap
        .hourly
        .iter()
        .take(3)
        .map(|pt| WeatherHourlyChipPoint {
            hour: short_hour_label(&pt.hour_label),
            temp: format_degree_only(pt.temp_c, unit),
            kind: pt.kind,
        })
        .collect();

    Some(Box::new(WeatherChipStyleData {
        appearance,
        detail,
        temp_short,
        feels_like,
        lo_label,
        hi_label,
        range_permille,
        humidity,
        wind,
        precip_prob,
        hourly,
        mini: false,
    }))
}

/// Offline sample payload used only by Settings preview cards when live weather
/// telemetry has not been fetched yet.
#[must_use]
pub fn sample_weather_style_data(
    appearance: WeatherAppearance,
    detail: WeatherDetailMode,
    unit: TemperatureUnit,
    mini: bool,
) -> Option<Box<WeatherChipStyleData>> {
    let appearance = appearance.resolved();
    if appearance.is_original() {
        return None;
    }
    let wind = match unit {
        TemperatureUnit::Fahrenheit => format!("{} mph", (14.0_f64 * 0.621_371).round() as i32),
        TemperatureUnit::Celsius | TemperatureUnit::Unknown => telemetry::format_wind_kmh(14.0),
    };
    Some(Box::new(WeatherChipStyleData {
        appearance,
        detail: detail.resolved(),
        temp_short: format_degree_only(22.0, unit),
        feels_like: Some(format_degree_only(21.0, unit)),
        lo_label: Some(format_degree_only(14.0, unit)),
        hi_label: Some(format_degree_only(24.0, unit)),
        range_permille: compute_range_permille(Some(22.0), Some(14.0), Some(24.0)),
        humidity: Some(format_percent(48)),
        wind: Some(wind),
        precip_prob: Some(5),
        hourly: vec![
            WeatherHourlyChipPoint {
                hour: "15".to_owned(),
                temp: format_degree_only(23.0, unit),
                kind: WeatherKind::Clear,
            },
            WeatherHourlyChipPoint {
                hour: "16".to_owned(),
                temp: format_degree_only(22.0, unit),
                kind: WeatherKind::Clear,
            },
            WeatherHourlyChipPoint {
                hour: "17".to_owned(),
                temp: format_degree_only(20.0, unit),
                kind: WeatherKind::Cloudy,
            },
        ],
        mini,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn populated_cache() -> WeatherCache {
        WeatherCache {
            city: "Istanbul".to_owned(),
            temp_c: "22°".to_owned(),
            temp_c_val: Some(22.0),
            condition: "Clear".to_owned(),
            kind: WeatherKind::Clear,
            feels_like: "21°".to_owned(),
            feels_like_c_val: Some(21.0),
            humidity: "48%".to_owned(),
            wind: "14 km/h".to_owned(),
            wind_kmh_val: Some(14.0),
            today_range: "24° / 14°".to_owned(),
            today_hi_c: Some(24.0),
            today_lo_c: Some(14.0),
            hourly: vec![
                telemetry::WeatherHourlyPoint {
                    hour_label: "15:00".to_owned(),
                    temp_c: 23.0,
                    kind: WeatherKind::Clear,
                    precip_prob: Some(15),
                },
                telemetry::WeatherHourlyPoint {
                    hour_label: "16:00".to_owned(),
                    temp_c: 22.0,
                    kind: WeatherKind::Clear,
                    precip_prob: Some(20),
                },
                telemetry::WeatherHourlyPoint {
                    hour_label: "17:00".to_owned(),
                    temp_c: 20.0,
                    kind: WeatherKind::Cloudy,
                    precip_prob: Some(30),
                },
                telemetry::WeatherHourlyPoint {
                    hour_label: "18:00".to_owned(),
                    temp_c: 19.0,
                    kind: WeatherKind::Cloudy,
                    precip_prob: Some(35),
                },
            ],
            ..WeatherCache::default()
        }
    }

    #[test]
    fn original_appearance_returns_none() {
        let cache = populated_cache();
        let settings = DockSettings::default();
        assert!(build_weather_style_data(&cache, &settings).is_none());
    }

    #[test]
    fn styled_data_converts_units_and_extracts_precip_and_three_hours() {
        let cache = populated_cache();
        let settings = DockSettings {
            weather_appearance: WeatherAppearance::Hourly,
            weather_detail_mode: WeatherDetailMode::PrecipWind,
            weather_unit: TemperatureUnit::Fahrenheit,
            ..DockSettings::default()
        };
        let style = build_weather_style_data(&cache, &settings).expect("styled data");
        assert_eq!(style.appearance, WeatherAppearance::Hourly);
        assert_eq!(style.detail, WeatherDetailMode::PrecipWind);
        assert_eq!(style.temp_short, "72°");
        assert_eq!(style.feels_like.as_deref(), Some("70°"));
        assert_eq!(style.lo_label.as_deref(), Some("57°"));
        assert_eq!(style.hi_label.as_deref(), Some("75°"));
        assert_eq!(style.range_permille, Some(800));
        assert_eq!(style.wind.as_deref(), Some("9 mph"));
        assert_eq!(style.precip_prob, Some(15));
        assert_eq!(style.hourly.len(), 3);
        assert_eq!(style.hourly[0].hour, "15");
        assert_eq!(style.hourly[0].temp, "73°");
    }

    #[test]
    fn missing_cache_fields_yield_none_without_panicking() {
        let cache = WeatherCache {
            temp_c: "10°".to_owned(),
            temp_c_val: Some(10.0),
            ..WeatherCache::default()
        };
        let settings = DockSettings {
            weather_appearance: WeatherAppearance::Range,
            ..DockSettings::default()
        };
        let style = build_weather_style_data(&cache, &settings).expect("styled data");
        assert_eq!(style.temp_short, "10°");
        assert_eq!(style.feels_like, None);
        assert_eq!(style.lo_label, None);
        assert_eq!(style.hi_label, None);
        assert_eq!(style.range_permille, None);
        assert_eq!(style.humidity, None);
        assert_eq!(style.wind, None);
        assert_eq!(style.precip_prob, None);
        assert_eq!(style.hourly.len(), 0);
    }

    #[test]
    fn equal_and_sub_degree_min_max_range_permille() {
        assert_eq!(
            compute_range_permille(Some(15.0), Some(15.0), Some(15.0)),
            Some(500)
        );
        assert_eq!(
            compute_range_permille(Some(18.0), Some(15.0), Some(15.0)),
            Some(940)
        );
        assert_eq!(
            compute_range_permille(Some(12.0), Some(15.0), Some(15.0)),
            Some(60)
        );
        assert_eq!(
            compute_range_permille(Some(10.5), Some(10.0), Some(10.5)),
            Some(940)
        );
        assert_eq!(
            compute_range_permille(Some(f64::NAN), Some(10.0), Some(20.0)),
            None
        );
    }

    #[test]
    fn negative_celsius_and_fahrenheit_mph_conversion() {
        let mut cache = populated_cache();
        cache.temp_c_val = Some(-4.0);
        cache.feels_like_c_val = Some(-9.0);
        cache.today_lo_c = Some(-10.0);
        cache.today_hi_c = Some(-1.0);
        cache.wind_kmh_val = Some(24.0);
        cache.hourly.truncate(2);
        cache.hourly[0].temp_c = -0.4;
        cache.hourly[1].temp_c = -40.0;

        let c_settings = DockSettings {
            weather_appearance: WeatherAppearance::Hourly,
            weather_unit: TemperatureUnit::Celsius,
            ..DockSettings::default()
        };
        let c_style = build_weather_style_data(&cache, &c_settings).expect("celsius style");
        assert_eq!(c_style.temp_short, "-4°");
        assert_eq!(c_style.feels_like.as_deref(), Some("-9°"));
        assert_eq!(c_style.lo_label.as_deref(), Some("-10°"));
        assert_eq!(c_style.hi_label.as_deref(), Some("-1°"));
        assert_eq!(c_style.hourly.len(), 2);
        assert_eq!(c_style.hourly[0].temp, "0°");
        assert_eq!(c_style.hourly[1].temp, "-40°");

        let f_settings = DockSettings {
            weather_appearance: WeatherAppearance::Hourly,
            weather_unit: TemperatureUnit::Fahrenheit,
            ..DockSettings::default()
        };
        let f_style = build_weather_style_data(&cache, &f_settings).expect("fahrenheit style");
        assert_eq!(f_style.temp_short, "25°");
        assert_eq!(f_style.feels_like.as_deref(), Some("16°"));
        assert_eq!(f_style.lo_label.as_deref(), Some("14°"));
        assert_eq!(f_style.hi_label.as_deref(), Some("30°"));
        assert_eq!(f_style.wind.as_deref(), Some("15 mph"));
        assert_eq!(f_style.hourly.len(), 2);
        assert_eq!(f_style.hourly[0].temp, "31°");
        assert_eq!(f_style.hourly[1].temp, "-40°");
    }

    #[test]
    fn precip_zero_is_distinct_from_unknown_and_short_hourly_is_preserved() {
        let mut cache = populated_cache();
        cache.hourly.truncate(1);
        cache.hourly[0].precip_prob = Some(0);
        let settings = DockSettings {
            weather_appearance: WeatherAppearance::Metrics,
            weather_detail_mode: WeatherDetailMode::PrecipWind,
            ..DockSettings::default()
        };
        let zero_style = build_weather_style_data(&cache, &settings).expect("zero precip");
        assert_eq!(zero_style.precip_prob, Some(0));
        assert_eq!(zero_style.hourly.len(), 1);

        cache.hourly[0].precip_prob = None;
        let unknown_style = build_weather_style_data(&cache, &settings).expect("unknown precip");
        assert_eq!(unknown_style.precip_prob, None);
    }
}
