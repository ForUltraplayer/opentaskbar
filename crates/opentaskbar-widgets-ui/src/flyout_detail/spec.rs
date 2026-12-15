#![allow(clippy::map_unwrap_or)]
use crate::*;
use opentaskbar_ui::atmosphere::{
    AnalyticsAtmosphereKind, AudioMood, BrightnessMood, CountdownMood, DayArcPhase, SkyTime,
    StorageMood, SurfaceAtmosphere, TimerMood,
};
use opentaskbar_ui::flyout::FlyoutButton;
use opentaskbar_widgets::telemetry::TrafficWindow;

/// Shared refresh button for flyout detail specs (row id 1).
fn refresh_button() -> FlyoutButton {
    FlyoutButton::new(1, loc::t("AiUsageRefresh"), false).with_glyph(0xE72C)
}

/// Shared tail of the finance flyouts: hero, caller-supplied middle blocks
/// (period bar / chart), optional metric tiles, then footer button bar.
fn finance_flyout_with_footer(
    atmosphere: Option<SurfaceAtmosphere>,
    hero: FlyoutBlock,
    middle: Vec<FlyoutBlock>,
    tiles: Vec<(String, String)>,
    footer_buttons: Vec<FlyoutButton>,
    width_dips: f32,
) -> FlyoutSpec {
    let mut blocks = vec![hero];
    blocks.extend(middle);
    if !tiles.is_empty() {
        blocks.push(FlyoutBlock::MetricColumns(tiles));
    }
    if !footer_buttons.is_empty() {
        blocks.push(FlyoutBlock::ButtonBar(footer_buttons));
    }
    FlyoutSpec {
        atmosphere,
        title: String::new(),
        subtitle: None,
        width_dips,
        blocks,
    }
}

fn finance_market_atmosphere(has_change: bool, positive: bool) -> SurfaceAtmosphere {
    let trend = if !has_change {
        telemetry::MarketTrend::Flat
    } else if positive {
        telemetry::MarketTrend::Bullish
    } else {
        telemetry::MarketTrend::Bearish
    };
    SurfaceAtmosphere::Market(trend)
}

/// One normalized live/offline channel row for the streaming flyouts.
struct StreamFlyoutChannel {
    login: String,
    display_name: String,
    category: String,
    is_live: bool,
    followers: Option<u64>,
    title: String,
    viewers: u64,
}

/// Shared Twitch/Kick flyout builder. Live rows are followed by offline rows,
/// mapped to unified action row IDs `100..` alongside the exact login snapshot,
/// avoiding TOCTOU mismatches if a poll completes while the flyout is open.
#[allow(clippy::too_many_arguments)]
fn stream_flyout_with_logins<FC, FL>(
    cache_empty: bool,
    cache_error: bool,
    live: Vec<StreamFlyoutChannel>,
    offline: Vec<StreamFlyoutChannel>,
    primary: Option<StreamFlyoutChannel>,
    live_count: u16,
    title_key: &str,
    live_now_key: &str,
    all_offline_key: &str,
    offline_section_key: &str,
    hero_color: (u8, u8, u8),
    live_color: (u8, u8, u8),
    offline_color: (u8, u8, u8),
    format_count: FC,
    followers_label: FL,
    atmosphere: SurfaceAtmosphere,
) -> (FlyoutSpec, Vec<String>)
where
    FC: Fn(u64) -> String,
    FL: Fn(u64) -> String,
{
    let status = if live_count > 0 {
        loc::t_fmt(live_now_key, &[&live_count.to_string()])
    } else {
        loc::t(all_offline_key)
    };
    let hero_right_value = if let Some(primary) = &primary {
        if primary.is_live {
            format_count(primary.viewers)
        } else if let Some(followers) = primary.followers {
            format_count(followers)
        } else {
            "0".to_owned()
        }
    } else {
        live_count.to_string()
    };
    let mut row_logins: Vec<String> = Vec::new();
    let mut blocks = vec![FlyoutBlock::HeroHeader {
        glyph: 0xE93E,
        glyph_color: hero_color,
        title: loc::t(title_key),
        subtitle: Some(status),
        right_value: Some(hero_right_value),
    }];
    if cache_empty {
        blocks.push(FlyoutBlock::Note(if cache_error {
            loc::t("SystemDataUnavailable")
        } else {
            loc::t("AiUsageStatusLoading")
        }));
    } else {
        for channel in &live {
            let id = 100 + row_logins.len() as u32;
            row_logins.push(channel.login.clone());
            let mut parts: Vec<String> = Vec::with_capacity(3);
            if !channel.category.is_empty() {
                parts.push(channel.category.clone());
            }
            if let Some(followers) = channel.followers {
                parts.push(followers_label(followers));
            }
            if !channel.title.is_empty() {
                parts.push(channel.title.clone());
            }
            let subtitle = parts.join(" · ");
            blocks.push(FlyoutBlock::GlyphActionRow {
                id,
                glyph: 0xEA3A,
                glyph_color: live_color,
                title: channel.display_name.clone(),
                subtitle: (!subtitle.is_empty()).then_some(subtitle),
                badge: Some(format_count(channel.viewers)),
            });
        }
        if !offline.is_empty() {
            blocks.push(FlyoutBlock::Separator);
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t(offline_section_key),
                value: offline.len().to_string(),
            });
            for channel in &offline {
                let id = 100 + row_logins.len() as u32;
                row_logins.push(channel.login.clone());
                blocks.push(FlyoutBlock::GlyphActionRow {
                    id,
                    glyph: 0xE7C8,
                    glyph_color: offline_color,
                    title: channel.display_name.clone(),
                    subtitle: None,
                    badge: channel.followers.map(&format_count),
                });
            }
        }
    }
    blocks.push(FlyoutBlock::Separator);
    blocks.push(FlyoutBlock::ButtonBar(vec![
        refresh_button(),
        FlyoutButton::new(2, loc::t("Settings"), false).with_glyph(0xE713),
    ]));
    (
        FlyoutSpec {
            atmosphere: Some(atmosphere),
            title: loc::t(title_key),
            subtitle: None,
            width_dips: 320.0,
            blocks,
        },
        row_logins,
    )
}

impl WidgetRuntime {
    pub fn stock_market_spec(display: &StockMarketDisplay, is_dark: bool) -> FlyoutSpec {
        Self::stock_market_spec_with_mode(display, is_dark, false)
    }

    pub fn stock_market_spec_with_mode(
        display: &StockMarketDisplay,
        is_dark: bool,
        show_candles: bool,
    ) -> FlyoutSpec {
        let pal = opentaskbar_design::palette(is_dark);
        let trend_color = if display.change.is_some() {
            if display.change_positive {
                pal.success
            } else {
                pal.danger
            }
        } else {
            pal.widget_accent
        };
        let subtitle = match &display.freshness {
            Some(fresh) => format!("{} · {fresh}", display.exchange),
            None => display.exchange.clone(),
        };
        let hero = FlyoutBlock::GalleryHeader {
            glyph: 0xe9d2,
            glyph_color: trend_color,
            title: display.symbol.clone(),
            right_caption: Some(subtitle),
        };
        let periods = [
            ("1D", opentaskbar_core::settings::StockMarketPeriod::Day),
            ("7D", opentaskbar_core::settings::StockMarketPeriod::Week),
            ("1M", opentaskbar_core::settings::StockMarketPeriod::Month),
            ("1Y", opentaskbar_core::settings::StockMarketPeriod::Year),
        ];
        let period_heading = loc::t(match display.period {
            opentaskbar_core::settings::StockMarketPeriod::Day => "StockPeriodToday",
            opentaskbar_core::settings::StockMarketPeriod::Week => "StockPeriodPastWeek",
            opentaskbar_core::settings::StockMarketPeriod::Month => "StockPeriodPastMonth",
            opentaskbar_core::settings::StockMarketPeriod::Year => "StockPeriodPastYear",
        });
        let mut middle = vec![
            FlyoutBlock::Hero {
                value: display.price.clone().unwrap_or_else(|| "—".to_owned()),
                right_meta: display.change.clone(),
                caption: None,
                large: false,
                centered: false,
            },
            FlyoutBlock::ButtonBar(
                periods
                    .iter()
                    .enumerate()
                    .map(|(index, (label, period))| {
                        FlyoutButton::new(
                            10 + index as u32,
                            (*label).to_owned(),
                            display.period == *period,
                        )
                    })
                    .collect(),
            ),
        ];
        if let Some(change) = &display.change {
            middle.push(FlyoutBlock::StatRow {
                label: period_heading,
                value: change.clone(),
            });
        }
        let candles = display
            .candles
            .iter()
            .filter_map(|candle| {
                let values = (
                    candle.open as f32,
                    candle.high as f32,
                    candle.low as f32,
                    candle.close as f32,
                );
                [values.0, values.1, values.2, values.3]
                    .into_iter()
                    .all(f32::is_finite)
                    .then_some(values)
            })
            .collect::<Vec<_>>();
        if show_candles && !candles.is_empty() {
            middle.push(FlyoutBlock::CandlestickChart {
                label: display.symbol.clone(),
                candles: candles.clone(),
            });
        } else {
            let closes: Vec<Option<f32>> = candles.iter().map(|(_, _, _, c)| Some(*c)).collect();
            middle.push(FlyoutBlock::HistoryChart {
                label: display.symbol.clone(),
                points: closes,
                accent: trend_color,
            });
        }
        if display.price.is_none() {
            let kind = match display.status_key {
                "StockMarketNotConfigured" => flyout::FlyoutStateKind::Unconfigured,
                "CryptoLoading" => flyout::FlyoutStateKind::Loading,
                "StockMarketNoData" => flyout::FlyoutStateKind::Empty,
                _ => flyout::FlyoutStateKind::Error,
            };
            let (action_id, action_label) = match kind {
                flyout::FlyoutStateKind::Unconfigured => (Some(2), Some(loc::t("Settings"))),
                flyout::FlyoutStateKind::Error => (Some(1), Some(loc::t("FlyoutRetry"))),
                _ => (None, None),
            };
            middle.push(FlyoutBlock::StateBanner {
                kind,
                title: loc::t(display.status_key),
                detail: None,
                action_id,
                action_label,
            });
        } else if display.stale {
            middle.push(FlyoutBlock::StateBanner {
                kind: flyout::FlyoutStateKind::Stale,
                title: loc::t("FlyoutDelayedData"),
                detail: display
                    .freshness
                    .clone()
                    .or_else(|| Some(loc::t(display.status_key))),
                action_id: Some(1),
                action_label: Some(loc::t("FlyoutRetry")),
            });
        }
        if !candles.is_empty() {
            let min_low = candles
                .iter()
                .map(|(_, _, low, _)| f64::from(*low))
                .fold(f64::INFINITY, f64::min);
            let max_high = candles
                .iter()
                .map(|(_, high, _, _)| f64::from(*high))
                .fold(f64::NEG_INFINITY, f64::max);
            if min_low.is_finite() && max_high.is_finite() {
                let currency = display.currency.as_deref();
                middle.push(FlyoutBlock::StatRow {
                    label: loc::t("StockDayRange"),
                    value: format!(
                        "{} – {}",
                        format_price_with_currency(min_low, currency),
                        format_price_with_currency(max_high, currency)
                    ),
                });
            }
        }
        finance_flyout_with_footer(None, hero, middle, Vec::new(), Vec::new(), 380.0)
    }

