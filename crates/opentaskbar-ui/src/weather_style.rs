//! Styled Weather dock chip data, shared text helpers, and width layout.
//!
//! Kept independent from `chip_spec.rs` so the default [`WeatherAppearance::Original`]
//! path pays zero extra allocation or measurement cost.

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{WeatherAppearance, WeatherDetailMode};
use opentaskbar_design::fonts::{scaled_role_size, scaled_size};
use opentaskbar_design::tokens::TypeRole;
use opentaskbar_widgets::telemetry::WeatherKind;

use crate::chip_spec::{WidgetChipSpec, format_percent};

/// One compact upcoming-hour slot for [`WeatherAppearance::Hourly`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeatherHourlyChipPoint {
    /// Two-digit local hour label (e.g. `"15"`).
    pub hour: String,
    /// Compact temperature label (e.g. `"23°"`).
    pub temp: String,
    /// Semantic weather category for the hour.
    pub kind: WeatherKind,
}

/// Optional styled payload attached to [`WidgetChipSpec::Weather`] when an opt-in
/// appearance (`Classic`, `Range`, `Pill`, `Metrics`, `Hourly`, `Compact`) is active.
///
/// `None` on `WidgetChipSpec::Weather` always means [`WeatherAppearance::Original`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeatherChipStyleData {
    pub appearance: WeatherAppearance,
    pub detail: WeatherDetailMode,
    /// Compact temperature without unit suffix when appropriate (e.g. `"22°"`).
    pub temp_short: String,
    /// Compact apparent temperature (e.g. `"21°"`), if available.
    pub feels_like: Option<String>,
    /// Daily low temperature (e.g. `"14°"`), if available.
    pub lo_label: Option<String>,
    /// Daily high temperature (e.g. `"24°"`), if available.
    pub hi_label: Option<String>,
    /// Normalized position of current temperature in `[lo, hi]` as permille (`60..=940`).
    /// Stored as an integer so chip cache keys stay deterministic without float jitter.
    pub range_permille: Option<u16>,
    /// Localized humidity string (e.g. `"%48"` or `"48%"`), if available.
    pub humidity: Option<String>,
    /// Formatted wind speed in the active unit (e.g. `"14 km/sa"` or `"9 mph"`), if available.
    pub wind: Option<String>,
    /// Current/next-hour precipitation probability (`0..=100`), if available.
    pub precip_prob: Option<u8>,
    /// Up to 3 upcoming hourly forecast points for [`WeatherAppearance::Hourly`].
    pub hourly: Vec<WeatherHourlyChipPoint>,
    /// Compact card-preview sizing (mirrors `.is-mini` in the settings preview cards).
    pub mini: bool,
}

impl WeatherChipStyleData {
    #[must_use]
    pub fn range_ratio(&self) -> Option<f32> {
        self.range_permille
            .map(|p| (f32::from(p) / 1000.0).clamp(0.06, 0.94))
    }
}

/// Formats `"Feels 21°"` / `"His. 21°"` using the localized short label.
#[must_use]
pub fn format_feels_short(feels: &str) -> String {
    loc::t_fmt("WeatherFeelsShort", &[feels])
}

/// Formats precipitation probability using the locale's percent pattern.
#[must_use]
pub fn format_precip_percent(precip: u8) -> String {
    format_percent(u32::from(precip.min(100)))
}

/// Formats `"Rain 80%"` / `"Yağış %80"` using the localized short label.
#[must_use]
pub fn format_precip_short(precip: u8) -> String {
    let pct = format_precip_percent(precip);
    loc::t_fmt("WeatherPrecipShort", &[&pct])
}

fn join_non_empty(left: &str, right: &str) -> String {
    match (left.trim(), right.trim()) {
        ("", "") => String::new(),
        (a, "") => a.to_owned(),
        ("", b) => b.to_owned(),
        (a, b) => format!("{a} · {b}"),
    }
}

