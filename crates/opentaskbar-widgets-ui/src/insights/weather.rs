//! Hourly forecast and rain countdown of the weather flyout.

use std::borrow::Cow;
use std::time::Duration;

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{DockSettings, WidgetInsight};
use opentaskbar_ui::flyout::{FlyoutBlock, HourlyForecastItem};
use opentaskbar_widgets::insights::weather::{
    RainCountdown, minute_of_day_at, parse_hour_minute, rain_countdown,
};

use crate::WidgetRuntime;
use crate::insights::{duration_text, heading};
use crate::island::{weather_icon_color, weather_icon_glyph, weather_unit};
use crate::telemetry;

/// Maximum age of a weather fetch before its hourly points are treated as stale
/// for the rain countdown.
const MAX_COUNTDOWN_FETCH_AGE: Duration = Duration::from_mins(90);

/// Maximum columns rendered in [`FlyoutBlock::HourlyStrip`].
const HOURLY_STRIP_MAX_ITEMS: usize = 6;

fn format_hour_label(raw: &str, clock_24_hour: bool) -> String {
    let Some((hour, minute)) = parse_hour_minute(raw) else {
        return raw.to_owned();
    };
    if clock_24_hour {
        return format!("{hour:02}:{minute:02}");
    }
    let h12 = match hour % 12 {
        0 => 12,
        h => h,
    };
    let period = if hour < 12 {
        loc::t(loc::Key::ClockAm)
    } else {
        loc::t(loc::Key::ClockPm)
    };
    if minute == 0 {
        format!("{h12} {period}")
    } else {
        format!("{h12}:{minute:02} {period}")
    }
}

fn rain_countdown_text(countdown: RainCountdown) -> Cow<'static, str> {
    match countdown {
        RainCountdown::Starts { minutes } => Cow::Owned(loc::t(
            loc::Key::WeatherRainStartsIn.arg(&duration_text(minutes)),
        )),
        RainCountdown::Stops { minutes } => Cow::Owned(loc::t(
            loc::Key::WeatherRainStopsIn.arg(&duration_text(minutes)),
        )),
        RainCountdown::RainingNoEnd => Cow::Borrowed(loc::t(loc::Key::WeatherRainNow)),
        RainCountdown::NoRain { hours } => {
            Cow::Owned(loc::t(loc::Key::WeatherRainNone.arg(&hours.to_string())))
        }
        RainCountdown::Unknown => Cow::Borrowed(loc::t(loc::Key::WeatherRainUnknown)),
    }
}

pub(super) fn blocks(
    rt: &WidgetRuntime,
    widget_id: &str,
    settings: &DockSettings,
    is_dark: bool,
) -> Vec<FlyoutBlock> {
    let show_hourly = settings.insight_enabled(WidgetInsight::WeatherHourly);
    let show_rain = settings.insight_enabled(WidgetInsight::WeatherRainCountdown);
    if !show_hourly && !show_rain {
        return Vec::new();
    }

    let snap = rt.weather_snapshot_for_widget(widget_id, settings);
    let mut out = Vec::new();

    if show_hourly {
        out.push(heading(loc::Key::WeatherHourlyForecast));
        if snap.hourly.is_empty() {
            out.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                loc::Key::WeatherUnavailable,
            ))));
        } else {
            let unit = weather_unit(settings);
            let items: Vec<HourlyForecastItem> = snap
                .hourly
                .iter()
                .take(HOURLY_STRIP_MAX_ITEMS)
                .map(|pt| HourlyForecastItem {
                    label: format_hour_label(&pt.hour_label, settings.clock_24_hour),
                    glyph: weather_icon_glyph(pt.kind),
                    glyph_color: weather_icon_color(pt.kind, is_dark),
                    temp: telemetry::format_temperature_compact(pt.temp_c, unit),
                    precip_pct: pt.precip_prob,
                })
                .collect();
            out.push(FlyoutBlock::HourlyStrip(items));
        }
    }

    if show_rain {
        out.push(heading(loc::Key::WeatherRainCountdown));
        let stale = snap.fetch_failed
            || snap
                .last_fetch
                .is_some_and(|at| at.elapsed() > MAX_COUNTDOWN_FETCH_AGE);
        let raining_now = snap.temp_c_val.map(|_| {
            matches!(
                snap.kind,
                telemetry::WeatherKind::Rain | telemetry::WeatherKind::Storm
            )
        });
        // The hour labels use the time zone of the place, not of this device.
        let countdown = match snap.utc_offset_secs {
            Some(offset) if !stale => rain_countdown(
                &snap.hourly,
                minute_of_day_at(telemetry::unix_now_secs(), offset),
                raining_now,
            ),
            _ => RainCountdown::Unknown,
        };
        out.push(FlyoutBlock::Note(rain_countdown_text(countdown)));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hour_label_respects_12_and_24_hour_clock() {
        assert_eq!(format_hour_label("15:00", true), "15:00");
        assert_eq!(format_hour_label("00:00", true), "00:00");
        assert_eq!(format_hour_label("00:00", false), "12 AM");
        assert_eq!(format_hour_label("12:00", false), "12 PM");
        assert_eq!(format_hour_label("15:00", false), "3 PM");
        assert_eq!(format_hour_label("15:30", false), "3:30 PM");
    }

    #[test]
    fn disabled_weather_insights_emit_no_blocks() {
        let rt = WidgetRuntime::default();
        let settings = DockSettings::default();
        assert_eq!(
            blocks(&rt, "weather", &settings, true),
            Vec::<FlyoutBlock>::new()
        );
    }

    #[test]
    fn empty_hourly_shows_unavailable_note() {
        let rt = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        settings.set_insight_enabled(WidgetInsight::WeatherHourly, true);
        let out = blocks(&rt, "weather", &settings, true);
        assert_eq!(out.len(), 2);
        assert!(matches!(out[0], FlyoutBlock::SectionHeading(_)));
        assert_eq!(
            out[1],
            FlyoutBlock::Note(Cow::Borrowed(loc::t(loc::Key::WeatherUnavailable)))
        );
    }

    #[test]
    fn failed_fetch_suppresses_rain_countdown() {
        let rt = WidgetRuntime::default();
        {
            let mut cache = rt.weather.lock().expect("weather cache");
            cache.fetch_failed = true;
            cache.hourly = vec![telemetry::WeatherHourlyPoint {
                hour_label: "14:00".to_owned(),
                temp_c: 18.0,
                kind: telemetry::WeatherKind::Rain,
                precip_prob: Some(90),
            }];
        }
        let mut settings = DockSettings::default();
        settings.set_insight_enabled(WidgetInsight::WeatherRainCountdown, true);
        let out = blocks(&rt, "weather", &settings, true);
        assert_eq!(out.len(), 2);
        assert_eq!(
            out[1],
            FlyoutBlock::Note(Cow::Borrowed(loc::t(loc::Key::WeatherRainUnknown)))
        );
    }
}