    pub fn crypto_spec(display: &CryptoDisplay, is_dark: bool) -> FlyoutSpec {
        Self::crypto_spec_with_period(display, is_dark, 24)
    }

    pub fn crypto_spec_with_period(
        display: &CryptoDisplay,
        is_dark: bool,
        _period_hours: u32,
    ) -> FlyoutSpec {
        let pal = opentaskbar_design::palette(is_dark);
        let trend_color = if display.change.is_some() {
            if display.change_positive {
                pal.success
            } else {
                pal.danger
            }
        } else {
            pal.widget_accent
        };
        let hero_rgb = crypto_monogram_color_rgb(&display.symbol);
        let hero_color = (
            ((hero_rgb >> 16) & 0xFF) as u8,
            ((hero_rgb >> 8) & 0xFF) as u8,
            (hero_rgb & 0xFF) as u8,
        );
        let asset_name = crypto_asset_name(&display.symbol);
        let hero_title = if asset_name == display.symbol {
            display.pair.clone()
        } else {
            format!("{asset_name} · {}", display.pair)
        };
        let hero = FlyoutBlock::GalleryHeader {
            glyph: 0xe945,
            glyph_color: hero_color,
            title: hero_title,
            right_caption: Some(display.period_label.clone()),
        };
        let mut middle = vec![
            FlyoutBlock::Hero {
                value: display.price.clone().unwrap_or_else(|| "—".to_owned()),
                right_meta: display.change.clone(),
                caption: None,
                large: false,
                centered: false,
            },
            FlyoutBlock::HistoryChart {
                label: display.period_label.clone(),
                points: display.history.clone(),
                accent: trend_color,
            },
        ];
        if display.price.is_none() {
            let kind = if display.status_key == "CryptoLoading" {
                flyout::FlyoutStateKind::Loading
            } else {
                flyout::FlyoutStateKind::Error
            };
            middle.push(FlyoutBlock::StateBanner {
                kind,
                title: loc::t(display.status_key),
                detail: None,
                action_id: (kind == flyout::FlyoutStateKind::Error)
                    .then_some(CRYPTO_ACTION_REFRESH),
                action_label: (kind == flyout::FlyoutStateKind::Error)
                    .then(|| loc::t("FlyoutRetry")),
            });
        } else if display.stale {
            middle.push(FlyoutBlock::StateBanner {
                kind: flyout::FlyoutStateKind::Stale,
                title: loc::t("FlyoutDelayedData"),
                detail: display
                    .as_of
                    .clone()
                    .or_else(|| Some(loc::t(display.status_key))),
                action_id: Some(CRYPTO_ACTION_REFRESH),
                action_label: Some(loc::t("FlyoutRetry")),
            });
        }
        if !display.watchlist.is_empty() {
            middle.push(FlyoutBlock::Separator);
            for asset in &display.watchlist {
                let right = match (&asset.price, &asset.change) {
                    (Some(p), Some(c)) => format!("{p}  {c}"),
                    (Some(p), None) => p.clone(),
                    (None, Some(c)) => c.clone(),
                    (None, None) => "—".to_owned(),
                };
                middle.push(FlyoutBlock::StatRow {
                    label: format!("{} {}", crypto_asset_name(&asset.symbol), asset.symbol),
                    value: right,
                });
            }
        }
        let atmosphere = display
            .price
            .is_some()
            .then(|| finance_market_atmosphere(display.change.is_some(), display.change_positive));
        finance_flyout_with_footer(atmosphere, hero, middle, Vec::new(), Vec::new(), 344.0)
    }

    pub fn currency_spec(display: &CurrencyDisplay, is_dark: bool) -> FlyoutSpec {
        Self::currency_spec_with_converter(display, is_dark, "1", false)
    }

    pub fn currency_spec_with_converter(
        display: &CurrencyDisplay,
        is_dark: bool,
        amount_text: &str,
        swapped: bool,
    ) -> FlyoutSpec {
        let pal = opentaskbar_design::palette(is_dark);
        let trend_color = if display.change.is_some() {
            if display.change_positive {
                pal.success
            } else {
                pal.danger
            }
        } else {
            pal.success
        };
        let hero = FlyoutBlock::GalleryHeader {
            glyph: 0xe8ab,
            glyph_color: trend_color,
            title: display.pair.clone(),
            right_caption: display.published_on.clone(),
        };
        let mut middle = vec![
            FlyoutBlock::Hero {
                value: display.rate.clone().unwrap_or_else(|| "—".to_owned()),
                right_meta: display.change.clone(),
                caption: None,
                large: false,
                centered: false,
            },
            FlyoutBlock::HistoryChart {
                label: display.pair.clone(),
                points: display.history.clone(),
                accent: trend_color,
            },
        ];
        let mut tiles = Vec::new();
        if let Some(low) = &display.low_30d {
            tiles.push((loc::t("FinanceLow"), low.clone()));
        }
        if let Some(high) = &display.high_30d {
            tiles.push((loc::t("FinanceHigh"), high.clone()));
        }
        if !tiles.is_empty() {
            middle.push(FlyoutBlock::MetricColumns(tiles));
        }
        // Interactive bidirectional currency converter matching the gallery card.
        let (from_code, to_code) = if swapped {
            (display.quote.as_str(), display.base.as_str())
        } else {
            (display.base.as_str(), display.quote.as_str())
        };
        let input_label = if from_code.is_empty() {
            loc::t("CurrencyConvertAmount")
        } else {
            format!("{} ({from_code})", loc::t("CurrencyConvertAmount"))
        };
        let result_label = if to_code.is_empty() {
            loc::t("CurrencyConvertedResult")
        } else {
            format!("{} ({to_code})", loc::t("CurrencyConvertedResult"))
        };
        let converted = format_converted_currency(
            amount_text,
            display.rate_value,
            swapped,
            &display.base,
            &display.quote,
        );
        middle.push(FlyoutBlock::Separator);
        middle.push(FlyoutBlock::TextInput {
            id: CURRENCY_INPUT_AMOUNT,
            label: input_label,
            value: amount_text.to_owned(),
            numeric: true,
            password: false,
            min: 0.0,
            max: 100_000_000.0,
        });
        middle.push(FlyoutBlock::StatRow {
            label: result_label,
            value: converted,
        });
        if display.rate.is_none() {
            let kind = if display.status_key == "CurrencyLoading" {
                flyout::FlyoutStateKind::Loading
            } else {
                flyout::FlyoutStateKind::Error
            };
            middle.push(FlyoutBlock::StateBanner {
                kind,
                title: loc::t(display.status_key),
                detail: None,
                action_id: (kind == flyout::FlyoutStateKind::Error)
                    .then_some(CURRENCY_ACTION_REFRESH),
                action_label: (kind == flyout::FlyoutStateKind::Error)
                    .then(|| loc::t("FlyoutRetry")),
            });
        } else if display.stale {
            middle.push(FlyoutBlock::StateBanner {
                kind: flyout::FlyoutStateKind::Stale,
                title: loc::t("FlyoutDelayedData"),
                detail: display
                    .published_on
                    .clone()
                    .or_else(|| Some(loc::t(display.status_key))),
                action_id: Some(CURRENCY_ACTION_REFRESH),
                action_label: Some(loc::t("FlyoutRetry")),
            });
        }
        let footer = vec![
            FlyoutButton::new(CURRENCY_ACTION_SWAP, loc::t("CurrencySwapDirection"), false)
                .with_glyph(0xE8AB),
        ];
        let atmosphere = display
            .rate
            .is_some()
            .then(|| finance_market_atmosphere(display.change.is_some(), display.change_positive));
        finance_flyout_with_footer(atmosphere, hero, middle, Vec::new(), footer, 356.0)
    }

