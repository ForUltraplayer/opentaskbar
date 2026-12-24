//! Rain countdown derived from the hourly forecast.

use crate::telemetry::{WeatherHourlyPoint, WeatherKind};

/// Minimum precipitation probability (percentage) for a non-precipitation weather
/// category to still count as rainy.
pub const RAIN_PROBABILITY_THRESHOLD: u8 = 60;

const MINUTES_PER_DAY: i32 = 24 * 60;
const HALF_DAY_MINUTES: i32 = 12 * 60;

/// Expected rain transition derived from the upcoming hourly forecast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RainCountdown {
    /// Dry now; rain is expected to start in `minutes`.
    Starts { minutes: u64 },
    /// Raining now; rain is expected to stop in `minutes`.
    Stops { minutes: u64 },
    /// Raining now with no dry hour in the available forecast.
    RainingNoEnd,
    /// Dry across all `hours` in the available forecast.
    NoRain { hours: usize },
    /// Forecast is missing, stale, or lacks precipitation information.
    Unknown,
}

/// Parses an `"HH:MM"` local hour label into `(hour, minute)` (`0..24`, `0..60`).
#[must_use]
pub fn parse_hour_minute(label: &str) -> Option<(u32, u32)> {
    let trimmed = label.trim();
    let (h, m) = trimmed.split_once(':')?;
    if h.is_empty() || m.len() != 2 {
        return None;
    }
    let hour: u32 = h.parse().ok()?;
    let minute: u32 = m.parse().ok()?;
    (hour < 24 && minute < 60).then_some((hour, minute))
}

/// Classifies one hourly point as rainy (`Some(true)`), dry (`Some(false)`),
/// or unknown (`None`).
///
/// An hour is rainy when its weather kind is `Rain` or `Storm`, or its
/// precipitation probability is at least [`RAIN_PROBABILITY_THRESHOLD`]. Snow is
/// not rain. A missing probability on a clear/cloudy hour is treated as unknown
/// rather than zero.
#[must_use]
pub const fn classify_rain_hour(point: &WeatherHourlyPoint) -> Option<bool> {
    match (point.kind, point.precip_prob) {
        (WeatherKind::Rain | WeatherKind::Storm, _) => Some(true),
        (WeatherKind::Snow, _) => Some(false),
        (_, Some(prob)) => Some(prob >= RAIN_PROBABILITY_THRESHOLD),
        (_, None) => None,
    }
}

/// Minute of the day at a place `utc_offset_secs` away from UTC.
#[must_use]
pub fn minute_of_day_at(unix_secs: u64, utc_offset_secs: i32) -> u32 {
    let local = i128::from(unix_secs) + i128::from(utc_offset_secs);
    (local.rem_euclid(24 * 60 * 60) / 60) as u32
}