/// Secondary summary string shared across Range, Hourly, and detail helpers.
#[must_use]
pub fn secondary_text(
    place: &str,
    condition: &str,
    style: &WeatherChipStyleData,
    short_form: bool,
) -> String {
    match style.detail.resolved() {
        WeatherDetailMode::Minimal => String::new(),
        WeatherDetailMode::FeelsLike => style
            .feels_like
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(format_feels_short)
            .unwrap_or_default(),
        WeatherDetailMode::PrecipWind => {
            let precip = style
                .precip_prob
                .map(format_precip_percent)
                .unwrap_or_default();
            let wind = style.wind.as_deref().unwrap_or("");
            join_non_empty(&precip, wind)
        }
        WeatherDetailMode::City | WeatherDetailMode::Unknown => {
            if short_form {
                if place.trim().is_empty() {
                    condition.trim().to_owned()
                } else {
                    place.trim().to_owned()
                }
            } else {
                join_non_empty(place, condition)
            }
        }
    }
}

/// Headline of [`WeatherAppearance::Classic`] and what follows the temperature below it.
/// Without a headline the chip shows the temperature alone.
#[must_use]
pub fn classic_lines(
    place: &str,
    condition: &str,
    style: &WeatherChipStyleData,
) -> (String, String) {
    let (place, condition) = (place.trim(), condition.trim());
    if style.detail.resolved() == WeatherDetailMode::Minimal {
        return (String::new(), String::new());
    }
    if condition.is_empty() {
        return (place.to_owned(), String::new());
    }
    let detail = match style.detail.resolved() {
        WeatherDetailMode::FeelsLike => style
            .feels_like
            .as_deref()
            .filter(|feels| !feels.is_empty())
            .map(format_feels_short),
        WeatherDetailMode::PrecipWind => {
            let precip = style.precip_prob.map(format_precip_percent);
            let joined = join_non_empty(
                precip.as_deref().unwrap_or_default(),
                style.wind.as_deref().unwrap_or_default(),
            );
            Some(joined).filter(|joined| !joined.is_empty())
        }
        _ => None,
    };
    (
        condition.to_owned(),
        detail.unwrap_or_else(|| place.to_owned()),
    )
}

/// Condition text and optional trailing tag for [`WeatherAppearance::Pill`].
#[must_use]
pub fn pill_parts(place: &str, condition: &str, style: &WeatherChipStyleData) -> (String, String) {
    match style.detail.resolved() {
        WeatherDetailMode::Minimal => (String::new(), String::new()),
        WeatherDetailMode::FeelsLike => {
            let cond = style
                .feels_like
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(format_feels_short)
                .unwrap_or_else(|| condition.trim().to_owned());
            let tag = if style.mini {
                String::new()
            } else {
                place.trim().to_owned()
            };
            (cond, tag)
        }
        WeatherDetailMode::PrecipWind => {
            let cond = style
                .precip_prob
                .map(format_precip_percent)
                .unwrap_or_else(|| condition.trim().to_owned());
            let tag = if style.mini {
                String::new()
            } else {
                style
                    .wind
                    .clone()
                    .unwrap_or_else(|| place.trim().to_owned())
            };
            (cond, tag)
        }
        WeatherDetailMode::City | WeatherDetailMode::Unknown => (
            condition.trim().to_owned(),
            if style.mini {
                String::new()
            } else {
                place.trim().to_owned()
            },
        ),
    }
}

/// Left sub-label under temperature for [`WeatherAppearance::Metrics`].
#[must_use]
pub fn metrics_sub_label(place: &str, style: &WeatherChipStyleData) -> String {
    match style.detail.resolved() {
        WeatherDetailMode::Minimal => String::new(),
        WeatherDetailMode::City | WeatherDetailMode::Unknown => place.trim().to_owned(),
        WeatherDetailMode::PrecipWind => style
            .precip_prob
            .map(format_precip_short)
            .unwrap_or_else(|| place.trim().to_owned()),
        WeatherDetailMode::FeelsLike => style
            .feels_like
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(format_feels_short)
            .unwrap_or_else(|| place.trim().to_owned()),
    }
}