    pub fn weather_spec(
        snap: &telemetry::WeatherCache,
        settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        let dash_or = |s: &str| {
            if s.is_empty() {
                "—".to_owned()
            } else {
                s.to_owned()
            }
        };
        let city = if snap.city.is_empty() {
            settings.weather_city.clone()
        } else {
            snap.city.clone()
        };
        let unit = weather_unit(settings);
        let temp = snap.temp_c_val.map_or_else(
            || snap.temp_c.clone(),
            |c| telemetry::format_temperature_compact(c, unit),
        );
        let feels = snap.feels_like_c_val.map_or_else(
            || snap.feels_like.clone(),
            |c| telemetry::format_temperature_compact(c, unit),
        );
        let today_range = match (snap.today_hi_c, snap.today_lo_c) {
            (Some(hi), Some(lo)) => format!(
                "{} / {}",
                telemetry::format_temperature_compact(hi, unit),
                telemetry::format_temperature_compact(lo, unit)
            ),
            _ => snap.today_range.clone(),
        };
        let wind = snap.formatted_wind(unit);
        let atmosphere = (!snap.temp_c.is_empty()).then(|| {
            SurfaceAtmosphere::Weather(
                snap.kind,
                SkyTime::from_minutes(telemetry::local_minutes_of_day()),
            )
        });
        let dark_icon = is_dark
            || (atmosphere.is_some()
                && settings.widget_background
                    == opentaskbar_core::settings::SurfaceBackground::TrueBlack);
        let condition_line = if snap.condition.is_empty() {
            loc::t("WidgetWeather")
        } else {
            snap.condition.clone()
        };
        let feels_line = if snap.feels_like.is_empty() {
            None
        } else {
            Some(format!("{} {feels}", loc::t("FeelsLikeLabel")))
        };
        let (location, caption) = if city.is_empty() {
            (loc::t("WidgetWeather"), String::new())
        } else {
            (city, loc::t("WidgetWeather"))
        };
        let mut blocks = vec![FlyoutBlock::WeatherSummary {
            location,
            caption,
            glyph: if atmosphere.is_some_and(SurfaceAtmosphere::is_clear_night) {
                0xe708
            } else {
                weather_icon_glyph(snap.kind)
            },
            glyph_color: weather_icon_color(snap.kind, dark_icon),
            temp: if snap.temp_c.is_empty() {
                "—".to_owned()
            } else {
                temp
            },
            condition: condition_line,
            feels_like: feels_line,
            columns: vec![
                (loc::t("WeatherToday"), dash_or(&today_range)),
                (loc::t("WeatherHumidity"), dash_or(&snap.humidity)),
                (loc::t("WeatherWind"), dash_or(&wind)),
            ],
        }];
        for (i, (day, _condition, high_low)) in snap.forecast_days.iter().take(5).enumerate() {
            let kind = snap
                .forecast_kinds
                .get(i)
                .copied()
                .unwrap_or(WeatherKind::Cloudy);
            let temp_range = if let Some((Some(hi), Some(lo))) =
                snap.forecast_hi_lo_c.get(i).copied()
                && hi.is_finite()
                && lo.is_finite()
            {
                format!(
                    "{} / {}",
                    telemetry::format_temperature_compact(hi, unit),
                    telemetry::format_temperature_compact(lo, unit)
                )
            } else {
                high_low.clone()
            };
            blocks.push(FlyoutBlock::WeatherForecastRow {
                glyph: weather_icon_glyph(kind),
                glyph_color: weather_icon_color(kind, dark_icon),
                day: day.clone(),
                temp_range,
            });
        }
        if snap.temp_c.is_empty() {
            if snap.loading {
                blocks.push(FlyoutBlock::StateBanner {
                    kind: flyout::FlyoutStateKind::Loading,
                    title: loc::t("AiUsageStatusLoading"),
                    detail: None,
                    action_id: None,
                    action_label: None,
                });
            } else if snap.fetch_failed {
                blocks.push(FlyoutBlock::StateBanner {
                    kind: flyout::FlyoutStateKind::Error,
                    title: loc::t("WeatherUnavailable"),
                    detail: None,
                    action_id: Some(1),
                    action_label: Some(loc::t("FlyoutRetry")),
                });
            }
        } else if snap.fetch_failed {
            blocks.push(FlyoutBlock::StateBanner {
                kind: flyout::FlyoutStateKind::Stale,
                title: loc::t("FlyoutDelayedData"),
                detail: None,
                action_id: Some(1),
                action_label: Some(loc::t("FlyoutRetry")),
            });
        }
        FlyoutSpec {
            atmosphere,
            title: String::new(),
            subtitle: None,
            width_dips: 328.0,
            blocks,
        }
    }

    pub(crate) fn prayer_flyout_for(&self, id: &str, settings: &DockSettings) -> FlyoutSpec {
        let mut blocks = Vec::new();
        let mut buttons = Vec::new();
        if let Some(cache) = self.prayer_cache_for(id, settings)
            && let Some(moment) = self.prayer_moment_for(id, settings)
        {
            let day = &cache.days[moment.next_day_index];
            let format = |period| {
                let (utc, offset) = day.event(period);
                telemetry::format_prayer_time(utc, offset, settings.clock_24_hour)
            };
            blocks.push(FlyoutBlock::Hero {
                value: format(moment.next),
                caption: Some(format!(
                    "{} · {}",
                    loc::t("PrayerNext"),
                    moment.next.localized()
                )),
                right_meta: Some(telemetry::prayer_remaining_text(
                    settings,
                    moment.remaining_min,
                )),
                centered: false,
                large: true,
            });
            let day_label = loc::t(if moment.next_day_index == 0 {
                "Today"
            } else {
                "WeatherTomorrow"
            });
            blocks.push(FlyoutBlock::Note(format!("{day_label} · {}", day.d)));
            for period in telemetry::PrayerPeriod::ALL {
                blocks.push(FlyoutBlock::StatRow {
                    label: period.localized(),
                    value: format(period),
                });
            }
            if let Some(key) = telemetry::prayer_method_key(cache.m) {
                blocks.push(FlyoutBlock::StatRow {
                    label: loc::t("PrayerMethodLabel"),
                    value: loc::t(key),
                });
            }
        }
        if self.prayer_chip_location(id, settings).is_some() {
            let status = if self.prayer_fetching_for(id, settings) {
                Some("PrayerStatusFetching")
            } else if self.prayer_error_status_key_for(id, settings).is_some() && !blocks.is_empty()
            {
                Some("PrayerStatusCached")
            } else if blocks.is_empty() {
                Some("PrayerUnavailable")
            } else if self.prayer_in_cooldown_for(id, settings) {
                Some("PrayerStatusCooldown")
            } else {
                None
            };
            if let Some(key) = status {
                blocks.push(FlyoutBlock::Note(loc::t(key)));
            }
            buttons.push(FlyoutButton::new(1, loc::t("AiUsageRefresh"), true).with_glyph(0xE72C));
            buttons.push(FlyoutButton::new(2, loc::t("Settings"), false).with_glyph(0xE713));
        } else {
            buttons.push(FlyoutButton::new(2, loc::t("PrayerChooseCity"), true).with_glyph(0xE707));
        }
        blocks.push(FlyoutBlock::ButtonBar(buttons));
        FlyoutSpec {
            atmosphere: self
                .prayer_period_for_widget(id, settings)
                .map(SurfaceAtmosphere::Prayer),
            title: widget_name("prayer"),
            subtitle: Some(
                self.prayer_chip_location(id, settings)
                    .map(|(_, city)| city)
                    .unwrap_or_default(),
            ),
            width_dips: 320.0,
            blocks,
        }
    }

