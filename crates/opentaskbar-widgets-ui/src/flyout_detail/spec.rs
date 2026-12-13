#![allow(clippy::map_unwrap_or)]
use crate::*;
use opentaskbar_ui::atmosphere::{
    AnalyticsAtmosphereKind, AudioMood, BluetoothMood, BrightnessMood, CountdownMood, DayArcPhase,
    SkyTime, SurfaceAtmosphere, TimerMood,
};
use opentaskbar_ui::flyout::FlyoutButton;
use opentaskbar_widgets::telemetry::TrafficWindow;

impl WidgetRuntime {
    pub fn stock_market_spec(display: &StockMarketDisplay, is_dark: bool) -> FlyoutSpec {
        let pal = opentaskbar_design::palette(is_dark);
        let subtitle = match (&display.change, &display.freshness) {
            (Some(change), Some(fresh)) => format!("{change} · {} · {fresh}", display.exchange),
            (Some(change), None) => format!("{change} · {}", display.exchange),
            (None, Some(fresh)) => format!("{} · {fresh}", display.exchange),
            (None, None) => loc::t(display.status_key),
        };
        let mut blocks = vec![
            FlyoutBlock::HeroHeader {
                glyph: 0xe9d9,
                glyph_color: if display.change.is_some() {
                    if display.change_positive {
                        pal.success
                    } else {
                        pal.danger
                    }
                } else {
                    pal.widget_accent
                },
                title: display.symbol.clone(),
                subtitle: Some(subtitle),
                right_value: display.price.clone(),
            },
            FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(
                    10,
                    "1D".to_owned(),
                    display.period == opentaskbar_core::settings::StockMarketPeriod::Day,
                ),
                FlyoutButton::new(
                    11,
                    "7D".to_owned(),
                    display.period == opentaskbar_core::settings::StockMarketPeriod::Week,
                ),
                FlyoutButton::new(
                    12,
                    "1M".to_owned(),
                    display.period == opentaskbar_core::settings::StockMarketPeriod::Month,
                ),
                FlyoutButton::new(
                    13,
                    "1Y".to_owned(),
                    display.period == opentaskbar_core::settings::StockMarketPeriod::Year,
                ),
            ]),
        ];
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
        if !candles.is_empty() {
            blocks.push(FlyoutBlock::CandlestickChart {
                label: display.symbol.clone(),
                candles,
            });
        }
        let mut tiles = Vec::new();
        if let Some(price) = &display.last_trade {
            tiles.push((loc::t("StockMarketLastTrade"), price.clone()));
        }
        if let Some(price) = &display.previous_close {
            tiles.push((loc::t("StockMarketPreviousClose"), price.clone()));
        }
        if let Some(price) = &display.price {
            tiles.push((loc::t("StockMarketSmartMid"), price.clone()));
        }
        if let Some(change) = &display.change {
            tiles.push((loc::t("CurrencyChange"), change.clone()));
        }
        if !tiles.is_empty() {
            blocks.push(FlyoutBlock::MetricTiles(tiles));
        }
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(1, loc::t("AiUsageRefresh"), false).with_glyph(0xE72C),
        ]));
        FlyoutSpec {
            atmosphere: None,
            title: String::new(),
            subtitle: None,
            width_dips: 380.0,
            blocks,
        }
    }

    pub fn crypto_spec(display: &CryptoDisplay, is_dark: bool) -> FlyoutSpec {
        let pal = opentaskbar_design::palette(is_dark);
        let trend_color = if display.change_positive {
            pal.success
        } else {
            pal.danger
        };
        let subtitle = match &display.change {
            Some(change) => format!("{change} · {}", display.period_label),
            None => loc::t(display.status_key),
        };
        let mut blocks = vec![FlyoutBlock::HeroHeader {
            glyph: 0xe945,
            glyph_color: if display.price.is_some() {
                trend_color
            } else {
                pal.widget_accent
            },
            title: display.pair.clone(),
            subtitle: Some(subtitle),
            right_value: display.price.clone(),
        }];
        if display.history.iter().any(Option::is_some) {
            blocks.push(FlyoutBlock::HistoryChart {
                label: display.period_label.clone(),
                points: display.history.clone(),
                accent: trend_color,
            });
        }
        let mut tiles = Vec::new();
        if let Some(high) = &display.high_price {
            tiles.push((loc::t("FinanceHigh"), high.clone()));
        }
        if let Some(low) = &display.low_price {
            tiles.push((loc::t("FinanceLow"), low.clone()));
        }
        if let Some(change) = &display.change {
            tiles.push((loc::t("CryptoChange"), change.clone()));
        }
        if let Some(as_of) = &display.as_of {
            tiles.push((loc::t("CryptoAsOf"), as_of.clone()));
        }
        if !tiles.is_empty() {
            blocks.push(FlyoutBlock::MetricTiles(tiles));
        }
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(1, loc::t("AiUsageRefresh"), false).with_glyph(0xE72C),
        ]));
        FlyoutSpec {
            atmosphere: None,
            title: String::new(),
            subtitle: None,
            width_dips: 360.0,
            blocks,
        }
    }

    pub fn currency_spec(display: &CurrencyDisplay, is_dark: bool) -> FlyoutSpec {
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
        let subtitle = match (&display.change, &display.published_on) {
            (Some(change), Some(date)) => format!("{change} · {date}"),
            (Some(change), None) => change.clone(),
            (None, Some(date)) => date.clone(),
            (None, None) => loc::t(display.status_key),
        };
        let mut blocks = vec![FlyoutBlock::HeroHeader {
            glyph: 0xe8c7,
            glyph_color: trend_color,
            title: display.pair.clone(),
            subtitle: Some(subtitle),
            right_value: display.rate.clone(),
        }];
        if display.history.iter().any(Option::is_some) {
            blocks.push(FlyoutBlock::HistoryChart {
                label: display.pair.clone(),
                points: display.history.clone(),
                accent: trend_color,
            });
        }
        let mut tiles = Vec::new();
        if let Some(high) = &display.high_30d {
            tiles.push((loc::t("FinanceHigh"), high.clone()));
        }
        if let Some(low) = &display.low_30d {
            tiles.push((loc::t("FinanceLow"), low.clone()));
        }
        if let Some(change) = &display.change {
            tiles.push((loc::t("CurrencyChange"), change.clone()));
        }
        if let Some(date) = &display.published_on {
            tiles.push((loc::t("CryptoAsOf"), date.clone()));
        }
        if !tiles.is_empty() {
            blocks.push(FlyoutBlock::MetricTiles(tiles));
        }
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(1, loc::t("AiUsageRefresh"), false).with_glyph(0xE72C),
        ]));
        FlyoutSpec {
            atmosphere: None,
            title: String::new(),
            subtitle: None,
            width_dips: 360.0,
            blocks,
        }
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
        // Chip, flyout and tooltip all use the same effective unit / formatting.
        let (temp, feels, today_range) = weather_display(snap, settings);
        let unit = weather_unit(settings);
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
        let mut blocks = vec![
            FlyoutBlock::HeroHeader {
                glyph: if atmosphere.is_some_and(SurfaceAtmosphere::is_clear_night) {
                    0xe708
                } else {
                    weather_icon_glyph(snap.kind)
                },
                glyph_color: weather_icon_color(snap.kind, dark_icon),
                title: if city.is_empty() {
                    loc::t("WidgetWeather")
                } else {
                    city.clone()
                },
                subtitle: Some(if snap.condition.is_empty() {
                    loc::t("WidgetWeather")
                } else {
                    snap.condition.clone()
                }),
                right_value: Some(if snap.temp_c.is_empty() {
                    "—".to_owned()
                } else {
                    temp
                }),
            },
            // Balanced 2×2 metric grid (Feels Like, Humidity, Wind, Today Hi/Lo).
            FlyoutBlock::MetricTiles(vec![
                (
                    loc::t("FeelsLikeLabel"),
                    if snap.feels_like.is_empty() {
                        "—".to_owned()
                    } else {
                        feels
                    },
                ),
                (loc::t("WeatherHumidity"), dash_or(&snap.humidity)),
                (loc::t("WeatherWind"), dash_or(&wind)),
                (loc::t("WeatherToday"), dash_or(&today_range)),
            ]),
            FlyoutBlock::StatRow {
                label: loc::t("WeatherSource"),
                value: "Open-Meteo".to_owned(),
            },
        ];
        if !snap.forecast_days.is_empty() {
            blocks.push(FlyoutBlock::Separator);
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t("WeatherForecast3Days"),
                value: String::new(),
            });
            for (i, (day, condition, high_low)) in snap.forecast_days.iter().take(3).enumerate() {
                let value = if let Some((Some(hi), Some(lo))) = snap.forecast_hi_lo_c.get(i) {
                    format!(
                        "{} / {}",
                        telemetry::format_temperature(*hi, unit),
                        telemetry::format_temperature(*lo, unit)
                    )
                } else {
                    high_low.clone()
                };
                let kind = snap
                    .forecast_kinds
                    .get(i)
                    .copied()
                    .unwrap_or(WeatherKind::Cloudy);
                blocks.push(FlyoutBlock::GlyphStatRow {
                    glyph: weather_icon_glyph(kind),
                    glyph_color: weather_icon_color(kind, dark_icon),
                    icon: None,
                    label: day.clone(),
                    detail: Some(condition.clone()),
                    value,
                });
            }
        }
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(1, loc::t("AiUsageRefresh"), false).with_glyph(0xE72C),
        ]));
        FlyoutSpec {
            atmosphere,
            title: String::new(),
            subtitle: None,
            width_dips: 312.0,
            blocks,
        }
    }

    pub fn prayer_flyout(&self, settings: &DockSettings) -> FlyoutSpec {
        self.prayer_flyout_for("prayer", settings)
    }

    pub fn prayer_flyout_for(&self, id: &str, settings: &DockSettings) -> FlyoutSpec {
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
                "SocialStatusConfigure"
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
        let configured = !handle.is_empty();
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
                "SocialSetupHint"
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

    /// Trading-desk Markets flyout: reactive `SurfaceAtmosphere::Market(trend)`, HeroHeader,
    /// Single-instrument Markets flyout: Hero header, intraday sparkline, 24h OHLCV stats, and Refresh.
    #[must_use]
    pub fn markets_spec(snap: &telemetry::MarketsCache, active: &str, is_dark: bool) -> FlyoutSpec {
        use telemetry::{MarketTrend, MarketsStatus};

        let trend_color = |trend: MarketTrend| -> Rgb {
            match trend {
                MarketTrend::Bullish => {
                    if is_dark {
                        (0x34, 0xd3, 0x99)
                    } else {
                        (0x05, 0x96, 0x69)
                    }
                }
                MarketTrend::Bearish => {
                    if is_dark {
                        (0xfb, 0x71, 0x85)
                    } else {
                        (0xe1, 0x1d, 0x48)
                    }
                }
                MarketTrend::Flat => {
                    if is_dark {
                        (0xea, 0xb3, 0x08)
                    } else {
                        (0xb4, 0x53, 0x09)
                    }
                }
            }
        };
        let trend_glyph = |trend: MarketTrend| -> u16 {
            match trend {
                MarketTrend::Bullish => 0xE74A,
                MarketTrend::Bearish => 0xE74B,
                MarketTrend::Flat => 0xE9D2,
            }
        };

        let ticker = telemetry::market_display_ticker(active);
        let active_quote = snap.quote(active);
        let active_trend = active_quote.map_or(MarketTrend::Flat, telemetry::MarketQuote::trend);
        let active_color = trend_color(active_trend);

        let hero_subtitle = match active_quote {
            Some(q) => format!("{} · 24h", q.signed_delta()),
            None => match snap.status {
                MarketsStatus::RateLimited => loc::t("MarketsRateLimited"),
                MarketsStatus::Error => loc::t("MarketsUnavailable"),
                _ => loc::t("MarketsLoading"),
            },
        };
        let hero_price = active_quote.map(telemetry::MarketQuote::full_price);

        let mut blocks = vec![FlyoutBlock::HeroHeader {
            glyph: trend_glyph(active_trend),
            glyph_color: active_color,
            title: telemetry::market_display_name(active),
            subtitle: Some(hero_subtitle),
            right_value: hero_price,
        }];

        if let Some(quote) = active_quote {
            let chart_points = quote.normalized_sparkline();
            if chart_points.len() >= 2 {
                blocks.push(FlyoutBlock::Chart {
                    label: ticker,
                    series: vec![(quote.symbol.clone(), chart_points)],
                    accent: active_color,
                });
            }
            let mut tiles = Vec::new();
            if let Some(high) = quote.high_24h {
                tiles.push((
                    loc::t("FinanceHigh"),
                    telemetry::format_market_price_full(&quote.symbol, high),
                ));
            }
            if let Some(low) = quote.low_24h {
                tiles.push((
                    loc::t("FinanceLow"),
                    telemetry::format_market_price_full(&quote.symbol, low),
                ));
            }
            if let Some(open) = quote.open_24h {
                tiles.push((
                    loc::t("FinanceOpen"),
                    telemetry::format_market_price_full(&quote.symbol, open),
                ));
            }
            if let Some(vol) = quote.quote_volume_24h {
                tiles.push((
                    loc::t("FinanceVolume"),
                    telemetry::format_market_volume_compact(vol),
                ));
            }
            if !tiles.is_empty() {
                blocks.push(FlyoutBlock::MetricTiles(tiles));
            }
        }

        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(1, loc::t("AiUsageRefresh"), false).with_glyph(0xE72C),
        ]));

        FlyoutSpec {
            atmosphere: Some(SurfaceAtmosphere::Market(active_trend)),
            title: String::new(),
            subtitle: None,
            width_dips: 360.0,
            blocks,
        }
    }

    pub fn twitch_flyout(&self, settings: &DockSettings) -> FlyoutSpec {
        self.twitch_flyout_with_logins(settings).0
    }

    /// Builds the Twitch flyout alongside the exact snapshot of clickable channel logins
    /// (live rows followed by offline rows) mapped to unified action row IDs `100..`,
    /// avoiding TOCTOU mismatches if a poll completes while the flyout is open.
    pub fn twitch_flyout_with_logins(&self, settings: &DockSettings) -> (FlyoutSpec, Vec<String>) {
        let channels = twitch_channels(settings);
        let configured = !channels.is_empty();
        let cache = self
            .twitch
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        let live_count = cache.live_count();
        let live_color = (0xf4u8, 0x3f, 0x5e);
        let status = if !configured {
            loc::t("TwitchUnconfigured")
        } else if live_count > 0 {
            loc::t_fmt("TwitchLiveNow", &[&live_count.to_string()])
        } else {
            loc::t("TwitchAllOffline")
        };
        let hero_right_value = if !configured {
            "—".to_owned()
        } else if let Some(channel) = twitch_single_channel(&channels, &cache) {
            if channel.is_live {
                telemetry::format_twitch_count(channel.viewers)
            } else if let Some(followers) = channel.followers {
                telemetry::format_twitch_count(followers)
            } else {
                "0".to_owned()
            }
        } else {
            live_count.to_string()
        };
        let mut row_logins: Vec<String> = Vec::new();
        let mut blocks = vec![FlyoutBlock::HeroHeader {
            glyph: 0xE93E,
            glyph_color: live_color,
            title: loc::t("WidgetTwitch"),
            subtitle: Some(status),
            right_value: Some(hero_right_value),
        }];
        if !configured {
            blocks.push(FlyoutBlock::Note(loc::t("TwitchUnconfigured")));
        } else if cache.channels.is_empty() {
            blocks.push(FlyoutBlock::Note(if cache.error {
                loc::t("SystemDataUnavailable")
            } else {
                loc::t("AiUsageStatusLoading")
            }));
        } else {
            for channel in cache.live_channels() {
                let id = 100 + row_logins.len() as u32;
                row_logins.push(channel.login.clone());
                let mut parts: Vec<String> = Vec::with_capacity(3);
                if !channel.game_name.is_empty() {
                    parts.push(channel.game_name.clone());
                }
                if let Some(followers) = channel.followers {
                    parts.push(format_twitch_followers(followers));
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
                    badge: Some(telemetry::format_twitch_count(channel.viewers)),
                });
            }
            let offline: Vec<&telemetry::TwitchChannelStatus> = cache.offline_channels().collect();
            if !offline.is_empty() {
                blocks.push(FlyoutBlock::Separator);
                blocks.push(FlyoutBlock::StatRow {
                    label: loc::t("TwitchOfflineSection"),
                    value: offline.len().to_string(),
                });
                for channel in offline {
                    let id = 100 + row_logins.len() as u32;
                    row_logins.push(channel.login.clone());
                    blocks.push(FlyoutBlock::GlyphActionRow {
                        id,
                        glyph: 0xE7C8,
                        glyph_color: (0x8b, 0x8b, 0x93),
                        title: channel.display_name.clone(),
                        subtitle: None,
                        badge: channel.followers.map(telemetry::format_twitch_count),
                    });
                }
            }
        }
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(1, loc::t("AiUsageRefresh"), false).with_glyph(0xE72C),
            FlyoutButton::new(2, loc::t("Settings"), false).with_glyph(0xE713),
        ]));
        (
            FlyoutSpec {
                atmosphere: Some(SurfaceAtmosphere::LiveStream { live_count }),
                title: loc::t("WidgetTwitch"),
                subtitle: None,
                width_dips: 320.0,
                blocks,
            },
            row_logins,
        )
    }

    pub fn kick_flyout(&self, settings: &DockSettings, is_dark: bool) -> FlyoutSpec {
        self.kick_flyout_with_logins(settings, is_dark).0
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
        let configured = !channels.is_empty();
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
        let status = if !configured {
            loc::t("KickUnconfigured")
        } else if live_count > 0 {
            loc::t_fmt("KickLiveNow", &[&live_count.to_string()])
        } else {
            loc::t("KickAllOffline")
        };
        let hero_right = if !configured {
            "—".to_owned()
        } else if channels.len() == 1 {
            if let Some(primary) = cache.primary_channel() {
                if primary.is_live {
                    telemetry::format_kick_count(primary.viewers)
                } else if let Some(followers) = primary.followers {
                    telemetry::format_kick_count(followers)
                } else {
                    "0".to_owned()
                }
            } else {
                live_count.to_string()
            }
        } else {
            live_count.to_string()
        };

        let mut row_slugs: Vec<String> = Vec::new();
        let mut blocks = vec![FlyoutBlock::HeroHeader {
            glyph: 0xE93E,
            glyph_color: if live_count > 0 {
                live_color
            } else {
                offline_color
            },
            title: loc::t("WidgetKick"),
            subtitle: Some(status),
            right_value: Some(hero_right),
        }];

        if !configured {
            blocks.push(FlyoutBlock::Note(loc::t("KickUnconfigured")));
        } else if cache.channels.is_empty() {
            blocks.push(FlyoutBlock::Note(if cache.error {
                loc::t("SystemDataUnavailable")
            } else {
                loc::t("AiUsageStatusLoading")
            }));
        } else {
            for channel in cache.live_channels() {
                let row_id = 100 + row_slugs.len() as u32;
                row_slugs.push(channel.slug.clone());
                let mut parts: Vec<String> = Vec::with_capacity(3);
                if !channel.category_name.is_empty() {
                    parts.push(channel.category_name.clone());
                }
                if let Some(followers) = channel.followers {
                    parts.push(loc::t_fmt(
                        "KickFollowers",
                        &[&telemetry::format_kick_count(followers)],
                    ));
                }
                if !channel.title.is_empty() {
                    parts.push(channel.title.clone());
                }
                let subtitle = parts.join(" · ");
                blocks.push(FlyoutBlock::GlyphActionRow {
                    id: row_id,
                    glyph: 0xEA3A,
                    glyph_color: live_color,
                    title: channel.display_name.clone(),
                    subtitle: (!subtitle.is_empty()).then_some(subtitle),
                    badge: Some(telemetry::format_kick_count(channel.viewers)),
                });
            }

            let offline: Vec<&telemetry::KickChannelStatus> = cache.offline_channels().collect();
            if !offline.is_empty() {
                blocks.push(FlyoutBlock::Separator);
                blocks.push(FlyoutBlock::StatRow {
                    label: loc::t("KickOfflineSection"),
                    value: offline.len().to_string(),
                });
                for channel in offline {
                    let row_id = 100 + row_slugs.len() as u32;
                    row_slugs.push(channel.slug.clone());
                    blocks.push(FlyoutBlock::GlyphActionRow {
                        id: row_id,
                        glyph: 0xE7C8,
                        glyph_color: offline_color,
                        title: channel.display_name.clone(),
                        subtitle: None,
                        badge: channel.followers.map(telemetry::format_kick_count),
                    });
                }
            }
        }

        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(1, loc::t("AiUsageRefresh"), false).with_glyph(0xE72C),
            FlyoutButton::new(2, loc::t("Settings"), false).with_glyph(0xE713),
        ]));
        (
            FlyoutSpec {
                atmosphere: Some(SurfaceAtmosphere::KickLive { live_count }),
                title: loc::t("WidgetKick"),
                subtitle: None,
                width_dips: 320.0,
                blocks,
            },
            row_slugs,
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
        let first_wd = telemetry::weekday_of(year, month, 1);
        let leading = telemetry::calendar_leading_blanks(first_day_of_week, first_wd) as i32;
        let prev_m = if month == 1 { 12 } else { month - 1 };
        let prev_y = if month == 1 { year - 1 } else { year };
        let prev_days = telemetry::days_in_month(prev_y, prev_m) as i32;
        let cur_days = telemetry::days_in_month(year, month) as i32;
        let next_m = if month == 12 { 1 } else { month + 1 };
        let next_y = if month == 12 { year + 1 } else { year };
        let d_idx = cell - leading + 1;
        if d_idx < 1 {
            (prev_y, prev_m, (prev_days + d_idx) as u32)
        } else if d_idx > cur_days {
            (next_y, next_m, (d_idx - cur_days) as u32)
        } else {
            (year, month, d_idx as u32)
        }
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
        panel: &reminders::ReminderPanel,
        settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        let book = self.reminders.book();
        let panel_blocks = (view == flyout::CalendarView::Days)
            .then(|| selected.map(|day| panel.blocks(day, book, settings.clock_24_hour, is_dark)))
            .flatten();
        Self::build_calendar_spec(shown.0, shown.1, selected, view, book, panel_blocks)
    }

    pub fn build_calendar_spec(
        shown_y: i32,
        shown_m: u32,
        selected: Option<(i32, u32, u32)>,
        view: flyout::CalendarView,
        book: &reminders::ReminderBook,
        panel: Option<Vec<FlyoutBlock>>,
    ) -> FlyoutSpec {
        let info = telemetry::local_clock_info();
        let today = (info.year, info.month, info.day);
        let first_day = telemetry::first_day_of_week();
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

    pub fn build_stopwatch_spec(&self) -> FlyoutSpec {
        let mut blocks = vec![
            FlyoutBlock::Hero {
                value: format_mm_ss_cs(self.stopwatch_secs, self.stopwatch_cs),
                caption: Some(loc::t("StopwatchQuickAction")),
                centered: true,
                large: true,
                right_meta: None,
            },
            FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(3, loc::t("StopwatchLap"), false).with_glyph(0xE916),
            ]),
        ];
        if self.stopwatch_laps.is_empty() {
            blocks.push(FlyoutBlock::Note(loc::t("StopwatchNoLaps")));
        } else {
            for (i, &(lap_secs, lap_cs)) in self.stopwatch_laps.iter().rev().take(6).enumerate() {
                let num = self.stopwatch_laps.len() - i;
                blocks.push(FlyoutBlock::StatRow {
                    label: format!("{num:02}"),
                    value: format_mm_ss_cs(lap_secs, lap_cs),
                });
            }
        }
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(
                1,
                if self.stopwatch_running {
                    loc::t("TimedWidgetPause")
                } else {
                    loc::t("TimedWidgetStart")
                },
                true,
            )
            .with_glyph(if self.stopwatch_running {
                0xE769
            } else {
                0xE768
            }),
            FlyoutButton::new(2, loc::t("Reset"), false).with_glyph(0xE777),
        ]));
        FlyoutSpec {
            atmosphere: Some(SurfaceAtmosphere::Stopwatch(TimerMood::from_stopwatch(
                self.stopwatch_running,
                self.stopwatch_secs > 0 || self.stopwatch_cs > 0,
            ))),
            title: loc::t("WidgetStopwatch"),
            subtitle: None,
            width_dips: 300.0,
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

    /// Compact Day Progress flyout: current date, elapsed/remaining breakdown, and
    /// Day / Week / Month / Year progress bars.
    pub fn build_day_progress_spec() -> FlyoutSpec {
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
        FlyoutSpec {
            atmosphere: Some(SurfaceAtmosphere::DayProgress(DayArcPhase::from_hour(
                info.hour,
            ))),
            title: loc::t("WidgetDayProgress"),
            subtitle: Some(info.full_date.clone()),
            width_dips: 292.0,
            blocks: vec![
                FlyoutBlock::Hero {
                    value: day_progress_percent_text(detail.day_ratio),
                    caption: Some(info.full_date),
                    centered: false,
                    large: false,
                    right_meta: Some(loc::t_fmt(
                        "DayProgressRemaining",
                        &[&detail.remaining_hours.to_string()],
                    )),
                },
                FlyoutBlock::MetricTiles(vec![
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
                ]),
                FlyoutBlock::Separator,
                FlyoutBlock::ProgressBar {
                    label: loc::t("DayProgressDay"),
                    value_text: day_progress_percent_text(detail.day_ratio),
                    ratio: detail.day_ratio,
                    tone: BarTone::Accent,
                },
                FlyoutBlock::ProgressBar {
                    label: loc::t("DayProgressWeek"),
                    value_text: format!(
                        "{} · {}/7",
                        day_progress_percent_text(detail.week_ratio),
                        detail.week_day_index
                    ),
                    ratio: detail.week_ratio,
                    tone: BarTone::Accent,
                },
                FlyoutBlock::ProgressBar {
                    label: month_name,
                    value_text: format!(
                        "{} · {}/{}",
                        day_progress_percent_text(detail.month_ratio),
                        detail.day_of_month,
                        detail.days_in_month
                    ),
                    ratio: detail.month_ratio,
                    tone: BarTone::Accent,
                },
                FlyoutBlock::ProgressBar {
                    label: loc::t("DayProgressYear"),
                    value_text: format!(
                        "{} · {}/{}",
                        day_progress_percent_text(detail.year_ratio),
                        detail.day_of_year,
                        detail.days_in_year
                    ),
                    ratio: detail.year_ratio,
                    tone: BarTone::Accent,
                },
            ],
        }
    }

    /// Compact Bluetooth Battery flyout: per-device battery bar + icon-kind cycle button
    /// (Auto / Mouse / Headset) persisted in `WirelessBatteryKindOverrides`, plus device
    /// management controls and Windows Bluetooth Settings footer.
    #[allow(clippy::too_many_arguments)]
    pub fn build_bluetooth_battery_spec(
        &self,
        cfg: &DockSettings,
        devices: &[BluetoothBatteryDevice],
        selected: Option<&str>,
        rename_value: String,
        feedback: Option<&str>,
        is_dark: bool,
    ) -> FlyoutSpec {
        let pal = opentaskbar_design::palette(is_dark);
        let low = setting_i64(cfg, "WirelessBatteryLowThreshold", 20) as u32;
        let interval = wireless_poll_secs(cfg);
        let listen_only = setting_bool(cfg, "WirelessBatteryListenOnly", false);
        let loading = self.bt_battery.lock().is_ok_and(|g| g.loading);
        let kind_overrides = telemetry::parse_bluetooth_kind_overrides(
            setting_value(cfg, "WirelessBatteryKindOverrides").as_ref(),
        );
        let alias_for = |d: &BluetoothBatteryDevice| -> String {
            setting_value(cfg, "WirelessDeviceAliases")
                .and_then(|v| {
                    let map = v.as_object()?.clone();
                    map.iter()
                        .find(|(key, _)| key.eq_ignore_ascii_case(&d.id))
                        .or_else(|| map.iter().find(|(key, _)| key.as_str() == d.name))
                        .and_then(|(_, alias)| alias.as_str().map(str::to_owned))
                })
                .unwrap_or_else(|| d.name.clone())
        };

        let mut blocks: Vec<FlyoutBlock> = Vec::new();
        for (i, d) in devices.iter().enumerate() {
            let shown = alias_for(d);
            let stale = !d.is_live()
                || d.sampled_at
                    .is_none_or(|t| t.elapsed().as_secs() > interval * 2);
            let charging = d.charging && !stale;
            let pct_str = format_percent(d.percent);
            let manual_kind = telemetry::lookup_bluetooth_kind_override(d, &kind_overrides);
            let effective_kind = manual_kind.unwrap_or(d.kind);
            let kind_badge = telemetry::bluetooth_kind_override_label(manual_kind);

            let mut detail = if stale {
                loc::t_fmt("WirelessBatteryStale", &[&pct_str])
            } else if charging {
                format!("{} · {}", d.source_label, loc::t("WirelessBatteryCharging"))
            } else {
                d.source_label.clone()
            };
            if let Some(spare) = d.secondary_level {
                let spare_text = loc::t_fmt("WirelessBatterySpareDock", &[&spare.to_string()]);
                detail = format!("{detail} · {spare_text}");
            }

            let is_selected = selected.map_or(i == 0, |id| id == d.id);
            let glyph_color = if is_selected {
                pal.accent
            } else {
                pal.text_secondary
            };

            blocks.push(FlyoutBlock::ProgressBar {
                label: format!("{shown}{}", if charging { " ⚡" } else { "" }),
                value_text: if stale {
                    loc::t_fmt("WirelessBatteryStale", &[&pct_str])
                } else {
                    format!("{pct_str}{}", if charging { " ⚡" } else { "" })
                },
                ratio: (d.percent.min(100) as f32) / 100.0,
                tone: BarTone::Level,
            });
            blocks.push(FlyoutBlock::GlyphActionRow {
                id: 200 + i as u32,
                glyph: effective_kind.fluent_glyph_u16(),
                glyph_color,
                title: shown,
                subtitle: Some(detail),
                badge: Some(kind_badge),
            });
        }
        if blocks.is_empty() {
            blocks.push(FlyoutBlock::Note(loc::t("WirelessBatteryNoDevices")));
        }
        if let Some(note) = feedback {
            blocks.push(FlyoutBlock::Note(note.to_owned()));
        } else if loading {
            blocks.push(FlyoutBlock::Note(loc::t("WirelessBatteryRefresh")));
        }
        blocks.push(FlyoutBlock::Separator);
        // C2 TextInput — device rename (1-64 chars).
        blocks.push(FlyoutBlock::TextInput {
            id: 50,
            label: loc::t("WirelessBatteryRename"),
            value: rename_value,
            numeric: false,
            password: false,
            min: 0.0,
            max: 0.0,
        });
        blocks.push(FlyoutBlock::ToggleGrid(vec![(
            7,
            loc::t("WirelessBatteryListenOnlyLabel"),
            loc::t(if listen_only {
                "WirelessBatteryListenOnlyOn"
            } else {
                "WirelessBatteryListenOnlyOff"
            }),
            listen_only,
        )]));
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(1, loc::t("WirelessBatteryRefresh"), false).with_glyph(0xE72C),
            FlyoutButton::new(2, loc::t("WirelessBatteryHideDevice"), false),
            FlyoutButton::new(3, loc::t("WirelessBatteryRestoreIgnored"), false),
        ]));
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(
                4,
                format!("{} ({interval}s)", loc::t("WirelessBatteryIntervalButton")),
                false,
            ),
            FlyoutButton::new(
                5,
                format!(
                    "{} ({})",
                    loc::t("WirelessBatteryThresholdButton"),
                    format_percent(low)
                ),
                false,
            ),
        ]));
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(6, loc::t("WirelessBatteryCopyDiagnostics"), false),
            FlyoutButton::new(8, loc::t("QuickBluetoothSettings"), true).with_glyph(0xE702),
        ]));
        let bt_percents: Vec<u32> = devices
            .iter()
            .filter(|d| d.is_live())
            .map(|d| d.percent)
            .collect();
        FlyoutSpec {
            atmosphere: Some(SurfaceAtmosphere::Bluetooth(BluetoothMood::from_percents(
                &bt_percents,
            ))),
            title: loc::t("BluetoothBattery"),
            subtitle: Some(loc::t_fmt(
                "WirelessBatterySubtitle",
                &[&interval.to_string(), &low.to_string()],
            )),
            width_dips: 312.0,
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

        let mut blocks = vec![FlyoutBlock::HeroHeader {
            glyph: kind.glyph(),
            glyph_color: accent,
            title: workspace,
            subtitle: Some(format!("{status} · {period}")),
            right_value: None,
        }];
        if let Some(total) = snap.primary_count {
            let trend_text = snap.trend_pct.and_then(telemetry::format_trend_pct);
            blocks.push(FlyoutBlock::Hero {
                value: telemetry::format_exact_count(total),
                caption: Some(format!("{metric} · {period}")),
                centered: false,
                large: true,
                right_meta: trend_text.clone(),
            });

            // Structured 2-column tiles: the period's primary metric, the trend against
            // the previous period, plus the daily average and peak day when present.
            let mut tiles = vec![
                (metric.clone(), telemetry::format_exact_count(total)),
                (
                    loc::t("AnalyticsTrend"),
                    trend_text.unwrap_or_else(|| "—".to_owned()),
                ),
            ];
            if meta.id == "dev_plausible" {
                // Plausible reports pageviews beside visitors, each with its own trend.
                let pageviews = match snap.secondary_count {
                    Some(pageviews) => {
                        let base = telemetry::format_exact_count(pageviews);
                        match snap
                            .secondary_trend_pct
                            .and_then(telemetry::format_trend_pct)
                        {
                            Some(trend) => format!("{base} ({trend})"),
                            None => base,
                        }
                    }
                    None => "—".to_owned(),
                };
                tiles.insert(1, (loc::t("AnalyticsPageviews"), pageviews));
            }
            if !snap.daily.is_empty() {
                let sum: u64 = snap.daily.iter().map(|p| p.count).sum();
                let average = sum / snap.daily.len() as u64;
                tiles.push((
                    loc::t("AnalyticsDailyAverage"),
                    telemetry::format_exact_count(average),
                ));
                if tiles.len() < 4
                    && let Some(peak) = snap.daily.iter().max_by_key(|point| point.count)
                {
                    tiles.push((
                        loc::t("AnalyticsPeakDay"),
                        format!(
                            "{} · {}",
                            peak.date,
                            telemetry::format_exact_count(peak.count)
                        ),
                    ));
                }
            }
            blocks.push(FlyoutBlock::MetricTiles(tiles));

            if !snap.daily.is_empty() {
                blocks.push(FlyoutBlock::Separator);
                let max_val = snap.daily.iter().map(|p| p.count).max().unwrap_or(1).max(1) as f32;
                let samples: Vec<f32> = snap
                    .daily
                    .iter()
                    .map(|p| (p.count as f32 / max_val).clamp(0.0, 1.0))
                    .collect();
                blocks.push(FlyoutBlock::Chart {
                    label: loc::t("AnalyticsDailyBreakdown"),
                    series: vec![(metric, samples)],
                    accent,
                });
                for point in snap.daily.iter().rev().take(7) {
                    blocks.push(FlyoutBlock::StatRow {
                        label: point.date.clone(),
                        value: telemetry::format_exact_count(point.count),
                    });
                }
            }
        }

        if !configured {
            let msg = if !telemetry::analytics_has_api_key(meta.id) {
                loc::t("AnalyticsConfigureHint")
            } else {
                loc::t("AnalyticsSiteMissing")
            };
            blocks.push(FlyoutBlock::Note(msg));
        } else if snap.loading && snap.primary_count.is_none() {
            blocks.push(FlyoutBlock::Note(loc::t("AiUsageStatusLoading")));
        } else if let Some(err) = snap.error {
            blocks.push(FlyoutBlock::Note(loc::t(err.status_key())));
        }

        blocks.push(FlyoutBlock::Separator);
        if configured {
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(1, loc::t("AiUsageRefresh"), true).with_glyph(0xE72C),
                FlyoutButton::new(2, loc::t("AiUsageOpenDashboard"), false).with_glyph(0xE8A7),
            ]));
        } else {
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(3, loc::t("Settings"), true).with_glyph(0xE713),
                FlyoutButton::new(2, loc::t("AiUsageOpenDashboard"), false).with_glyph(0xE8A7),
            ]));
        }

        FlyoutSpec {
            atmosphere,
            // The branded HeroHeader row carries the identity, like the Weather flyout.
            title: String::new(),
            subtitle: None,
            width_dips: 318.0,
            blocks,
        }
    }

    pub fn worldclock_flyout_spec(
        times: &[telemetry::WorldCityTime],
        active_id: &str,
        clock_24_hour: bool,
        is_dark: bool,
    ) -> FlyoutSpec {
        let day_col = if is_dark {
            (0xfb, 0xbf, 0x24)
        } else {
            (0xb4, 0x53, 0x09)
        };
        let night_col = if is_dark {
            (0x81, 0x8c, 0xf8)
        } else {
            (0x43, 0x38, 0xca)
        };
        let active = times
            .iter()
            .find(|t| t.city.id.eq_ignore_ascii_case(active_id))
            .or_else(|| times.first());
        let atmosphere = active.map(|a| SurfaceAtmosphere::WorldClock {
            active_is_night: a.is_night,
            hour_bucket: a.hour,
        });
        let mut blocks = Vec::new();
        if let Some(pinned) = active {
            let subtitle = format!(
                "{} · {} · {}",
                pinned.short_date(),
                pinned.relative_day.localized(),
                pinned.utc_offset_label()
            );
            blocks.push(FlyoutBlock::HeroHeader {
                glyph: if pinned.is_night { 0xE708 } else { 0xE706 },
                glyph_color: if pinned.is_night { night_col } else { day_col },
                title: pinned.city.name.to_owned(),
                subtitle: Some(subtitle),
                right_value: Some(pinned.formatted_time(clock_24_hour)),
            });
            blocks.push(FlyoutBlock::Separator);
        }
        for (idx, item) in times.iter().enumerate() {
            let is_active = active.is_some_and(|a| a.city.id == item.city.id);
            let title = if is_active {
                format!("{} · {}", item.city.name, item.city.code)
            } else {
                item.city.name.to_owned()
            };
            let subtitle = format!(
                "{} · {}",
                item.utc_offset_label(),
                item.relative_day.localized()
            );
            blocks.push(FlyoutBlock::GlyphActionRow {
                id: 100 + idx as u32,
                glyph: if item.is_night { 0xE708 } else { 0xE706 },
                glyph_color: if item.is_night { night_col } else { day_col },
                title,
                subtitle: Some(subtitle),
                badge: Some(item.formatted_time(clock_24_hour)),
            });
        }
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(1, loc::t("Settings"), false).with_glyph(0xE713),
        ]));
        FlyoutSpec {
            atmosphere,
            title: String::new(),
            subtitle: None,
            width_dips: 318.0,
            blocks,
        }
    }

    /// Multi-monitor Brightness flyout (`320` DIP): Link-all + Refresh header, per-monitor
    /// `BrightnessSlider` cards (up to 16), and Display Settings footer. Returns both the
    /// rendered spec and the corresponding monitor ID order for race-free slider dispatch.
    pub fn build_brightness_spec(
        &self,
        settings: &DockSettings,
        _is_dark: bool,
    ) -> (FlyoutSpec, Vec<String>) {
        let snap = self.brightness.snapshot();
        let unison = settings.brightness_unison();
        let supported_count = snap.monitors.iter().filter(|m| m.is_supported()).count();
        let mut blocks = Vec::new();
        let mut monitor_ids = Vec::new();

        if supported_count >= 2 {
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(1, loc::t("BrightnessLinkAll"), unison),
                FlyoutButton::new(2, loc::t("AiUsageRefresh"), false).with_glyph(0xE72C),
            ]));
        } else {
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(2, loc::t("AiUsageRefresh"), false).with_glyph(0xE72C),
            ]));
        }

        if !snap.initialized && snap.loading {
            blocks.push(FlyoutBlock::Note(loc::t("BrightnessDetecting")));
        } else if snap.monitors.is_empty() {
            blocks.push(FlyoutBlock::Note(loc::t("BrightnessNoMonitors")));
        } else {
            let show_primary_badge = snap.monitors.len() > 1;
            for (idx, mon) in snap.monitors.iter().take(16).enumerate() {
                monitor_ids.push(mon.id.clone());
                let supported = mon.is_supported();
                blocks.push(FlyoutBlock::BrightnessSlider {
                    slider_id: 100 + idx as u32,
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

        blocks.push(FlyoutBlock::Separator);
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
        (
            FlyoutSpec {
                atmosphere: Some(SurfaceAtmosphere::Brightness(brightness_mood)),
                title: loc::t("WidgetBrightness"),
                subtitle: None,
                width_dips: 320.0,
                blocks,
            },
            monitor_ids,
        )
    }

    pub fn build_worldclock_spec(
        &self,
        id: &str,
        settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        let times = telemetry::live_tracked_city_times(settings);
        // A per-city chip opens the flyout on its own city; the plain chip
        // follows the promoted (active) city, as before.
        let active = crate::island_productivity::split_instance(id)
            .1
            .and_then(telemetry::find_world_city)
            .unwrap_or_else(|| self.worldclock_active_city(settings));
        Self::worldclock_flyout_spec(&times, active.id, settings.clock_24_hour, is_dark)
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
                "quicksettings"
                    | "bluetoothbattery"
                    | "media"
                    | "awake"
                    | "clipboardhistory"
                    | "brightness"
                    | "netspeed"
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
}

/// CPU temperature at which its bar turns amber, then red. Desktop processors
/// run up to about 95 °C by design, so the warning starts well below that.
#[cfg(test)]
const CPU_TEMPERATURE_WARNING_C: u32 = 80;
#[cfg(test)]
const CPU_TEMPERATURE_CRITICAL_C: u32 = 90;

#[cfg(test)]
fn cpu_temperature_tone(celsius: u32) -> BarTone {
    if celsius >= CPU_TEMPERATURE_CRITICAL_C {
        BarTone::Usage
    } else if celsius >= CPU_TEMPERATURE_WARNING_C {
        BarTone::Accent
    } else {
        BarTone::Level
    }
}

#[cfg(test)]
mod cpu_temperature_tests {
    use super::*;

    #[test]
    fn the_cpu_temperature_bar_warns_at_80_and_alarms_at_90() {
        assert_eq!(cpu_temperature_tone(45), BarTone::Level);
        assert_eq!(cpu_temperature_tone(79), BarTone::Level);
        assert_eq!(cpu_temperature_tone(80), BarTone::Accent);
        assert_eq!(cpu_temperature_tone(89), BarTone::Accent);
        assert_eq!(cpu_temperature_tone(90), BarTone::Usage);
    }
}