/// Compact sub-label under temperature for [`WeatherAppearance::Compact`].
#[must_use]
pub fn compact_sub_label(place: &str, style: &WeatherChipStyleData) -> String {
    match style.detail.resolved() {
        WeatherDetailMode::Minimal => String::new(),
        WeatherDetailMode::FeelsLike => style
            .feels_like
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(format_feels_short)
            .unwrap_or_default(),
        WeatherDetailMode::PrecipWind => style
            .precip_prob
            .map(format_precip_percent)
            .unwrap_or_default(),
        WeatherDetailMode::City | WeatherDetailMode::Unknown => place.trim().to_owned(),
    }
}

/// Between the temperature and the detail after it in [`WeatherAppearance::Classic`].
pub const CLASSIC_GAP: f32 = 7.0;

/// Nominal minimum width (DIPs) for a styled Weather appearance.
#[must_use]
pub fn weather_styled_base_width(appearance: WeatherAppearance, mini: bool) -> f32 {
    match (appearance.resolved(), mini) {
        (WeatherAppearance::Classic, false) => 120.0,
        (WeatherAppearance::Classic, true) => 92.0,
        (WeatherAppearance::Range, false) => 164.0,
        (WeatherAppearance::Range, true) => 122.0,
        (WeatherAppearance::Pill, false) => 152.0,
        (WeatherAppearance::Pill, true) => 104.0,
        (WeatherAppearance::Metrics, false) => 160.0,
        (WeatherAppearance::Metrics, true) => 120.0,
        (WeatherAppearance::Hourly, false) => 176.0,
        (WeatherAppearance::Hourly, true) => 120.0,
        (WeatherAppearance::Compact, false) => 96.0,
        (WeatherAppearance::Compact, true) => 78.0,
        (WeatherAppearance::Original | WeatherAppearance::Unknown, _) => 120.0,
    }
}