    pub fn social_youtube_flyout(&self, settings: &DockSettings) -> FlyoutSpec {
        let configured = telemetry::social_is_configured(
            telemetry::SOCIAL_YOUTUBE_ID,
            &settings.youtube_channel_id,
        );
        let snap = self
            .social
            .lock()
            .ok()
            .map(|g| g.youtube.clone())
            .unwrap_or_default();
        let mut blocks = Vec::new();
        let (title, subtitle) = if let Some(stats) = snap.data {
            let subs_compact = if stats.hidden_subscriber_count {
                "—".to_owned()
            } else {
                telemetry::format_social_compact_count(stats.subscriber_count)
            };
            let subs_full = if stats.hidden_subscriber_count {
                "—".to_owned()
            } else {
                telemetry::format_grouped_count(stats.subscriber_count)
            };
            blocks.push(FlyoutBlock::Hero {
                value: subs_compact,
                caption: Some(loc::t("SocialSubscribers")),
                right_meta: Some(loc::t("WidgetSocialYouTube")),
                centered: false,
                large: true,
            });
            blocks.push(FlyoutBlock::MetricTiles(vec![
                (loc::t("SocialSubscribers"), subs_full),
                (
                    loc::t("SocialTotalViews"),
                    telemetry::format_social_compact_count(stats.view_count),
                ),
                (
                    loc::t("SocialVideos"),
                    telemetry::format_grouped_count(stats.video_count),
                ),
            ]));
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t("SocialTotalViews"),
                value: telemetry::format_grouped_count(stats.view_count),
            });
            if let Some(err) = snap.error {
                blocks.push(FlyoutBlock::Note(loc::t(err.status_key())));
            }
            (
                stats.title,
                (!settings.youtube_channel_id.trim().is_empty())
                    .then(|| settings.youtube_channel_id.trim().to_owned()),
            )
        } else {
            let status_key = if !configured {
                if telemetry::normalize_social_handle(&settings.youtube_channel_id).is_some() {
                    "SocialStatusApiKeyRequired"
                } else {
                    "SocialStatusConfigure"
                }
            } else if snap.loading {
                "AiUsageStatusLoading"
            } else {
                snap.error.map_or(
                    "SocialStatusUnavailable",
                    telemetry::SocialError::status_key,
                )
            };
            blocks.push(FlyoutBlock::Note(loc::t(status_key)));
            (
                loc::t("WidgetSocialYouTube"),
                (!settings.youtube_channel_id.trim().is_empty())
                    .then(|| settings.youtube_channel_id.trim().to_owned()),
            )
        };
        let buttons = if configured {
            vec![
                FlyoutButton::new(1, loc::t("AiUsageRefresh"), true).with_glyph(0xE72C),
                FlyoutButton::new(2, loc::t("Settings"), false).with_glyph(0xE713),
            ]
        } else {
            vec![FlyoutButton::new(2, loc::t("Settings"), true).with_glyph(0xE713)]
        };
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(buttons));
        FlyoutSpec {
            atmosphere: None,
            title,
            subtitle,
            width_dips: 312.0,
            blocks,
        }
    }

    pub fn social_follower_flyout(
        &self,
        platform: telemetry::SocialFollowerPlatform,
        settings: &DockSettings,
    ) -> FlyoutSpec {
        let raw_handle = match platform {
            telemetry::SocialFollowerPlatform::Twitch => settings.social_twitch_handle.as_str(),
            telemetry::SocialFollowerPlatform::Kick => settings.social_kick_handle.as_str(),
            telemetry::SocialFollowerPlatform::Instagram => {
                settings.social_instagram_handle.as_str()
            }
            telemetry::SocialFollowerPlatform::X => settings.social_x_handle.as_str(),
            telemetry::SocialFollowerPlatform::YouTube => settings.youtube_channel_id.as_str(),
        };
        let handle = telemetry::format_social_handle(raw_handle);
        let configured = telemetry::social_is_configured(platform.widget_id(), raw_handle);
        let snap = self
            .social
            .lock()
            .ok()
            .map(|g| match platform {
                telemetry::SocialFollowerPlatform::Twitch => g.twitch.clone(),
                telemetry::SocialFollowerPlatform::Kick => g.kick.clone(),
                telemetry::SocialFollowerPlatform::Instagram => g.instagram.clone(),
                telemetry::SocialFollowerPlatform::X => g.x.clone(),
                telemetry::SocialFollowerPlatform::YouTube => {
                    telemetry::SocialWidgetSnapshot::default()
                }
            })
            .unwrap_or_default();
        let lang = loc::language();
        let mut blocks = Vec::new();
        if let Some(stats) = snap.data {
            let primary_compact =
                telemetry::format_social_compact_count_for_locale(stats.followers, lang);
            let primary_full = telemetry::format_grouped_count_for_locale(stats.followers, lang);
            blocks.push(FlyoutBlock::Hero {
                value: primary_compact,
                caption: Some(loc::t(platform.primary_label_key())),
                right_meta: Some(loc::t(platform.title_key())),
                centered: false,
                large: true,
            });
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t(platform.primary_label_key()),
                value: primary_full,
            });
            if platform.has_following() {
                let following_text = stats.following.map_or_else(
                    || "—".to_owned(),
                    |c| telemetry::format_grouped_count_for_locale(c, lang),
                );
                blocks.push(FlyoutBlock::StatRow {
                    label: loc::t("SocialFollowingShort"),
                    value: following_text,
                });
            }
        } else {
            let status_key = if !configured {
                if handle.is_empty() {
                    "SocialSetupHint"
                } else {
                    "SocialStatusApiKeyRequired"
                }
            } else if snap.loading {
                "AiUsageStatusLoading"
            } else {
                snap.error.map_or(
                    "SocialStatusUnavailable",
                    telemetry::SocialError::status_key,
                )
            };
            blocks.push(FlyoutBlock::Note(loc::t(status_key)));
        }
        let buttons = if configured {
            vec![
                opentaskbar_ui::flyout::FlyoutButton::new(1, loc::t("AiUsageRefresh"), true),
                opentaskbar_ui::flyout::FlyoutButton::new(2, loc::t("Settings"), false),
            ]
        } else {
            vec![opentaskbar_ui::flyout::FlyoutButton::new(
                2,
                loc::t("Settings"),
                true,
            )]
        };
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(buttons));
        FlyoutSpec {
            atmosphere: None,
            title: platform.platform_name().to_owned(),
            subtitle: configured.then_some(handle),
            width_dips: 312.0,
            blocks,
        }
    }

    /// Builds the Twitch flyout alongside the exact snapshot of clickable channel logins
    /// (live rows followed by offline rows) mapped to unified action row IDs `100..`,
    /// avoiding TOCTOU mismatches if a poll completes while the flyout is open.
    pub fn twitch_flyout_with_logins(&self, settings: &DockSettings) -> (FlyoutSpec, Vec<String>) {
        let channels = twitch_channels(settings);
        let cache = self
            .twitch
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        let live_count = cache.live_count();
        let live_color = (0xf4u8, 0x3f, 0x5e);
        let to_row = |channel: &telemetry::TwitchChannelStatus| StreamFlyoutChannel {
            login: channel.login.clone(),
            display_name: channel.display_name.clone(),
            category: channel.game_name.clone(),
            followers: channel.followers,
            title: channel.title.clone(),
            viewers: channel.viewers,
            is_live: channel.is_live,
        };
        let primary = twitch_single_channel(&channels, &cache).map(&to_row);
        stream_flyout_with_logins(
            cache.channels.is_empty(),
            cache.error,
            cache.live_channels().map(&to_row).collect(),
            cache.offline_channels().map(to_row).collect(),
            primary,
            live_count,
            "WidgetTwitch",
            "TwitchLiveNow",
            "TwitchAllOffline",
            "TwitchOfflineSection",
            live_color,
            live_color,
            (0x8b, 0x8b, 0x93),
            telemetry::format_twitch_count,
            format_twitch_followers,
            SurfaceAtmosphere::LiveStream { live_count },
        )
    }

    /// Builds the Kick flyout alongside the exact snapshot of channel slugs mapped to
    /// action row IDs `100..` (both live and offline rows), avoiding TOCTOU mismatches if
    /// a background refresh completes while the flyout is open.
    pub fn kick_flyout_with_logins(
        &self,
        settings: &DockSettings,
        is_dark: bool,
    ) -> (FlyoutSpec, Vec<String>) {
        let channels = kick_channels(settings);
        let cache = self
            .kick
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        let live_count = cache.live_count();
        let live_color = if is_dark {
            (0x53u8, 0xfc, 0x18)
        } else {
            (0x15u8, 0x80, 0x3d)
        };
        let offline_color = (0x8bu8, 0x8b, 0x93);
        let to_row = |channel: &telemetry::KickChannelStatus| StreamFlyoutChannel {
            login: channel.slug.clone(),
            display_name: channel.display_name.clone(),
            category: channel.category_name.clone(),
            followers: channel.followers,
            title: channel.title.clone(),
            viewers: channel.viewers,
            is_live: channel.is_live,
        };
        let primary = if channels.len() == 1 {
            cache.primary_channel().map(&to_row)
        } else {
            None
        };
        stream_flyout_with_logins(
            cache.channels.is_empty(),
            cache.error,
            cache.live_channels().map(&to_row).collect(),
            cache.offline_channels().map(to_row).collect(),
            primary,
            live_count,
            "WidgetKick",
            "KickLiveNow",
            "KickAllOffline",
            "KickOfflineSection",
            if live_count > 0 {
                live_color
            } else {
                offline_color
            },
            live_color,
            offline_color,
            telemetry::format_kick_count,
            |followers| loc::t_fmt("KickFollowers", &[&telemetry::format_kick_count(followers)]),
            SurfaceAtmosphere::KickLive { live_count },
        )
    }

    /// Maps a clicked calendar grid cell (`day_id_base + cell`, `0..42`) to a date.
    /// The leading blanks come from the culture's first day of week, matching the
    /// flyout grid; a hard-coded Monday offset silently shifted every click in
    /// Sunday-first (en-US) and Saturday-first (Arabic) cultures.
    pub fn calendar_cell_date(
        year: i32,
        month: u32,
        cell: i32,
        first_day_of_week: u32,
    ) -> (i32, u32, u32) {
        telemetry::CalendarGridInfo::new(year, month, first_day_of_week)
            .cell_date(year, month, cell)
            .0
    }

    pub fn compact_tz_badge(tz_name: &str, tz_label: &str) -> String {
        let offset = tz_label.trim();
        if !offset.is_empty() {
            return offset.to_owned();
        }
        let name = tz_name.trim();
        if !name.is_empty() && name.chars().count() <= 10 {
            name.to_owned()
        } else {
            "UTC".to_owned()
        }
    }

    pub fn friendly_app_session_name(app_name: &str) -> String {
        let trimmed = app_name.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("SystemSounds")
            || trimmed.eq_ignore_ascii_case("System Sounds")
        {
            loc::t("SystemSounds")
        } else {
            trimmed.to_owned()
        }
    }

    /// The clock flyout with the reminder panel of the selected day.
    pub fn calendar_spec(
        &mut self,
        shown: (i32, u32),
        selected: Option<(i32, u32, u32)>,
        view: flyout::CalendarView,
        panel: &mut reminders::ReminderPanel,
        settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        let book = self.reminders.book();
        let panel_blocks = (view == flyout::CalendarView::Days)
            .then(|| selected.map(|day| panel.blocks(day, book, settings, is_dark)))
            .flatten();
        Self::build_calendar_spec(
            shown.0,
            shown.1,
            selected,
            view,
            book,
            panel_blocks,
            settings,
        )
    }

    pub fn build_calendar_spec(
        shown_y: i32,
        shown_m: u32,
        selected: Option<(i32, u32, u32)>,
        view: flyout::CalendarView,
        book: &reminders::ReminderBook,
        panel: Option<Vec<FlyoutBlock>>,
        _settings: &DockSettings,
    ) -> FlyoutSpec {
        let info = telemetry::local_clock_info();
        let today = (info.year, info.month, info.day);
        let first_day = telemetry::first_day_of_week();
        let ics_cells = 0;
        let (marked_cells, note_cells) = (0..42).fold((0u64, 0u64), |(rem, note), cell| {
            let date = Self::calendar_cell_date(shown_y, shown_m, cell, first_day);
            let next_rem = if book.has_reminder_on(date) {
                rem | (1 << cell)
            } else {
                rem
            };
            let next_note = if book.has_note_on(date) {
                note | (1 << cell)
            } else {
                note
            };
            (next_rem, next_note)
        });
        let mut blocks = vec![
            FlyoutBlock::Hero {
                value: info.time_hm,
                caption: Some(info.full_date.clone()),
                centered: false,
                large: false,
                right_meta: Some(Self::compact_tz_badge(&info.tz_name, &info.tz_label)),
            },
            FlyoutBlock::Separator,
            FlyoutBlock::CalendarGrid {
                year: shown_y,
                month: shown_m,
                today,
                selected,
                view,
                prev_year_id: 1,
                prev_month_id: 2,
                title_id: 3,
                next_month_id: 4,
                next_year_id: 5,
                day_id_base: 100,
                marked_cells,
                note_cells,
                ics_cells,
            },
        ];
        if let Some(panel) = panel {
            blocks.push(FlyoutBlock::Separator);
            blocks.extend(panel);
        }
        FlyoutSpec {
            atmosphere: Some(SurfaceAtmosphere::Clock(SkyTime::from_minutes(
                info.hour * 60 + info.minute,
            ))),
            title: String::new(),
            subtitle: None,
            width_dips: 316.0,
            blocks,
        }
    }

    pub fn build_audio_mixer_spec(&self) -> FlyoutSpec {
        self.build_audio_mixer_spec_with_picker(None)
    }

    pub fn build_audio_mixer_spec_with_picker(&self, picker: Option<bool>) -> FlyoutSpec {
        let (out_vol, out_muted) = get_audio_state();
        let out_name =
            telemetry::default_audio_device_name(false).unwrap_or_else(|| loc::t("Speakers"));
        let mic = telemetry::get_mic_state();
        let (in_vol, in_muted) = mic.unwrap_or((0, true));
        let in_name =
            telemetry::default_audio_device_name(true).unwrap_or_else(|| loc::t("NoMicDevice"));

        let mut blocks = vec![
            FlyoutBlock::AudioSliderSection {
                label: loc::t("AudioOutput"),
                device_name: out_name.clone(),
                value_text: if out_muted {
                    format_percent(0)
                } else {
                    format_percent(out_vol)
                },
                ratio: out_vol as f32 / 100.0,
                muted: out_muted,
                mute_id: 1,
                slider_id: 2,
                icon: None,
                compact: false,
            },
            FlyoutBlock::AudioSliderSection {
                label: loc::t("AudioInput"),
                device_name: in_name.clone(),
                value_text: if mic.is_none() {
                    "-".to_owned()
                } else if in_muted {
                    format_percent(0)
                } else {
                    format_percent(in_vol)
                },
                ratio: if mic.is_some() {
                    in_vol as f32 / 100.0
                } else {
                    0.0
                },
                muted: in_muted || mic.is_none(),
                mute_id: 3,
                slider_id: 4,
                icon: None,
                compact: false,
            },
        ];
        if let Some(input) = picker {
            let (devices, base, glyph, active, heading_key) = if input {
                (
                    audio_input_devices(),
                    300,
                    "\u{E720}",
                    &in_name,
                    "AudioInputDevices",
                )
            } else {
                (
                    audio_output_devices(),
                    200,
                    "\u{E7F5}",
                    &out_name,
                    "AudioOutputDevices",
                )
            };
            // Place the picker below both main Output/Input sliders so opening it
            // never shifts the primary volume controls out from under the cursor.
            blocks.push(FlyoutBlock::Separator);
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t(heading_key),
                value: String::new(),
            });
            blocks.extend(devices.iter().take(100).enumerate().map(|(i, (_, name))| {
                FlyoutBlock::BadgeRow {
                    id: base + i as u32,
                    code: glyph.to_owned(),
                    title: name.clone(),
                    active: name.eq_ignore_ascii_case(active),
                }
            }));
        }
        // Per-app rows are deduplicated in `diagnostics` and rendered as compact cards with real
        // process icons under a single section header.
        let sessions = media_ext::list_app_sessions();
        if !sessions.is_empty() {
            blocks.push(FlyoutBlock::Separator);
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t("AudioApps"),
                value: String::new(),
            });
            for (index, session) in sessions.iter().take(6).enumerate() {
                let icon = session.exe_path.as_deref().and_then(|exe| {
                    opentaskbar_platform::icon_cache::extract_process_icon_cached(exe).map(|raw| {
                        opentaskbar_ui::flyout::FlyoutIcon {
                            width: raw.width,
                            height: raw.height,
                            bgra: raw.pixels.to_vec(),
                        }
                    })
                });
                blocks.push(FlyoutBlock::AudioSliderSection {
                    label: String::new(),
                    device_name: Self::friendly_app_session_name(&session.app_name),
                    value_text: if session.muted {
                        loc::t("AudioMuted")
                    } else {
                        format_percent(session.volume)
                    },
                    ratio: session.volume as f32 / 100.0,
                    muted: session.muted,
                    mute_id: 100 + index as u32 * 2,
                    slider_id: 101 + index as u32 * 2,
                    icon,
                    compact: true,
                });
            }
            if sessions.len() > 6 {
                blocks.push(FlyoutBlock::Note(format!("+{}", sessions.len() - 6)));
            }
        }
        FlyoutSpec {
            atmosphere: Some(SurfaceAtmosphere::Audio(AudioMood::from_output(
                out_vol, out_muted,
            ))),
            title: loc::t("WidgetAudio"),
            subtitle: None,
            width_dips: 314.0,
            blocks,
        }
    }

    pub(crate) fn build_battery_spec(
        battery: &telemetry::BatteryInfo,
        motion: bool,
        is_dark: bool,
    ) -> Option<FlyoutSpec> {
        if !battery.has_battery {
            return None;
        }
        let mut spec = FlyoutSpec {
            title: loc::t("WidgetBattery"),
            subtitle: None,
            atmosphere: None,
            width_dips: 352.0,
            blocks: Vec::with_capacity(3),
        };

        let percent = battery.percent.min(100);
        let charging = battery.charging && percent < 100;
        let scene = SurfaceAtmosphere::Battery {
            percent: percent as u8,
            charging,
            flowing: charging && motion && battery.saver_enabled == Some(false),
        };
        let status = if charging {
            loc::t("Charging")
        } else if battery.on_ac || battery.charging {
            loc::t(if percent == 100 {
                "BatteryFull"
            } else {
                "BatteryOnAcPower"
            })
        } else if let Some(secs) = battery.life_secs.filter(|&s| s > 0) {
            let time = awake::duration_label(u64::from(secs.div_ceil(60)));
            loc::t_fmt("BatteryDischargingTime", &[&time])
        } else {
            loc::t("WidgetDetailOnBattery")
        };
        spec.atmosphere = Some(scene);
        spec.blocks.push(FlyoutBlock::Hero {
            value: format_percent(percent),
            caption: Some(status),
            centered: false,
            large: true,
            right_meta: None,
        });
        spec.blocks.push(FlyoutBlock::Spacer(14.0));
        // The platform reports saver state. Its settings page owns the switch.
        spec.blocks.push(FlyoutBlock::GlyphActionRow {
            id: 1,
            glyph: 0xE8BE,
            glyph_color: scene.palette(is_dark).accent,
            title: loc::t("BatterySaver"),
            subtitle: None,
            badge: battery
                .saver_enabled
                .map(|enabled| loc::t(if enabled { "QuickOn" } else { "QuickOff" })),
        });
        Some(spec)
    }

    pub fn build_stopwatch_spec(&self) -> FlyoutSpec {
        let mood = TimerMood::from_stopwatch(
            self.stopwatch_running,
            self.stopwatch_secs > 0 || self.stopwatch_cs > 0,
        );
        // The header dial carries the atmosphere; the hero is a left-aligned
        // `mm:ss.cc` readout whose caption names the stopwatch state.
        let state_caption = loc::t(match mood {
            TimerMood::Idle => "StopwatchStateReady",
            TimerMood::Running => "StopwatchStateRunning",
            TimerMood::Paused => "StopwatchStatePaused",
        });
        let (toggle_label, toggle_glyph) = if self.stopwatch_running {
            (loc::t("TimedWidgetPause"), 0xE769)
        } else {
            (loc::t("TimedWidgetStart"), 0xE768)
        };
        let mut blocks = vec![
            FlyoutBlock::Hero {
                value: format_mm_ss_cs(self.stopwatch_secs, self.stopwatch_cs),
                caption: Some(state_caption),
                centered: false,
                large: true,
                right_meta: None,
            },
            FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(1, toggle_label, true).with_glyph(toggle_glyph),
                FlyoutButton::new(3, loc::t("StopwatchLap"), false).with_glyph(0xE916),
                FlyoutButton::new(2, loc::t("Reset"), false).with_glyph(0xE777),
            ]),
            FlyoutBlock::Separator,
        ];
        if self.stopwatch_laps.is_empty() {
            blocks.push(FlyoutBlock::Note(loc::t("StopwatchNoLaps")));
        } else {
            blocks.push(FlyoutBlock::Note(loc::t_fmt(
                "StopwatchLapCount",
                &[&self.stopwatch_laps.len().to_string()],
            )));
            for (i, &(lap_secs, lap_cs)) in self.stopwatch_laps.iter().rev().take(6).enumerate() {
                let num = self.stopwatch_laps.len() - i;
                blocks.push(FlyoutBlock::StatRow {
                    label: format!("{num:02}"),
                    value: format_mm_ss_cs(lap_secs, lap_cs),
                });
            }
        }
        FlyoutSpec {
            atmosphere: Some(SurfaceAtmosphere::Stopwatch(mood)),
            title: loc::t("WidgetStopwatch"),
            subtitle: None,
            width_dips: 336.0,
            blocks,
        }
    }

    pub fn build_countdown_spec(&self) -> FlyoutSpec {
        let ratio = if self.countdown_total_secs > 0 {
            (self.countdown_remaining_secs as f32 / self.countdown_total_secs as f32)
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mins = self.countdown_total_secs / 60;
        FlyoutSpec {
            atmosphere: Some(SurfaceAtmosphere::Countdown(CountdownMood::from_remaining(
                self.countdown_running,
                self.countdown_remaining_secs,
                self.countdown_total_secs,
            ))),
            title: loc::t("WidgetCountdown"),
            subtitle: None,
            width_dips: 300.0,
            blocks: vec![
                FlyoutBlock::Hero {
                    value: format_mm_secs(self.countdown_remaining_secs),
                    caption: None,
                    centered: true,
                    large: true,
                    right_meta: None,
                },
                FlyoutBlock::ProgressBar {
                    label: String::new(),
                    value_text: String::new(),
                    ratio,
                    tone: BarTone::Accent,
                },
                FlyoutBlock::ButtonBar(vec![
                    FlyoutButton::new(5, loc::t_fmt("CountdownMinutesShort", &["5"]), mins == 5),
                    FlyoutButton::new(10, loc::t_fmt("CountdownMinutesShort", &["10"]), mins == 10),
                ]),
                FlyoutBlock::ButtonBar(vec![
                    FlyoutButton::new(15, loc::t_fmt("CountdownMinutesShort", &["15"]), mins == 15),
                    FlyoutButton::new(30, loc::t_fmt("CountdownMinutesShort", &["30"]), mins == 30),
                ]),
                // `TimedWidgetPanel` custom duration (C2 TextInput, validated 1-1440 minutes).
                FlyoutBlock::TextInput {
                    id: 50,
                    label: loc::t("CountdownCustomMinutes"),
                    value: format!("{mins}"),
                    numeric: true,
                    password: false,
                    min: 1.0,
                    max: 1440.0,
                },
                FlyoutBlock::Separator,
                FlyoutBlock::ButtonBar(vec![
                    FlyoutButton::new(
                        1,
                        if self.countdown_running {
                            loc::t("TimedWidgetPause")
                        } else {
                            loc::t("TimedWidgetStart")
                        },
                        true,
                    )
                    .with_glyph(if self.countdown_running {
                        0xE769
                    } else {
                        0xE768
                    }),
                    FlyoutButton::new(2, loc::t("Reset"), false).with_glyph(0xE777),
                ]),
            ],
        }
    }

    /// Unified `SystemStatsWidget` flyout: localized metrics, hysteresis-gated GPU meters,
    /// `Chart`/`Sparkline` series and cached top processes (sampled off the UI thread).
    pub fn build_stats_spec(&self, settings: &DockSettings, is_dark: bool) -> FlyoutSpec {
        let pal = opentaskbar_design::palette(is_dark);
        let top = self
            .stats_top
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        let (cpu_model, gpu_model) = self
            .system_info
            .lock()
            .ok()
            .and_then(|guard| {
                guard.as_ref().map(|info| {
                    (
                        (!info.cpu.is_empty()).then(|| info.cpu.clone()),
                        info.primary_gpu_name().map(str::to_owned),
                    )
                })
            })
            .unwrap_or((None, None));
        let (_, used_gib, total_gib) = telemetry::sample_ram_info();
        let cores = std::thread::available_parallelism()
            .map(|n| n.get() as u64)
            .unwrap_or(1);
        let cores_label = loc::t_fmt("StatsLogicalCores", &[&cores.to_string()]);
        let cpu_col = threshold_color(&pal, self.cpu_pct, pal.widget_blue);
        let ram_col = threshold_color(&pal, self.ram_pct, pal.widget_accent);
        let gpu_col = threshold_color(&pal, self.gpu_pct, pal.success);
        let temp_unit = weather_unit(settings);
        let gpu_visible = gpu_metrics_visible(self.gpu_samples, self.gpu_misses);

        let mut cpu_history = self.stats.cpu_history.as_vec();
        if cpu_history.is_empty() {
            cpu_history = vec![self.cpu_pct as f32 / 100.0; 2];
        }
        let mut ram_history = self.stats.ram_history.as_vec();
        if ram_history.is_empty() {
            ram_history = vec![self.ram_pct as f32 / 100.0; 2];
        }
        let gpu_history = if gpu_visible {
            let history = self.stats.gpu_history.as_vec();
            if history.is_empty() {
                vec![self.gpu_pct as f32 / 100.0; 45]
            } else {
                history
            }
        } else {
            Vec::new()
        };
        let gpu_temp_badge = self
            .gpu_temp_c
            .map(|temp| telemetry::format_temperature(f64::from(temp), temp_unit));
        let uptime_meta = if gpu_visible && !self.gpu_engine_name.is_empty() {
            format!("{cores_label} · {}", self.gpu_engine_name)
        } else {
            cores_label.clone()
        };

        let mut blocks = vec![FlyoutBlock::SparkCardGrid(vec![
            flyout::SparkCard {
                title: loc::t("StatsCpuShort"),
                value: format_percent(self.cpu_pct),
                subtitle: Some(cpu_model.unwrap_or(cores_label)),
                badge: None,
                series: cpu_history,
                accent: cpu_col,
            },
            flyout::SparkCard {
                title: loc::t("StatsGpuShort"),
                value: if gpu_visible {
                    format_percent(self.gpu_pct)
                } else {
                    "--".to_owned()
                },
                subtitle: gpu_model.or_else(|| {
                    (gpu_visible && !self.gpu_engine_name.is_empty())
                        .then(|| self.gpu_engine_name.clone())
                }),
                badge: gpu_temp_badge,
                series: gpu_history,
                accent: gpu_col,
            },
            flyout::SparkCard {
                title: loc::t("StatsRamShort"),
                value: format_percent(self.ram_pct),
                subtitle: Some(format!(
                    "{} / {} GB",
                    telemetry::culture_number(f64::from(used_gib), 1),
                    telemetry::culture_number(f64::from(total_gib), 1)
                )),
                badge: None,
                series: ram_history,
                accent: ram_col,
            },
            flyout::SparkCard {
                title: loc::t("StatsUptime"),
                value: self.stats_uptime.clone(),
                subtitle: Some(uptime_meta),
                badge: None,
                series: Vec::new(),
                accent: pal.accent,
            },
        ])];
        blocks.push(FlyoutBlock::Separator);
        if top.is_empty() {
            // Wait for the background sampler; never do disk/process I/O on the UI thread.
            let sampling = self.stats_top_in_flight.load(Ordering::Relaxed)
                || self
                    .last_stats_top
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(10));
            blocks.push(FlyoutBlock::Note(loc::t(if sampling {
                "StatsSamplingProcesses"
            } else {
                "StatsTopProcessesEmpty"
            })));
        } else {
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t("StatsTopProcesses"),
                value: String::new(),
            });
            // Task Manager-style table over the stored union of heaviest and
            // busiest processes: the header row sorts (click ids 10=Cpu,
            // 11=Memory, 12=Name, handled by the live Stats handler), rows
            // show the top 8 for the active sort. CPU share is of total
            // machine CPU since the previous sweep; first-sweep and
            // near-zero shares render blank instead of "%0" noise.
            let mut top = top;
            match self.stats_process_sort {
                StatsProcessSort::Memory => top.sort_by_key(|row| std::cmp::Reverse(row.2)),
                StatsProcessSort::Cpu => top.sort_by(|a, b| {
                    b.3.unwrap_or(0.0)
                        .total_cmp(&a.3.unwrap_or(0.0))
                        .then_with(|| a.0.cmp(&b.0))
                }),
                StatsProcessSort::Name => top.sort_by(|a, b| a.0.cmp(&b.0)),
            }
            blocks.push(FlyoutBlock::ProcessTable {
                name_header_id: 12,
                cpu_header_id: 10,
                memory_header_id: 11,
                cpu_header: loc::t("StatsCpuShort"),
                memory_header: loc::t("Memory"),
                sorted: match self.stats_process_sort {
                    StatsProcessSort::Name => flyout::ProcessTableSort::Name,
                    StatsProcessSort::Cpu => flyout::ProcessTableSort::Cpu,
                    StatsProcessSort::Memory => flyout::ProcessTableSort::Memory,
                },
                rows: top
                    .into_iter()
                    .take(8)
                    .map(|(name, icon, bytes, cpu_percent)| flyout::ProcessTableRow {
                        icon,
                        label: name,
                        cpu: cpu_percent
                            .filter(|percent| *percent >= 0.5)
                            .map(
                                |percent| format_percent(percent.round().clamp(0.0, 100.0) as u32),
                            ),
                        memory: telemetry::format_bytes(bytes),
                    })
                    .collect(),
            });
        }
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(1, loc::t("TaskManager"), false).with_glyph(0xE9D9),
            FlyoutButton::new(2, loc::t("ResourceMonitor"), false).with_glyph(0xE9D2),
            FlyoutButton::new(3, loc::t("AiUsageRefresh"), false).with_glyph(0xE72C),
        ]));
        FlyoutSpec {
            atmosphere: None,
            title: loc::t("WidgetSystemStats"),
            subtitle: None,
            width_dips: 420.0,
            blocks,
        }
    }

    /// Compact period progress flyout for `dayprogress`, `weekprogress`, `monthprogress`,
    /// or `yearprogress`: focused period hero + elapsed/remaining tiles + all four bars.
    pub fn build_period_progress_spec(canonical_id: &str) -> FlyoutSpec {
        let info = telemetry::local_clock_info();
        let detail = telemetry::day_progress_detail();
        let fmt_hm = |h: u32, m: u32| {
            loc::t_fmt(
                "StatsUptimeHoursFormat",
                &[&h.to_string(), &format!("{m:02}")],
            )
        };
        let elapsed_label = loc::t("WidgetDetailElapsed");
        let remaining_label = loc::t("WidgetDetailRemaining");
        let month_name = telemetry::month_name(info.month);
        let year_label = info.year.to_string();
        let (title_key, hero_ratio, right_meta, tiles) = match canonical_id {
            "weekprogress" => (
                "WidgetWeekProgress",
                detail.week_ratio,
                loc::t_fmt(
                    "PeriodProgressRemainingDays",
                    &[&detail.week_remaining_days().to_string()],
                ),
                vec![
                    (elapsed_label, format!("{}/7", detail.week_day_index)),
                    (
                        remaining_label,
                        loc::t_fmt(
                            "WidgetDurationDay",
                            &[&detail.week_remaining_days().to_string()],
                        ),
                    ),
                    (
                        month_name.clone(),
                        format!("{}/{}", detail.day_of_month, detail.days_in_month),
                    ),
                    (
                        year_label,
                        format!("{}/{}", detail.day_of_year, detail.days_in_year),
                    ),
                ],
            ),
            "monthprogress" => (
                "WidgetMonthProgress",
                detail.month_ratio,
                loc::t_fmt(
                    "PeriodProgressRemainingDays",
                    &[&detail.month_remaining_days().to_string()],
                ),
                vec![
                    (
                        elapsed_label,
                        format!("{}/{}", detail.day_of_month, detail.days_in_month),
                    ),
                    (
                        remaining_label,
                        loc::t_fmt(
                            "WidgetDurationDay",
                            &[&detail.month_remaining_days().to_string()],
                        ),
                    ),
                    (
                        loc::t("DayProgressWeek"),
                        format!("{}/7", detail.week_day_index),
                    ),
                    (
                        year_label,
                        format!("{}/{}", detail.day_of_year, detail.days_in_year),
                    ),
                ],
            ),
            "yearprogress" => (
                "WidgetYearProgress",
                detail.year_ratio,
                loc::t_fmt(
                    "PeriodProgressRemainingDays",
                    &[&detail.year_remaining_days().to_string()],
                ),
                vec![
                    (
                        elapsed_label,
                        format!("{}/{}", detail.day_of_year, detail.days_in_year),
                    ),
                    (
                        remaining_label,
                        loc::t_fmt(
                            "WidgetDurationDay",
                            &[&detail.year_remaining_days().to_string()],
                        ),
                    ),
                    (
                        month_name.clone(),
                        format!("{}/{}", detail.day_of_month, detail.days_in_month),
                    ),
                    (
                        loc::t("DayProgressWeek"),
                        format!("{}/7", detail.week_day_index),
                    ),
                ],
            ),
            _ => (
                "WidgetDayProgress",
                detail.day_ratio,
                loc::t_fmt(
                    "DayProgressRemaining",
                    &[&detail.remaining_hours.to_string()],
                ),
                vec![
                    (
                        elapsed_label,
                        fmt_hm(detail.elapsed_hours, detail.elapsed_mins),
                    ),
                    (
                        remaining_label,
                        fmt_hm(detail.remaining_hours, detail.remaining_mins),
                    ),
                    (
                        month_name.clone(),
                        format!("{}/{}", detail.day_of_month, detail.days_in_month),
                    ),
                    (
                        year_label,
                        format!("{}/{}", detail.day_of_year, detail.days_in_year),
                    ),
                ],
            ),
        };
        let all_periods = [
            (
                "dayprogress",
                loc::t("DayProgressDay"),
                loc::t("DayProgressUnit"),
                day_progress_percent_text(detail.day_ratio),
                detail.day_ratio,
            ),
            (
                "weekprogress",
                loc::t("DayProgressWeek"),
                loc::t("WeekProgressUnit"),
                format!(
                    "{} · {}/7",
                    day_progress_percent_text(detail.week_ratio),
                    detail.week_day_index
                ),
                detail.week_ratio,
            ),
            (
                "monthprogress",
                month_name.clone(),
                month_name.clone(),
                format!(
                    "{} · {}/{}",
                    day_progress_percent_text(detail.month_ratio),
                    detail.day_of_month,
                    detail.days_in_month
                ),
                detail.month_ratio,
            ),
            (
                "yearprogress",
                loc::t("DayProgressYear"),
                loc::t("YearProgressUnit"),
                format!(
                    "{} · {}/{}",
                    day_progress_percent_text(detail.year_ratio),
                    detail.day_of_year,
                    detail.days_in_year
                ),
                detail.year_ratio,
            ),
        ];
        let primary_key = match canonical_id {
            "weekprogress" | "monthprogress" | "yearprogress" => canonical_id,
            _ => "dayprogress",
        };
        let mut blocks = vec![
            FlyoutBlock::Hero {
                value: day_progress_percent_text(hero_ratio),
                caption: Some(info.full_date.clone()),
                centered: false,
                large: false,
                right_meta: Some(right_meta),
            },
            FlyoutBlock::MetricTiles(tiles),
            FlyoutBlock::Separator,
        ];
        if let Some((_, full_label, _, value_text, ratio)) =
            all_periods.iter().find(|(id, ..)| *id == primary_key)
        {
            blocks.push(FlyoutBlock::ProgressBar {
                label: full_label.clone(),
                value_text: value_text.clone(),
                ratio: *ratio,
                tone: BarTone::Accent,
            });
        }
        for (id, _, short_label, _, ratio) in &all_periods {
            if *id != primary_key {
                blocks.push(FlyoutBlock::MiniProgressBar {
                    label: short_label.clone(),
                    value_text: day_progress_percent_text(*ratio),
                    ratio: *ratio,
                    tone: BarTone::Accent,
                });
            }
        }
        FlyoutSpec {
            atmosphere: Some(SurfaceAtmosphere::DayProgress(DayArcPhase::from_hour(
                info.hour,
            ))),
            title: loc::t(title_key),
            subtitle: Some(info.full_date),
            width_dips: 264.0,
            blocks,
        }
    }

    /// Developer analytics detail flyout (Plausible, DataFast, Dub): period totals,
    /// % trend vs previous period, daily chart & breakdown, and live refresh/dashboard actions.
    pub fn build_analytics_spec(
        &self,
        id: &str,
        settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        let Some(meta) = telemetry::analytics_provider_meta(id) else {
            return Self::analytics_unavailable_spec(id);
        };
        let snap = self
            .analytics
            .lock()
            .ok()
            .map(|cache| cache.snapshot(meta.id))
            .unwrap_or_default();
        let configured = telemetry::analytics_is_configured(meta.id, settings);
        let Some(kind) = AnalyticsAtmosphereKind::for_snapshot(meta.id, &snap) else {
            return Self::analytics_unavailable_spec(id);
        };
        let period = loc::t(meta.period_key);
        let metric = loc::t(meta.primary_metric_key);
        let accent = kind.accent(is_dark);
        // The brand header is always attached: an unconfigured or still-empty cache paints
        // the calm idle wash, and cached traffic alone lights the live wash.
        let atmosphere = Some(SurfaceAtmosphere::Analytics(kind));
        let status = loc::t(if kind.is_active() {
            "MediaLive"
        } else {
            "Idle"
        });
        let workspace = if meta.requires_site_id {
            let site = telemetry::plausible_site_id(settings);
            if site.is_empty() {
                widget_name(meta.id)
            } else {
                site
            }
        } else {
            widget_name(meta.id)
        };

        let mut blocks = vec![FlyoutBlock::GalleryHeader {
            glyph: 0xE9D2,
            glyph_color: accent,
            title: workspace,
            right_caption: Some(period.clone()),
        }];
        if let Some(total) = snap.primary_count {
            let trend_text = snap.trend_pct.and_then(telemetry::format_trend_pct);
            blocks.push(FlyoutBlock::Hero {
                value: telemetry::format_exact_count(total),
                caption: Some(format!("{metric} · {status}")),
                centered: false,
                large: true,
                right_meta: trend_text,
            });
            if let Some(peak) = snap.daily.iter().max_by_key(|point| point.count) {
                blocks.push(FlyoutBlock::StatRow {
                    label: loc::t("AnalyticsPeakDay"),
                    value: format!(
                        "{} · {}",
                        peak.date,
                        telemetry::format_exact_count(peak.count)
                    ),
                });
            }

            if !snap.daily.is_empty() {
                blocks.push(FlyoutBlock::Separator);
                let bars: Vec<flyout::BarChartPoint> = snap
                    .daily
                    .iter()
                    .map(|p| flyout::BarChartPoint {
                        label: p.date.clone(),
                        value: p.count as f32,
                        display_value: telemetry::format_exact_count(p.count),
                    })
                    .collect();
                blocks.push(FlyoutBlock::BarChart {
                    label: loc::t("AnalyticsDailyBreakdown"),
                    bars,
                    accent,
                    unit_suffix: String::new(),
                });
            }
        }

        if !configured && snap.primary_count.is_none() {
            let msg = if !telemetry::analytics_has_api_key(meta.id) {
                loc::t("AnalyticsConfigureHint")
            } else {
                loc::t("AnalyticsSiteMissing")
            };
            blocks.push(FlyoutBlock::Note(msg));
            blocks.push(FlyoutBlock::Separator);
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(3, loc::t("Settings"), true).with_glyph(0xE713),
                FlyoutButton::new(2, loc::t("AiUsageOpenDashboard"), false).with_glyph(0xE8A7),
            ]));
        } else if snap.loading && snap.primary_count.is_none() {
            blocks.push(FlyoutBlock::StateBanner {
                kind: flyout::FlyoutStateKind::Loading,
                title: loc::t("AiUsageStatusLoading"),
                detail: None,
                action_id: None,
                action_label: None,
            });
        } else if let Some(err) = snap.error {
            let kind = if snap.primary_count.is_some() {
                flyout::FlyoutStateKind::Stale
            } else {
                flyout::FlyoutStateKind::Error
            };
            blocks.push(FlyoutBlock::StateBanner {
                kind,
                title: loc::t(err.status_key()),
                detail: None,
                action_id: Some(1),
                action_label: Some(loc::t("FlyoutRetry")),
            });
        }

        FlyoutSpec {
            atmosphere,
            // The branded HeroHeader row carries the identity, like the Weather flyout.
            title: String::new(),
            subtitle: None,
            width_dips: 344.0,
            blocks,
        }
    }

    /// Multi-monitor Brightness flyout (`320` DIP): a hero readout, one slider card per
    /// monitor and the link, refresh and display-settings tools below the list.
    ///
    /// `slots` binds slider `100 + n` to a monitor id for the whole session, so a rescan
    /// that reorders or drops displays can never retarget a drag in progress.
    pub fn build_brightness_spec(
        &self,
        settings: &DockSettings,
        is_dark: bool,
        slots: &mut Vec<String>,
    ) -> FlyoutSpec {
        let snap = self.brightness.snapshot();
        let supported_count = snap.monitors.iter().filter(|m| m.is_supported()).count();
        let mut blocks = vec![FlyoutBlock::HeroHeader {
            glyph: 0xE706,
            glyph_color: design::palette(is_dark).widget_accent,
            title: loc::t("WidgetBrightness"),
            subtitle: match snap.monitors.as_slice() {
                [] => None,
                [only] => Some(only.name.clone()),
                many => Some(loc::t_fmt(
                    "BrightnessDisplayCount",
                    &[&many.len().to_string()],
                )),
            },
            right_value: Some(
                Self::brightness_primary_percent(&snap)
                    .map_or_else(|| "—".to_owned(), |level| format_percent(u32::from(level))),
            ),
        }];

        if !snap.initialized && snap.loading {
            blocks.push(FlyoutBlock::Note(loc::t("BrightnessDetecting")));
        } else if snap.monitors.is_empty() {
            blocks.push(FlyoutBlock::Note(loc::t("BrightnessNoMonitors")));
        } else {
            let show_primary_badge = snap.monitors.len() > 1;
            for mon in &snap.monitors {
                let slot = slots.iter().position(|id| *id == mon.id).or_else(|| {
                    (slots.len() < BRIGHTNESS_SLIDERS.count()).then(|| {
                        slots.push(mon.id.clone());
                        slots.len() - 1
                    })
                });
                let Some(slot) = slot else { continue };
                let supported = mon.is_supported();
                blocks.push(FlyoutBlock::BrightnessSlider {
                    slider_id: BRIGHTNESS_SLIDERS.start() + slot as u32,
                    name: mon.name.clone(),
                    badge: (mon.is_primary && show_primary_badge)
                        .then(|| loc::t("BrightnessPrimaryBadge")),
                    value_text: if supported {
                        format_percent(u32::from(mon.level))
                    } else {
                        "—".to_owned()
                    },
                    ratio: if supported {
                        f32::from(mon.level) / 100.0
                    } else {
                        0.0
                    },
                    is_internal: mon.is_internal,
                    supported,
                    unavailable_hint: (!supported).then(|| loc::t("BrightnessDdcUnavailable")),
                });
            }
        }

        let mut tools = Vec::new();
        if supported_count >= 2 {
            tools.push(FlyoutButton::new(
                1,
                loc::t("BrightnessLinkAll"),
                settings.brightness_unison(),
            ));
        }
        tools.push(FlyoutButton::new(2, loc::t("AiUsageRefresh"), false).with_glyph(0xE72C));
        blocks.push(FlyoutBlock::ButtonBar(tools));
        blocks.push(FlyoutBlock::ButtonBar(vec![FlyoutButton::new(
            3,
            loc::t("DisplayOpenSettings"),
            false,
        )]));

        let brightness_mood = BrightnessMood::from_levels(
            snap.monitors
                .iter()
                .filter(|m| m.is_supported())
                .map(|m| m.level),
            self.night_light_on,
        );
        FlyoutSpec {
            atmosphere: Some(SurfaceAtmosphere::Brightness(brightness_mood)),
            // The hero carries the title; a header strip would repeat it.
            title: String::new(),
            subtitle: None,
            width_dips: 320.0,
            blocks,
        }
    }

    /// Placeholder flyout for an analytics widget id that does not resolve to a provider.
    fn analytics_unavailable_spec(id: &str) -> FlyoutSpec {
        FlyoutSpec {
            atmosphere: None,
            title: widget_name(id),
            subtitle: None,
            width_dips: 312.0,
            blocks: vec![FlyoutBlock::Note(loc::t("AnalyticsStatusUnavailable"))],
        }
    }
    /// `open_widget_flyout`'s return value means "persist settings and reload
    /// them live". Only a real `LiveEvent::Click` / `TextCommit` that actually
    /// changed a setting may return `true`; opening a flyout on hover must never
    /// do so (on the dock UI thread that chain blocks the WH_MOUSE_LL hook owner).
    pub fn flyout_settings_changed(id: &str, live_change: bool) -> bool {
        live_change
            && matches!(
                id,
                "stockmarket" | "crypto" | "awake" | "clipboardhistory" | "brightness"
            )
    }
}