/// Computes a rain countdown from `points` and `now_minute` (minute of day,
/// `0..1440`, in the time zone of the hour labels). `raining_now` is the current
/// observation; it decides while the first point still lies ahead.
///
/// Handles midnight wrap across consecutive hours and rejects stale forecasts
/// whose first hour has already ended (`offset <= -60`) or lies implausibly far
/// ahead (`offset > 90`).
#[must_use]
pub fn rain_countdown(
    points: &[WeatherHourlyPoint],
    now_minute: u32,
    raining_now: Option<bool>,
) -> RainCountdown {
    let Some(first) = points.first() else {
        return RainCountdown::Unknown;
    };
    let now = (now_minute % MINUTES_PER_DAY as u32) as i32;
    let Some((first_h, first_m)) = parse_hour_minute(&first.hour_label) else {
        return RainCountdown::Unknown;
    };
    let mut prev_mod = (first_h * 60 + first_m) as i32;
    let mut offset = prev_mod - now;
    if offset <= -HALF_DAY_MINUTES {
        offset += MINUTES_PER_DAY;
    } else if offset > HALF_DAY_MINUTES {
        offset -= MINUTES_PER_DAY;
    }
    // Reject forecasts whose first hour is already in the past or too far ahead.
    if offset <= -60 || offset > 90 {
        return RainCountdown::Unknown;
    }

    let mut offsets = Vec::with_capacity(points.len());
    offsets.push(offset);
    for point in &points[1..] {
        let Some((h, m)) = parse_hour_minute(&point.hour_label) else {
            return RainCountdown::Unknown;
        };
        let cur_mod = (h * 60 + m) as i32;
        let step = (cur_mod - prev_mod).rem_euclid(MINUTES_PER_DAY);
        if step == 0 {
            return RainCountdown::Unknown;
        }
        offset += step;
        offsets.push(offset);
        prev_mod = cur_mod;
    }

    let current = if offsets[0] <= 0 {
        classify_rain_hour(first)
    } else {
        raining_now
    };
    let Some(raining) = current else {
        return RainCountdown::Unknown;
    };
    let mut ahead = points
        .iter()
        .zip(&offsets)
        .filter(|&(_, &minutes)| minutes > 0)
        .map(|(point, &minutes)| (classify_rain_hour(point), minutes as u64));

    if raining {
        return ahead
            .find(|(rainy, _)| *rainy == Some(false))
            .map_or(RainCountdown::RainingNoEnd, |(_, minutes)| {
                RainCountdown::Stops { minutes }
            });
    }
    let mut all_known_dry = true;
    for (rainy, minutes) in ahead {
        match rainy {
            Some(true) => return RainCountdown::Starts { minutes },
            Some(false) => {}
            None => all_known_dry = false,
        }
    }
    if all_known_dry {
        RainCountdown::NoRain {
            hours: points.len(),
        }
    } else {
        RainCountdown::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(hour_label: &str, kind: WeatherKind, precip_prob: Option<u8>) -> WeatherHourlyPoint {
        WeatherHourlyPoint {
            hour_label: hour_label.to_owned(),
            temp_c: 18.0,
            kind,
            precip_prob,
        }
    }

    #[test]
    fn empty_list_is_unknown() {
        assert_eq!(rain_countdown(&[], 14 * 60, None), RainCountdown::Unknown);
    }

    #[test]
    fn missing_probability_is_not_treated_as_zero() {
        let points = [
            pt("14:00", WeatherKind::Clear, None),
            pt("15:00", WeatherKind::Clear, None),
        ];
        assert_eq!(
            rain_countdown(&points, 14 * 60 + 10, None),
            RainCountdown::Unknown
        );

        // First hour known dry (0%), second missing -> cannot claim dry for all hours.
        let mixed = [
            pt("14:00", WeatherKind::Clear, Some(0)),
            pt("15:00", WeatherKind::Cloudy, None),
        ];
        assert_eq!(
            rain_countdown(&mixed, 14 * 60 + 10, None),
            RainCountdown::Unknown
        );

        // Explicit 0% across all hours is known dry.
        let explicit_zero = [
            pt("14:00", WeatherKind::Clear, Some(0)),
            pt("15:00", WeatherKind::Cloudy, Some(0)),
        ];
        assert_eq!(
            rain_countdown(&explicit_zero, 14 * 60 + 10, None),
            RainCountdown::NoRain { hours: 2 }
        );
    }

    #[test]
    fn starts_stops_and_raining_no_end() {
        let starts = [
            pt("14:00", WeatherKind::Cloudy, Some(20)),
            pt("15:00", WeatherKind::Cloudy, Some(59)),
            pt("16:00", WeatherKind::Cloudy, Some(60)),
        ];
        assert_eq!(
            rain_countdown(&starts, 14 * 60 + 20, None),
            RainCountdown::Starts { minutes: 100 }
        );

        let stops = [
            pt("14:00", WeatherKind::Rain, None),
            pt("15:00", WeatherKind::Storm, Some(90)),
            pt("16:00", WeatherKind::Cloudy, Some(10)),
        ];
        assert_eq!(
            rain_countdown(&stops, 14 * 60 + 15, None),
            RainCountdown::Stops { minutes: 105 }
        );

        let no_end = [
            pt("14:00", WeatherKind::Rain, None),
            pt("15:00", WeatherKind::Rain, Some(80)),
        ];
        assert_eq!(
            rain_countdown(&no_end, 14 * 60 + 5, None),
            RainCountdown::RainingNoEnd
        );
    }

    #[test]
    fn midnight_wrap_handles_starts_stops_and_upcoming_first_hour() {
        let wrap_starts = [
            pt("23:00", WeatherKind::Clear, Some(0)),
            pt("00:00", WeatherKind::Cloudy, Some(10)),
            pt("01:00", WeatherKind::Rain, Some(80)),
        ];
        assert_eq!(
            rain_countdown(&wrap_starts, 23 * 60 + 30, None),
            RainCountdown::Starts { minutes: 90 }
        );

        let wrap_stops = [
            pt("23:00", WeatherKind::Rain, Some(90)),
            pt("00:00", WeatherKind::Rain, Some(70)),
            pt("01:00", WeatherKind::Clear, Some(0)),
        ];
        assert_eq!(
            rain_countdown(&wrap_stops, 23 * 60 + 30, None),
            RainCountdown::Stops { minutes: 90 }
        );

        // First point is already the next hour across midnight.
        let next_hour_midnight = [
            pt("00:00", WeatherKind::Rain, Some(75)),
            pt("01:00", WeatherKind::Clear, Some(5)),
        ];
        assert_eq!(
            rain_countdown(&next_hour_midnight, 23 * 60 + 30, Some(false)),
            RainCountdown::Starts { minutes: 30 }
        );
    }

    #[test]
    fn past_hours_are_rejected_as_stale() {
        let old = [
            pt("12:00", WeatherKind::Clear, Some(0)),
            pt("13:00", WeatherKind::Rain, Some(80)),
        ];
        assert_eq!(rain_countdown(&old, 14 * 60, None), RainCountdown::Unknown);

        // Across midnight: 23:00 is already ended at 00:20.
        let old_midnight = [
            pt("23:00", WeatherKind::Rain, Some(80)),
            pt("00:00", WeatherKind::Clear, Some(0)),
        ];
        assert_eq!(
            rain_countdown(&old_midnight, 20, None),
            RainCountdown::Unknown
        );
    }

    #[test]
    fn current_observation_decides_before_the_first_hour() {
        let dry_ahead = [
            pt("15:00", WeatherKind::Clear, Some(0)),
            pt("16:00", WeatherKind::Clear, Some(0)),
        ];
        let now = 14 * 60 + 20;
        assert_eq!(
            rain_countdown(&dry_ahead, now, Some(true)),
            RainCountdown::Stops { minutes: 40 }
        );
        assert_eq!(
            rain_countdown(&dry_ahead, now, Some(false)),
            RainCountdown::NoRain { hours: 2 }
        );
        assert_eq!(
            rain_countdown(&dry_ahead, now, None),
            RainCountdown::Unknown
        );

        let wet_ahead = [pt("15:00", WeatherKind::Rain, Some(90))];
        assert_eq!(
            rain_countdown(&wet_ahead, now, Some(true)),
            RainCountdown::RainingNoEnd
        );
    }

    #[test]
    fn snow_is_not_reported_as_rain() {
        let snow = [
            pt("14:00", WeatherKind::Snow, Some(90)),
            pt("15:00", WeatherKind::Snow, Some(90)),
        ];
        assert_eq!(
            rain_countdown(&snow, 14 * 60, None),
            RainCountdown::NoRain { hours: 2 }
        );
    }

    #[test]
    fn minute_of_day_uses_the_offset_of_the_place() {
        let midnight_utc = 1_700_006_400;
        assert_eq!(minute_of_day_at(midnight_utc, 0), 0);
        assert_eq!(minute_of_day_at(midnight_utc, 3 * 3600), 3 * 60);
        assert_eq!(minute_of_day_at(midnight_utc, -5 * 3600), 19 * 60);
        assert_eq!(minute_of_day_at(midnight_utc, 5 * 3600 + 1800), 5 * 60 + 30);
    }
}