/// Computes content-fitted width in DIPs for styled Weather chips.
///
/// Returns `None` when `spec` is not a styled `WidgetChipSpec::Weather` so
/// [`WeatherAppearance::Original`] keeps its exact existing width calculation.
pub fn weather_styled_width_dips(
    spec: &WidgetChipSpec,
    base_width: f32,
    measure: &impl Fn(&str, f32, bool) -> f32,
) -> Option<f32> {
    let WidgetChipSpec::Weather {
        available,
        temp,
        place,
        condition,
        style: Some(style),
        ..
    } = spec
    else {
        return None;
    };

    let appearance = style.appearance.resolved();
    if appearance.is_original() {
        return None;
    }

    if !available {
        let fallback = base_width
            .max(36.0 + measure(condition, scaled_role_size(TypeRole::ChipSecondary), false));
        return Some(fallback);
    }

    let mini = style.mini;
    let icon_sz = if mini { 15.0 } else { 20.0 };
    let pad_x = if mini { 8.0 } else { 10.0 };
    let gap = if mini { 5.0 } else { 8.0 };

    let content_w =
        match appearance {
            WeatherAppearance::Classic => {
                let (headline, detail) = classic_lines(place, condition, style);
                let text_w = if headline.is_empty() {
                    measure(temp, scaled_size(if mini { 11.0 } else { 14.5 }), true)
                } else {
                    let headline_sz = scaled_size(if mini { 11.0 } else { 13.0 });
                    let (temp_sz, detail_sz) = if mini { (9.0, 9.0) } else { (11.0, 10.0) };
                    let mut below = measure(temp, scaled_size(temp_sz), true);
                    if !detail.is_empty() {
                        below += CLASSIC_GAP + measure(&detail, scaled_size(detail_sz), false);
                    }
                    measure(&headline, headline_sz, true).max(below)
                };
                let text_w = text_w.clamp(32.0, if mini { 96.0 } else { 150.0 });
                // The larger icon of this look takes the place of the headline's own gap.
                pad_x * 2.0 + icon_sz + 4.0 + gap + text_w + 4.0
            }
            WeatherAppearance::Range => {
                let temp_sz = scaled_size(if mini { 10.5 } else { 14.0 });
                let temp_w =
                    measure(&style.temp_short, temp_sz, true).max(if mini { 20.0 } else { 26.0 });
                let lo = style.lo_label.as_deref().unwrap_or("—");
                let hi = style.hi_label.as_deref().unwrap_or("—");
                let lbl_sz = scaled_size(if mini { 8.5 } else { 10.0 });
                let lo_hi_w = measure(lo, lbl_sz, false) + measure(hi, lbl_sz, true) + 12.0;
                let meta_w = if mini {
                    0.0
                } else {
                    let meta = secondary_text(place, condition, style, false);
                    if meta.is_empty() {
                        0.0
                    } else {
                        measure(&meta, scaled_size(9.5), false).min(136.0)
                    }
                };
                let box_w = lo_hi_w.max(meta_w).max(if mini { 66.0 } else { 96.0 });
                pad_x * 2.0 + icon_sz + gap + temp_w + gap + box_w + 4.0
            }
            WeatherAppearance::Pill => {
                let shell_pad = if mini { 14.0 } else { 20.0 };
                let inner_gap = if mini { 4.5 } else { 7.0 };
                let temp_sz = scaled_size(if mini { 10.0 } else { 13.0 });
                let temp_w = measure(temp, temp_sz, true).max(if mini { 24.0 } else { 30.0 });
                let (cond, tag) = pill_parts(place, condition, style);
                let cond_w = if cond.is_empty() {
                    0.0
                } else {
                    inner_gap
                        + measure(&cond, scaled_size(if mini { 9.0 } else { 11.0 }), false)
                            .min(if mini { 62.0 } else { 96.0 })
                };
                let tag_w = if tag.is_empty() {
                    0.0
                } else {
                    inner_gap
                        + 12.0
                        + measure(&tag, scaled_size(if mini { 8.0 } else { 10.0 }), true)
                            .min(if mini { 54.0 } else { 84.0 })
                };
                let outer_pad = if mini { 8.0 } else { 10.0 };
                outer_pad + shell_pad + icon_sz + inner_gap + temp_w + cond_w + tag_w + 4.0
            }
            WeatherAppearance::Metrics => {
                let temp_sz = scaled_size(if mini { 10.5 } else { 13.5 });
                let temp_w = measure(temp, temp_sz, true).max(if mini { 24.0 } else { 30.0 });
                let sub = metrics_sub_label(place, style);
                let sub_w =
                    if sub.is_empty() {
                        0.0
                    } else {
                        measure(&sub, scaled_size(if mini { 8.0 } else { 9.5 }), false)
                            .min(if mini { 56.0 } else { 88.0 })
                    };
                let left_col_w = temp_w.max(sub_w);
                let hum = style.humidity.as_deref().unwrap_or("—");
                let wind = style.wind.as_deref().unwrap_or("—");
                let m_sz = scaled_size(if mini { 8.5 } else { 10.5 });
                let m_icon = if mini { 11.0 } else { 13.0 };
                let right_w = m_icon
                    + measure(hum, m_sz, true)
                        .max(measure(wind, m_sz, true))
                        .min(if mini { 56.0 } else { 78.0 });
                let div_gap = if mini { 10.0 } else { 15.0 };
                pad_x * 2.0 + icon_sz + (gap * 0.75) + left_col_w + div_gap + right_w + 4.0
            }
            WeatherAppearance::Hourly => {
                let temp_sz = scaled_size(if mini { 10.5 } else { 13.5 });
                let temp_w =
                    measure(&style.temp_short, temp_sz, true).max(if mini { 20.0 } else { 26.0 });
                let extra_w = if mini {
                    0.0
                } else {
                    let extra = secondary_text(place, condition, style, true);
                    if extra.is_empty() {
                        0.0
                    } else {
                        measure(&extra, scaled_size(10.0), false).min(78.0)
                    }
                };
                let now_col_w = temp_w.max(extra_w);
                let max_slots = if mini { 2 } else { 3 };
                let slot_count = style.hourly.len().min(max_slots);
                let slot_w = if mini { 27.0 } else { 32.0 };
                let slot_gap = if mini { 3.0 } else { 5.0 };
                let strip_w = if slot_count == 0 {
                    if mini { 27.0 } else { 34.0 }
                } else {
                    slot_count as f32 * slot_w + (slot_count.saturating_sub(1)) as f32 * slot_gap
                };
                pad_x * 2.0 + icon_sz + (gap * 0.7) + now_col_w + gap + strip_w + 4.0
            }
            WeatherAppearance::Compact => {
                let orb = if mini { 20.0 } else { 26.0 };
                let temp_sz = scaled_size(if mini { 10.5 } else { 13.5 });
                let temp_w = measure(temp, temp_sz, true).max(if mini { 24.0 } else { 30.0 });
                let sub = compact_sub_label(place, style);
                let sub_w =
                    if sub.is_empty() {
                        0.0
                    } else {
                        measure(&sub, scaled_size(if mini { 8.0 } else { 9.5 }), false)
                            .min(if mini { 52.0 } else { 78.0 })
                    };
                pad_x * 2.0 + orb + gap + temp_w.max(sub_w) + 4.0
            }
            WeatherAppearance::Original | WeatherAppearance::Unknown => return None,
        };

    let min_w = weather_styled_base_width(appearance, mini);
    let floor = if mini { min_w } else { base_width.max(min_w) };
    Some(content_w.max(floor).ceil())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atmosphere::SkyTime;

    fn sample_style(
        appearance: WeatherAppearance,
        detail: WeatherDetailMode,
        mini: bool,
    ) -> WeatherChipStyleData {
        WeatherChipStyleData {
            appearance,
            detail,
            temp_short: "22°".to_owned(),
            feels_like: Some("21°".to_owned()),
            lo_label: Some("14°".to_owned()),
            hi_label: Some("24°".to_owned()),
            range_permille: Some(800),
            humidity: Some("48%".to_owned()),
            wind: Some("14 km/h".to_owned()),
            precip_prob: Some(5),
            hourly: vec![
                WeatherHourlyChipPoint {
                    hour: "15".to_owned(),
                    temp: "23°".to_owned(),
                    kind: WeatherKind::Clear,
                },
                WeatherHourlyChipPoint {
                    hour: "16".to_owned(),
                    temp: "22°".to_owned(),
                    kind: WeatherKind::Clear,
                },
                WeatherHourlyChipPoint {
                    hour: "17".to_owned(),
                    temp: "20°".to_owned(),
                    kind: WeatherKind::Cloudy,
                },
            ],
            mini,
        }
    }

    fn weather_spec(available: bool, style: Option<WeatherChipStyleData>) -> WidgetChipSpec {
        WidgetChipSpec::Weather {
            sky_time: SkyTime::default(),
            available,
            icon_only: false,
            icon_color: (245, 185, 66),
            kind: WeatherKind::Clear,
            temp: "22°C".to_owned(),
            place: "Istanbul".to_owned(),
            condition: "Clear".to_owned(),
            today_range: Some("24° / 14°".to_owned()),
            style: style.map(Box::new),
        }
    }

    #[test]
    fn original_weather_returns_none_from_styled_width() {
        let spec = weather_spec(true, None);
        let measure = |text: &str, size: f32, _: bool| text.chars().count() as f32 * size * 0.55;
        assert_eq!(weather_styled_width_dips(&spec, 196.0, &measure), None);
    }

    #[test]
    fn all_six_appearances_produce_positive_widths_in_full_and_mini() {
        let measure = |text: &str, size: f32, _: bool| text.chars().count() as f32 * size * 0.55;
        for appearance in [
            WeatherAppearance::Classic,
            WeatherAppearance::Range,
            WeatherAppearance::Pill,
            WeatherAppearance::Metrics,
            WeatherAppearance::Hourly,
            WeatherAppearance::Compact,
        ] {
            for detail in WeatherDetailMode::ALL {
                let full_spec = weather_spec(true, Some(sample_style(appearance, detail, false)));
                let mini_spec = weather_spec(true, Some(sample_style(appearance, detail, true)));
                let full_w = weather_styled_width_dips(&full_spec, 96.0, &measure)
                    .expect("styled full width");
                let mini_w = weather_styled_width_dips(&mini_spec, 78.0, &measure)
                    .expect("styled mini width");
                assert!(full_w >= weather_styled_base_width(appearance, false));
                assert!(mini_w >= weather_styled_base_width(appearance, true));
                assert!(mini_w <= full_w + 4.0);
            }
        }
    }

    #[test]
    fn missing_optional_data_degrades_without_panic() {
        let measure = |text: &str, size: f32, _: bool| text.chars().count() as f32 * size * 0.55;
        for appearance in [
            WeatherAppearance::Classic,
            WeatherAppearance::Range,
            WeatherAppearance::Pill,
            WeatherAppearance::Metrics,
            WeatherAppearance::Hourly,
            WeatherAppearance::Compact,
        ] {
            let empty_style = WeatherChipStyleData {
                appearance,
                detail: WeatherDetailMode::PrecipWind,
                temp_short: "22°".to_owned(),
                feels_like: None,
                lo_label: None,
                hi_label: None,
                range_permille: None,
                humidity: None,
                wind: None,
                precip_prob: None,
                hourly: Vec::new(),
                mini: false,
            };
            let spec = weather_spec(true, Some(empty_style));
            let w = weather_styled_width_dips(&spec, 96.0, &measure).expect("width");
            assert!(w.is_finite() && w > 0.0);
        }

        let unavailable = weather_spec(
            false,
            Some(sample_style(
                WeatherAppearance::Range,
                WeatherDetailMode::City,
                false,
            )),
        );
        let w =
            weather_styled_width_dips(&unavailable, 120.0, &measure).expect("unavailable width");
        assert!(w >= 120.0);
    }

    #[test]
    fn precip_zero_differs_from_unknown_across_all_label_helpers() {
        let mut zero = sample_style(
            WeatherAppearance::Pill,
            WeatherDetailMode::PrecipWind,
            false,
        );
        zero.precip_prob = Some(0);
        let mut unknown = zero.clone();
        unknown.precip_prob = None;

        let zero_pct = format_precip_percent(0);
        assert!(secondary_text("Istanbul", "Clear", &zero, false).contains(&zero_pct));
        assert!(!secondary_text("Istanbul", "Clear", &unknown, false).contains(&zero_pct));

        assert!(
            classic_lines("Istanbul", "Clear", &zero)
                .1
                .contains(&zero_pct)
        );
        assert!(
            !classic_lines("Istanbul", "Clear", &unknown)
                .1
                .contains(&zero_pct)
        );

        assert_eq!(pill_parts("Istanbul", "Clear", &zero).0, zero_pct);
        assert_eq!(pill_parts("Istanbul", "Clear", &unknown).0, "Clear");

        assert!(metrics_sub_label("Istanbul", &zero).contains(&zero_pct));
        assert_eq!(metrics_sub_label("Istanbul", &unknown), "Istanbul");

        assert_eq!(compact_sub_label("Istanbul", &zero), zero_pct);
        assert_eq!(compact_sub_label("Istanbul", &unknown), "");
    }

    #[test]
    fn the_condition_leads_the_classic_look_and_its_detail_follows_the_temperature() {
        let read = |detail, place: &str, condition: &str| {
            let style = sample_style(WeatherAppearance::Classic, detail, false);
            classic_lines(place, condition, &style)
        };
        let lines = |headline: &str, detail: &str| (headline.to_owned(), detail.to_owned());
        assert_eq!(
            read(WeatherDetailMode::City, "Istanbul", "Clear"),
            lines("Clear", "Istanbul")
        );
        assert_eq!(
            read(WeatherDetailMode::FeelsLike, "Istanbul", "Clear"),
            lines("Clear", &format_feels_short("21°"))
        );
        assert_eq!(
            read(WeatherDetailMode::Minimal, "Istanbul", "Clear"),
            lines("", "")
        );
        assert_eq!(
            read(WeatherDetailMode::City, "Istanbul", ""),
            lines("Istanbul", "")
        );
    }

    #[test]
    fn long_city_name_and_short_hourly_stay_bounded() {
        let measure = |text: &str, size: f32, _: bool| text.chars().count() as f32 * size * 0.55;
        let long_place = "Llanfairpwllgwyngyllgogerychwyrndrobwllllantysiliogogogoch";
        for appearance in [
            WeatherAppearance::Classic,
            WeatherAppearance::Range,
            WeatherAppearance::Pill,
            WeatherAppearance::Metrics,
            WeatherAppearance::Hourly,
            WeatherAppearance::Compact,
        ] {
            let mut style = sample_style(appearance, WeatherDetailMode::City, false);
            style.hourly.truncate(1);
            let mut spec = weather_spec(true, Some(style));
            if let WidgetChipSpec::Weather { place, .. } = &mut spec {
                *place = long_place.to_owned();
            }
            let w = weather_styled_width_dips(&spec, 96.0, &measure).expect("bounded width");
            assert!(w.is_finite() && w <= 320.0, "{appearance:?} width={w}");
        }
    }

    #[test]
    fn dock_surface_key_invalidates_on_style_changes_and_precip_zero_vs_none() {
        use crate::chip_spec::{ChipChrome, WidgetInteraction};

        let key_for = |style: Option<WeatherChipStyleData>| {
            let spec = weather_spec(true, style);
            let mut out = String::new();
            spec.write_dock_surface_key(
                &mut out,
                (160.0, 38.0),
                true,
                (None, 0.0),
                WidgetInteraction::Idle,
                ChipChrome::Glass,
            );
            out
        };

        let original = key_for(None);
        let classic = key_for(Some(sample_style(
            WeatherAppearance::Classic,
            WeatherDetailMode::City,
            false,
        )));
        let classic_same = key_for(Some(sample_style(
            WeatherAppearance::Classic,
            WeatherDetailMode::City,
            false,
        )));
        let range = key_for(Some(sample_style(
            WeatherAppearance::Range,
            WeatherDetailMode::City,
            false,
        )));
        let mut precip_zero = sample_style(
            WeatherAppearance::Pill,
            WeatherDetailMode::PrecipWind,
            false,
        );
        precip_zero.precip_prob = Some(0);
        let mut precip_none = precip_zero.clone();
        precip_none.precip_prob = None;
        let mut mini = precip_zero.clone();
        mini.mini = true;

        assert_eq!(classic, classic_same);
        assert_ne!(original, classic);
        assert_ne!(classic, range);
        assert_ne!(key_for(Some(precip_zero)), key_for(Some(precip_none)));
        assert_ne!(
            key_for(Some(mini)),
            key_for(Some(sample_style(
                WeatherAppearance::Pill,
                WeatherDetailMode::PrecipWind,
                false,
            )))
        );
    }
}