/// NetSpeed flyout click id of the Windows network settings button.
pub const NETWORK_SETTINGS_ID: u32 = 5;
/// NetSpeed flyout click id of the per-application enable/update action.
pub const NET_APPS_ENABLE_ID: u32 = 22;
/// Applications listed in the NetSpeed flyout (top 10 by network usage).
const NET_APPS_LIMIT: usize = 10;

impl WidgetRuntime {
    /// The NetSpeed flyout: live download/upload sparkline cards with session
    /// totals, top-10 per-application usage list, and Windows network settings.
    pub fn netspeed_flyout(&self, _settings: &DockSettings, is_dark: bool) -> FlyoutSpec {
        let pal = opentaskbar_design::palette(is_dark);
        let net = &self.net;
        let down_series: Vec<f32> = if self.net_down_history.is_empty() {
            vec![net.rx_bps.unwrap_or(0) as f32; 2]
        } else {
            self.net_down_history.iter().map(|&v| v as f32).collect()
        };
        let up_series: Vec<f32> = if self.net_up_history.is_empty() {
            vec![net.tx_bps.unwrap_or(0) as f32; 2]
        } else {
            self.net_up_history.iter().map(|&v| v as f32).collect()
        };
        let mut blocks = vec![FlyoutBlock::SparkCardGrid(vec![
            flyout::SparkCard {
                title: loc::t("NetworkDownload"),
                value: network_speed_text(net.rx_bps),
                subtitle: Some(format!(
                    "{}: {}",
                    loc::t("NetworkSessionReceived"),
                    network_total_text(net.session_rx, net.rx_bps.is_some())
                )),
                badge: None,
                series: down_series,
                accent: pal.widget_blue,
            },
            flyout::SparkCard {
                title: loc::t("NetworkUpload"),
                value: network_speed_text(net.tx_bps),
                subtitle: Some(format!(
                    "{}: {}",
                    loc::t("NetworkSessionSent"),
                    network_total_text(net.session_tx, net.tx_bps.is_some())
                )),
                badge: None,
                series: up_series,
                accent: pal.widget_accent,
            },
        ])];
        blocks.push(FlyoutBlock::Separator);
        blocks.append(&mut self.net_apps_blocks(is_dark));
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(NETWORK_SETTINGS_ID, loc::t("NetworkSettings"), false)
                .with_glyph(0xE701),
        ]));
        FlyoutSpec {
            atmosphere: None,
            title: loc::t("NetworkUsageTitle"),
            subtitle: (!net.adapter_name.is_empty())
                .then(|| loc::t_fmt("NetworkAdapterLabel", &[&net.adapter_name])),
            width_dips: 420.0,
            blocks,
        }
    }

    /// Per-application section of the NetSpeed flyout (shown while its widget
    /// setting is on): the busiest apps while the network monitor runs,
    /// otherwise what it is doing or a way to retry the setup.
    pub fn net_apps_blocks(&self, is_dark: bool) -> Vec<FlyoutBlock> {
        let pal = opentaskbar_design::palette(is_dark);
        let monitor = &self.net_monitor;
        let status = monitor.status();
        let rows = monitor.rows(NET_APPS_LIMIT);
        let (status_label, status_color) = match status {
            NetMonitorStatus::Running => (
                loc::t_fmt("NetworkAppsActive", &[&rows.len().to_string()]),
                pal.success,
            ),
            NetMonitorStatus::Idle
            | NetMonitorStatus::Checking
            | NetMonitorStatus::Starting
            | NetMonitorStatus::Configuring(_) => {
                (loc::t("NetworkAppsStarting"), pal.text_secondary)
            }
            NetMonitorStatus::NotInstalled => (loc::t("WidgetDetailOff"), pal.text_secondary),
            NetMonitorStatus::NeedsUpdate => (loc::t("NetworkAppsNeedsUpdate"), pal.warning),
            NetMonitorStatus::Failed => (loc::t("NetworkAppsFailed"), pal.danger),
        };
        let mut blocks = vec![FlyoutBlock::StatusHeader {
            title: loc::t("NetworkAppsTitle"),
            status_label,
            status_color,
            action_id: None,
            action_label: None,
        }];
        match status {
            NetMonitorStatus::Running => {
                if rows.is_empty() {
                    blocks.push(FlyoutBlock::GlyphStatRow {
                        glyph: 0xE7FC,
                        glyph_color: pal.text_secondary,
                        icon: None,
                        label: loc::t("NetworkAppsIdleNow"),
                        detail: None,
                        value: String::new(),
                    });
                }
                for row in rows {
                    let received = telemetry::format_speed(row.received.round() as u64);
                    let sent = telemetry::format_speed(row.sent.round() as u64);
                    blocks.push(FlyoutBlock::GlyphStatRow {
                        glyph: 0xE7FC,
                        glyph_color: pal.accent,
                        icon: row.exe_path.as_deref().and_then(|exe| {
                            opentaskbar_platform::icon_cache::extract_process_icon_cached(exe).map(
                                |raw| opentaskbar_ui::flyout::FlyoutIcon {
                                    width: raw.width,
                                    height: raw.height,
                                    bgra: raw.pixels.to_vec(),
                                },
                            )
                        }),
                        label: row.name,
                        detail: None,
                        value: loc::t_fmt("NetworkAppTraffic", &[&received, &sent]),
                    });
                }
            }
            NetMonitorStatus::NotInstalled | NetMonitorStatus::Failed => {
                blocks.push(FlyoutBlock::GlyphActionRow {
                    id: NET_APPS_ENABLE_ID,
                    glyph: 0xE774,
                    glyph_color: pal.accent,
                    title: loc::t("NetworkAppsEnable"),
                    subtitle: Some(loc::t("NetworkAppsAdminOnce")),
                    badge: None,
                });
            }
            NetMonitorStatus::NeedsUpdate => {
                blocks.push(FlyoutBlock::GlyphActionRow {
                    id: NET_APPS_ENABLE_ID,
                    glyph: 0xE777,
                    glyph_color: pal.warning,
                    title: loc::t("NetworkAppsUpdate"),
                    subtitle: Some(loc::t("NetworkAppsAdminOnce")),
                    badge: None,
                });
            }
            _ => {}
        }
        blocks
    }

    /// Expanded fixed-drives flyout for the Storage widget (`DriveType.Fixed && IsReady`),
    /// with full-width File Explorer and Disk Cleanup action buttons.
    pub fn build_storage_spec(drives: &[telemetry::DriveSpace]) -> FlyoutSpec {
        let mut blocks: Vec<FlyoutBlock> = drives
            .iter()
            .take(6)
            .map(|d| {
                let used = (d.total_gb - d.free_gb).max(0.0);
                FlyoutBlock::ProgressBar {
                    label: format!("{}:", d.letter),
                    value_text: d.format_capacity_pair(),
                    ratio: (used / d.total_gb.max(1.0)) as f32,
                    tone: BarTone::Usage,
                }
            })
            .collect();
        if drives.len() > 6 {
            blocks.push(FlyoutBlock::Note(format!("+{}", drives.len() - 6)));
        }
        if blocks.is_empty() {
            blocks.push(FlyoutBlock::Note(loc::t("StorageNoFixedDrives")));
        }
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(vec![FlyoutButton::new(
            1,
            loc::t("OpenFileExplorer"),
            false,
        )]));
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(2, loc::t("StorageDiskCleanup"), false).with_glyph(0xEA99),
        ]));
        let peak_ratio = drives
            .iter()
            .map(|d| ((d.total_gb - d.free_gb).max(0.0)) / d.total_gb.max(1.0))
            .fold(0.0_f64, f64::max);
        FlyoutSpec {
            atmosphere: Some(SurfaceAtmosphere::Storage(StorageMood::from_usage(
                peak_ratio,
            ))),
            title: loc::t("WidgetStorage"),
            subtitle: None,
            width_dips: 286.0,
            blocks,
        }
    }
}
