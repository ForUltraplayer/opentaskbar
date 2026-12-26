#![allow(clippy::map_unwrap_or)]
use super::calendar::CalendarPage;
use crate::*;
use opentaskbar_core::i18n::StrTranslationExt as _;
use opentaskbar_core::l10n_format;
use opentaskbar_ui::atmosphere::{DayArcPhase, SkyTime, SurfaceAtmosphere};
use opentaskbar_ui::flyout::{
    FlyoutButton, GalleryBadge, GalleryInk, GalleryItem, GalleryQuote, GallerySelect,
    GallerySurface, GalleryText,
};
use opentaskbar_widgets::telemetry::TrafficWindow;
use std::borrow::Cow;

/// Shared refresh button for flyout detail specs (row id 1).
fn refresh_button() -> FlyoutButton {
    FlyoutButton::new(1, loc::t(loc::Key::AiUsageRefresh), false).with_glyph(0xE72C)
}

/// One gallery element followed by `gap` DIPs of spacing.
pub(crate) fn gallery(item: GalleryItem, gap: f32) -> FlyoutBlock {
    FlyoutBlock::Gallery { item, gap }
}

pub(crate) fn gallery_spec(surface: GallerySurface, width_dips: f32) -> FlyoutSpec {
    FlyoutSpec {
        atmosphere: None,
        title: Cow::Borrowed(""),
        subtitle: None,
        width_dips,
        blocks: vec![gallery(GalleryItem::Surface(surface), 0.0)],
    }
}

pub(crate) const ANALYTICS_SELECT_ID: u32 = 30;
const ANALYTICS_OPTION_ID_BASE: u32 = 31;
const ANALYTICS_BAR_ID_BASE: u32 = 200;

/// Selector state of an open analytics flyout.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct AnalyticsFlyoutView {
    pub(crate) period: telemetry::AnalyticsPeriod,
    pub(crate) menu_open: bool,
}

impl AnalyticsFlyoutView {
    /// Applies a selector or bar click; returns `false` for unrelated ids.
    pub(crate) fn click(&mut self, id: u32) -> bool {
        if id == ANALYTICS_SELECT_ID {
            self.menu_open = !self.menu_open;
            return true;
        }
        if let Some(period) = id
            .checked_sub(ANALYTICS_OPTION_ID_BASE)
            .and_then(|index| telemetry::AnalyticsPeriod::ALL.get(index as usize))
        {
            self.period = *period;
            self.menu_open = false;
            return true;
        }
        id >= ANALYTICS_BAR_ID_BASE
    }
}

fn analytics_date_label(raw: &str) -> String {
    let date = raw.split(['T', ' ']).next().unwrap_or(raw);
    let parts: Vec<u32> = date.split('-').filter_map(|p| p.parse().ok()).collect();
    match parts.as_slice() {
        [.., month, day] if (1..=12).contains(month) && (1..=31).contains(day) => {
            telemetry::format_month_day(loc::language(), *month, *day, true)
        }
        _ => raw.to_owned(),
    }
}

/// Symbolic accent tones every flyout builder shares, resolved from the active
/// palette so theme packs, editor overrides and the Windows accent reach them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GalleryTones {
    /// Interaction/selection accent for primary buttons and active controls.
    pub accent: Rgb,
    /// Decorative and chart-series blue; never use it for interaction states.
    pub blue: Rgb,
    pub mint: Rgb,
    pub amber: Rgb,
    pub red: Rgb,
}

fn relative_luma(rgb: Rgb) -> f32 {
    (0.2126 * f32::from(rgb.0) + 0.7152 * f32::from(rgb.1) + 0.0722 * f32::from(rgb.2)) / 255.0
}

/// Keeps decorative/chart blue readable on light and dark flyout cards when a theme pack or
/// Windows accent color overrides `WidgetBlue` / `AccentBrush` with a low-contrast shade.
fn resolve_readable_widget_blue(widget_blue: Rgb, is_dark: bool) -> Rgb {
    if !is_dark && relative_luma(widget_blue) > 0.55 {
        opentaskbar_design::LIGHT.widget_blue
    } else if is_dark && relative_luma(widget_blue) < 0.25 {
        opentaskbar_design::DARK.widget_blue
    } else {
        widget_blue
    }
}

pub(crate) fn gallery_tones(is_dark: bool) -> GalleryTones {
    let pal = opentaskbar_design::active_palette(is_dark);
    GalleryTones {
        accent: pal.accent,
        blue: resolve_readable_widget_blue(pal.widget_blue, is_dark),
        mint: pal.success,
        amber: pal.warning,
        red: pal.danger_fg,
    }
}

fn trend_ink(tones: GalleryTones, has_change: bool, positive: bool) -> GalleryInk {
    match (has_change, positive) {
        (false, _) => GalleryInk::Sub,
        (true, true) => GalleryInk::Tint(tones.mint),
        (true, false) => GalleryInk::Tint(tones.red),
    }
}

fn quote_line(
    tones: GalleryTones,
    value: Option<&String>,
    change: Option<&String>,
    positive: bool,
) -> GalleryItem {
    GalleryItem::Spread {
        left: GalleryText::new(
            value.cloned().unwrap_or_else(|| "–".to_owned()),
            29.68,
            true,
            GalleryInk::Text,
        ),
        right: change.as_ref().map(|text| {
            GalleryText::new(
                text.to_owned(),
                14.0,
                true,
                trend_ink(tones, true, positive),
            )
        }),
        height: 35.0,
    }
}

fn chart_color(tones: GalleryTones, has_change: bool, positive: bool) -> (u8, u8, u8) {
    if has_change && !positive {
        tones.red
    } else {
        tones.mint
    }
}

fn push_history(spec: &mut FlyoutSpec, points: &[Option<f32>], color: Rgb, gap: f32) {
    let values: Vec<_> = points
        .iter()
        .flatten()
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    if values.len() >= 2 {
        spec.blocks
            .push(gallery(GalleryItem::Area { values, color }, gap));
    }
}

/// One normalized live/offline channel row for the streaming flyouts.
struct StreamFlyoutChannel {
    login: String,
    display_name: String,
    category: String,
    is_live: bool,
    followers: Option<u64>,
    title: String,
    viewers: Option<u64>,
}

/// Shared Twitch/Kick flyout builder. Live rows are followed by offline rows,
/// mapped to unified action row IDs `100..` alongside the exact login snapshot,
/// avoiding TOCTOU mismatches if a poll completes while the flyout is open.
#[allow(clippy::too_many_arguments)]
fn stream_flyout_with_logins<FC, FL>(
    empty_status: Option<loc::Key>,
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
) -> (FlyoutSpec, Vec<String>)
where
    FC: Fn(u64) -> String,
    FL: Fn(u64) -> String,
{
    let mut row_logins = Vec::new();
    let status = if let Some(key) = empty_status {
        loc::t(key).to_owned()
    } else if live_count > 0 {
        loc::t(live_now_key.arg(&live_count.to_string()))
    } else {
        loc::t(all_offline_key).to_owned()
    };
    let right_value = match primary {
        _ if empty_status.is_some() => None,
        Some(channel) if channel.is_live => channel.viewers.map(&format_count),
        Some(channel) => channel.followers.map(&format_count),
        None => Some(live_count.to_string()),
    };
    let mut blocks = vec![FlyoutBlock::HeroHeader {
        glyph: 0xE93E,
        glyph_color: hero_color,
        title: loc::t(title_key.cow()),
        subtitle: Some(status),
        right_value,
    }];
    if empty_status.is_none() {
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
                badge: channel.viewers.map(&format_count),
            });
        }
        if !offline.is_empty() {
            blocks.push(FlyoutBlock::Separator);
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t(offline_section_key.cow()),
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
        FlyoutButton::new(2, loc::t(loc::Key::Settings), false).with_glyph(0xE713),
    ]));
    (
        FlyoutSpec {
            atmosphere: None,
            title: Cow::Borrowed(""),
            subtitle: None,
            width_dips: if live.is_empty() { 320.0 } else { 416.0 },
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
        use opentaskbar_core::settings::StockMarketPeriod;
        let tones = gallery_tones(is_dark);
        let mut spec = gallery_spec(GallerySurface::Neutral, 380.0);
        let has_change = display.change.is_some();
        spec.blocks.push(gallery(
            GalleryItem::Market {
                badge: Some(GalleryBadge::Glyph {
                    glyph: 0xe9d2,
                    tone: chart_color(tones, has_change, display.change_positive),
                }),
                title: display.symbol.clone(),
                title_size: 14.0,
                subtitle: display.exchange.clone(),
                right: GalleryText::new(
                    display.price.clone().unwrap_or_else(|| "–".to_owned()),
                    21.0,
                    true,
                    GalleryInk::Text,
                ),
            },
            16.0,
        ));
        let periods = [
            ("StockPeriodShortDay", StockMarketPeriod::Day),
            ("StockPeriodShortWeek", StockMarketPeriod::Week),
            ("StockPeriodShortMonth", StockMarketPeriod::Month),
            ("StockPeriodShortYear", StockMarketPeriod::Year),
        ];
        spec.blocks.push(FlyoutBlock::SegmentedTabs {
            items: periods
                .iter()
                .enumerate()
                .map(|(index, (key, period))| {
                    (
                        10 + index as u32,
                        loc::t(key).to_owned(),
                        display.period == *period,
                    )
                })
                .collect(),
            disabled: false,
        });
        let period_heading = loc::t(match display.period {
            StockMarketPeriod::Day => "StockPeriodToday",
            StockMarketPeriod::Week => "StockPeriodPastWeek",
            StockMarketPeriod::Month => "StockPeriodPastMonth",
            StockMarketPeriod::Year => "StockPeriodPastYear",
        });
        spec.blocks.push(gallery(
            GalleryItem::Spread {
                left: GalleryText::new(period_heading, 14.0, false, GalleryInk::Text),
                right: display.change.as_ref().map(|change| {
                    GalleryText::new(
                        change.clone(),
                        14.0,
                        true,
                        trend_ink(tones, true, display.change_positive),
                    )
                }),
                height: 20.3,
            },
            14.0,
        ));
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
        let state_follows = display.price.is_none() || display.stale;
        let chart_gap = if state_follows { 16.0 } else { 0.0 };
        if show_candles && !candles.is_empty() {
            spec.blocks.push(FlyoutBlock::CandlestickChart {
                label: display.symbol.clone(),
                candles,
            });
        } else if candles.len() >= 2 {
            spec.blocks.push(gallery(
                GalleryItem::Area {
                    values: candles.iter().map(|(_, _, _, close)| *close).collect(),
                    color: chart_color(tones, has_change, display.change_positive),
                },
                chart_gap,
            ));
        }
        if display.price.is_none() {
            let kind = match display.status_key {
                "StockMarketNotConfigured" => flyout::FlyoutStateKind::Unconfigured,
                "CryptoLoading" => flyout::FlyoutStateKind::Loading,
                "StockMarketNoData" => flyout::FlyoutStateKind::Empty,
                _ => flyout::FlyoutStateKind::Error,
            };
            let (action_id, action_label) = match kind {
                flyout::FlyoutStateKind::Unconfigured => {
                    (Some(2), Some(loc::t(loc::Key::Settings).to_owned()))
                }
                flyout::FlyoutStateKind::Error => {
                    (Some(1), Some(loc::t(loc::Key::FlyoutRetry).to_owned()))
                }
                _ => (None, None),
            };
            spec.blocks.push(FlyoutBlock::StateBanner {
                kind,
                title: loc::t(display.status_key.cow()),
                detail: None,
                action_id,
                action_label,
            });
        } else if display.stale {
            spec.blocks.push(FlyoutBlock::StateBanner {
                kind: flyout::FlyoutStateKind::Stale,
                title: Cow::Borrowed(loc::t(loc::Key::FlyoutDelayedData)),
                detail: display
                    .freshness
                    .clone()
                    .or_else(|| Some(loc::t(display.status_key).to_owned())),
                action_id: Some(1),
                action_label: Some(loc::t(loc::Key::FlyoutRetry).to_owned()),
            });
        }
        spec
    }

    pub fn crypto_spec(display: &CryptoDisplay, is_dark: bool) -> FlyoutSpec {
        Self::crypto_spec_with_period(display, is_dark, 24)
    }

    pub fn crypto_spec_with_period(
        display: &CryptoDisplay,
        is_dark: bool,
        _period_hours: u32,
    ) -> FlyoutSpec {
        let tones = gallery_tones(is_dark);
        let mut spec = gallery_spec(GallerySurface::Neutral, 344.0);
        let badge = match display.symbol.as_str() {
            "BTC" => GalleryBadge::Coin {
                symbol: "\u{20bf}".to_owned(),
                fill: (0xe7, 0x98, 0x36),
                ink: (0x23, 0x1b, 0x10),
            },
            symbol => {
                let rgb = crypto_monogram_color_rgb(symbol);
                GalleryBadge::Coin {
                    symbol: if symbol == "ETH" {
                        "\u{39e}".to_owned()
                    } else {
                        symbol.chars().take(1).collect()
                    },
                    fill: (
                        ((rgb >> 16) & 0xFF) as u8,
                        ((rgb >> 8) & 0xFF) as u8,
                        (rgb & 0xFF) as u8,
                    ),
                    ink: (0x23, 0x1b, 0x10),
                }
            }
        };
        let asset_name = crypto_asset_name(&display.symbol);
        spec.blocks.push(gallery(
            GalleryItem::Market {
                badge: Some(badge),
                title: asset_name.clone(),
                title_size: 15.68,
                subtitle: display.pair.clone(),
                right: GalleryText::new(display.period_label.clone(), 12.6, false, GalleryInk::Sub),
            },
            16.0,
        ));
        spec.blocks.push(gallery(
            quote_line(
                tones,
                display.price.as_ref(),
                display.change.as_ref(),
                display.change_positive,
            ),
            16.0,
        ));
        let state_follows = display.price.is_none() || display.stale;
        let quotes: Vec<GalleryQuote> = display
            .watchlist
            .iter()
            .map(|asset| {
                let change = asset.change.clone().unwrap_or_default();
                GalleryQuote {
                    name: crypto_asset_name(&asset.symbol),
                    symbol: asset.symbol.clone(),
                    price: asset.price.clone().unwrap_or_else(|| "–".to_owned()),
                    change_ink: trend_ink(
                        tones,
                        !change.is_empty(),
                        !change.starts_with(['-', '\u{2212}']) && !change.contains('\u{2212}'),
                    ),
                    change,
                }
            })
            .collect();
        push_history(
            &mut spec,
            &display.history,
            chart_color(tones, display.change.is_some(), display.change_positive),
            if quotes.is_empty() && !state_follows {
                0.0
            } else {
                16.0
            },
        );
        if !quotes.is_empty() {
            spec.blocks.push(gallery(
                GalleryItem::Quotes(quotes),
                if state_follows { 16.0 } else { 0.0 },
            ));
        }
        if display.price.is_none() {
            let kind = if display.status_key == "CryptoLoading" {
                flyout::FlyoutStateKind::Loading
            } else {
                flyout::FlyoutStateKind::Error
            };
            spec.blocks.push(FlyoutBlock::StateBanner {
                kind,
                title: loc::t(display.status_key.cow()),
                detail: None,
                action_id: (kind == flyout::FlyoutStateKind::Error)
                    .then_some(CRYPTO_ACTION_REFRESH),
                action_label: (kind == flyout::FlyoutStateKind::Error)
                    .then(|| loc::t(loc::Key::FlyoutRetry).to_owned()),
            });
        } else if display.stale {
            spec.blocks.push(FlyoutBlock::StateBanner {
                kind: flyout::FlyoutStateKind::Stale,
                title: Cow::Borrowed(loc::t(loc::Key::FlyoutDelayedData)),
                detail: display
                    .as_of
                    .clone()
                    .or_else(|| Some(loc::t(display.status_key).to_owned())),
                action_id: Some(CRYPTO_ACTION_REFRESH),
                action_label: Some(loc::t(loc::Key::FlyoutRetry).to_owned()),
            });
        }
        spec
    }

    pub fn currency_spec(display: &CurrencyDisplay, is_dark: bool) -> FlyoutSpec {
        Self::currency_spec_with_converter(display, is_dark, "1")
    }

    pub fn currency_spec_with_converter(
        display: &CurrencyDisplay,
        is_dark: bool,
        amount_text: &str,
    ) -> FlyoutSpec {
        let tones = gallery_tones(is_dark);
        let mut spec = gallery_spec(GallerySurface::Neutral, 356.0);
        spec.blocks.push(gallery(
            GalleryItem::Spread {
                left: GalleryText::new(display.pair.clone(), 21.0, true, GalleryInk::Text),
                right: display
                    .published_on
                    .clone()
                    .map(|date| GalleryText::new(date, 12.6, false, GalleryInk::Sub)),
                height: 30.4,
            },
            16.0,
        ));
        spec.blocks.push(gallery(
            quote_line(
                tones,
                display.rate.as_ref(),
                display.change.as_ref(),
                display.change_positive,
            ),
            16.0,
        ));
        push_history(
            &mut spec,
            &display.history,
            chart_color(tones, display.change.is_some(), display.change_positive),
            16.0,
        );
        if display.low_30d.is_some() || display.high_30d.is_some() {
            spec.blocks.push(gallery(
                GalleryItem::Range {
                    low_label: loc::t(loc::Key::FinanceLow).to_owned(),
                    low: display.low_30d.clone().unwrap_or_else(|| "–".to_owned()),
                    high_label: loc::t(loc::Key::FinanceHigh).to_owned(),
                    high: display.high_30d.clone().unwrap_or_else(|| "–".to_owned()),
                },
                16.0,
            ));
        }
        let state_follows = display.rate.is_none() || display.stale;
        spec.blocks.push(gallery(
            GalleryItem::Converter {
                id: CURRENCY_INPUT_AMOUNT,
                value: amount_text.to_owned(),
                unit: display.base.clone(),
                output: format_converted_currency(amount_text, display.rate_value, &display.quote),
            },
            if state_follows { 16.0 } else { 0.0 },
        ));
        if display.rate.is_none() {
            let kind = if display.status_key == "CurrencyLoading" {
                flyout::FlyoutStateKind::Loading
            } else {
                flyout::FlyoutStateKind::Error
            };
            spec.blocks.push(FlyoutBlock::StateBanner {
                kind,
                title: loc::t(display.status_key.cow()),
                detail: None,
                action_id: (kind == flyout::FlyoutStateKind::Error)
                    .then_some(CURRENCY_ACTION_REFRESH),
                action_label: (kind == flyout::FlyoutStateKind::Error)
                    .then(|| loc::t(loc::Key::FlyoutRetry).to_owned()),
            });
        } else if display.stale {
            spec.blocks.push(FlyoutBlock::StateBanner {
                kind: flyout::FlyoutStateKind::Stale,
                title: Cow::Borrowed(loc::t(loc::Key::FlyoutDelayedData)),
                detail: display
                    .published_on
                    .clone()
                    .or_else(|| Some(loc::t(display.status_key).to_owned())),
                action_id: Some(CURRENCY_ACTION_REFRESH),
                action_label: Some(loc::t(loc::Key::FlyoutRetry).to_owned()),
            });
        }
        spec
    }

    pub fn weather_spec(
        snap: &telemetry::WeatherCache,
        settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        let dash_or = |s: &str| {
            if s.is_empty() {
                "–".to_owned()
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
        let is_clear_night = !snap.temp_c.is_empty()
            && SurfaceAtmosphere::Weather(
                snap.kind,
                SkyTime::from_minutes(telemetry::local_minutes_of_day()),
            )
            .is_clear_night();
        let mut spec = gallery_spec(GallerySurface::Weather, 328.0);
        let tones = gallery_tones(is_dark);
        spec.atmosphere = None;
        let has_city = !city.trim().is_empty();
        let (location, caption) = if !has_city {
            (loc::t(loc::Key::WidgetWeather).to_owned(), None)
        } else {
            (city, Some(loc::t(loc::Key::WidgetWeather).to_owned()))
        };
        spec.blocks.push(gallery(
            GalleryItem::Head {
                glyph: 0xe81d,
                tone: tones.blue,
                title: location,
                right: caption,
                select: None,
            },
            16.0,
        ));
        if snap.temp_c.is_empty() {
            let (kind, title, action_id, action_label) = if snap.loading {
                (
                    flyout::FlyoutStateKind::Loading,
                    loc::Key::WeatherLoading,
                    None,
                    None,
                )
            } else if !has_city && !snap.fetch_failed {
                (
                    flyout::FlyoutStateKind::Unconfigured,
                    loc::Key::PrayerChooseCity,
                    Some(2),
                    Some(loc::t(loc::Key::Settings).to_owned()),
                )
            } else {
                (
                    flyout::FlyoutStateKind::Error,
                    loc::Key::WeatherUnavailable,
                    Some(1),
                    Some(loc::t(loc::Key::FlyoutRetry).to_owned()),
                )
            };
            spec.blocks.push(FlyoutBlock::StateBanner {
                kind,
                title: Cow::Borrowed(loc::t(title)),
                detail: None,
                action_id,
                action_label,
            });
            return spec;
        }
        spec.blocks.push(gallery(
            GalleryItem::WeatherNow {
                glyph: weather_icon_glyph_at(snap.kind, is_clear_night),
                temp,
                condition: if snap.condition.is_empty() {
                    loc::t(loc::Key::WidgetWeather).to_owned()
                } else {
                    snap.condition.clone()
                },
                feels: if snap.feels_like.is_empty() {
                    String::new()
                } else {
                    format!("{} {feels}", loc::t(loc::Key::FeelsLikeLabel))
                },
            },
            16.0,
        ));
        let days: Vec<(u16, String, String)> = snap
            .forecast_days
            .iter()
            .take(3)
            .enumerate()
            .map(|(i, (day, _condition, high_low))| {
                let kind = snap
                    .forecast_kinds
                    .get(i)
                    .copied()
                    .unwrap_or(WeatherKind::Cloudy);
                let range = if let Some((Some(hi), Some(lo))) =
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
                (weather_icon_glyph(kind), day.clone(), range)
            })
            .collect();
        let state_follows = snap.fetch_failed;
        let tail = if state_follows { 16.0 } else { 0.0 };
        spec.blocks.push(gallery(
            GalleryItem::WeatherStats(vec![
                (
                    loc::t(loc::Key::WeatherToday).to_owned(),
                    dash_or(&today_range),
                ),
                (
                    loc::t(loc::Key::WeatherHumidity).to_owned(),
                    dash_or(&snap.humidity),
                ),
                (loc::t(loc::Key::WeatherWind).to_owned(), dash_or(&wind)),
            ]),
            if days.is_empty() { tail } else { 8.0 },
        ));
        if !days.is_empty() {
            // The day list sits 8 DIP into the surrounding spacing on both sides.
            spec.blocks.push(gallery(
                GalleryItem::WeatherDays(days),
                if state_follows { 8.0 } else { -8.0 },
            ));
        }
        if snap.fetch_failed {
            spec.blocks.push(FlyoutBlock::StateBanner {
                kind: flyout::FlyoutStateKind::Stale,
                title: Cow::Borrowed(loc::t(loc::Key::FlyoutDelayedData)),
                detail: None,
                action_id: Some(1),
                action_label: Some(loc::t(loc::Key::FlyoutRetry).to_owned()),
            });
        }
        spec
    }

    /// Public entry point used by Preview Studio to render the Prayer flyout
    /// against an isolated fixture runtime.
    pub fn prayer_flyout_spec(&self, settings: &DockSettings, is_dark: bool) -> FlyoutSpec {
        self.prayer_flyout_for("prayer", settings, is_dark)
    }

    pub(crate) fn prayer_flyout_for(
        &self,
        id: &str,
        settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        let accent = gallery_tones(is_dark).accent;
        let mut blocks = vec![FlyoutBlock::HeaderBar {
            glyph: 0xE708,
            glyph_color: accent,
            title: Cow::Owned(widget_name("prayer")),
            right_text: None,
            right_text_color: None,
            action_id: None,
            action_glyph: None,
        }];
        let mut has_times = false;
        let city = self
            .prayer_chip_location(id, settings)
            .map(|(_, city)| city)
            .unwrap_or_default();
        if let Some(cache) = self.prayer_cache_for(id, settings)
            && let Some(moment) = self.prayer_moment_for(id, settings)
        {
            has_times = true;
            let day = &cache.days[moment.next_day_index];
            let format = |period| {
                let (utc, offset) = day.event(period);
                telemetry::format_prayer_time(utc, offset, settings.clock_24_hour)
            };
            let date_label = parse_iso_month_day(&day.d).unwrap_or_else(|| day.d.clone());
            blocks.push(FlyoutBlock::PrayerHero {
                next_name: moment.next.localized(),
                next_time: format(moment.next),
                remaining: telemetry::prayer_remaining_text(settings, moment.remaining_min),
                city: city.clone(),
                date_label,
                accent,
            });
            let next_idx = telemetry::PrayerPeriod::ALL
                .iter()
                .position(|&p| p == moment.next)
                .unwrap_or(0);
            let items = telemetry::PrayerPeriod::ALL
                .iter()
                .enumerate()
                .map(|(i, &period)| {
                    (
                        period.localized(),
                        format(period),
                        period == moment.next,
                        i < next_idx,
                    )
                })
                .collect();
            blocks.push(FlyoutBlock::PrayerGrid { items, accent });
        }
        if self.prayer_chip_location(id, settings).is_some() {
            let status = if self.prayer_fetching_for(id, settings) && !has_times {
                Some("PrayerStatusFetching")
            } else if self.prayer_error_status_key_for(id, settings).is_some() && has_times {
                Some("PrayerStatusCached")
            } else if !has_times {
                Some("PrayerUnavailable")
            } else if self.prayer_in_cooldown_for(id, settings) && !has_times {
                Some("PrayerStatusCooldown")
            } else {
                None
            };
            if let Some(key) = status {
                blocks.push(FlyoutBlock::Note(loc::t(key.cow())));
            }
            if !has_times {
                blocks.push(FlyoutBlock::ButtonBar(vec![
                    FlyoutButton::new(1, loc::t(loc::Key::AiUsageRefresh), true)
                        .with_accent(accent),
                    FlyoutButton::new(2, loc::t(loc::Key::Settings), false),
                ]));
            }
        } else {
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(2, loc::t(loc::Key::PrayerChooseCity), true).with_accent(accent),
            ]));
        }
        FlyoutSpec {
            atmosphere: None,
            title: Cow::Borrowed(""),
            subtitle: None,
            width_dips: 360.0,
            blocks,
        }
    }

    pub fn social_youtube_flyout(&self, settings: &DockSettings) -> FlyoutSpec {
        let configured = telemetry::social_is_configured(
            telemetry::SOCIAL_YOUTUBE_ID,
            &settings.youtube_channel_id,
        );
        self.youtube_panel(settings, configured)
    }

    pub(crate) fn youtube_panel(&self, settings: &DockSettings, configured: bool) -> FlyoutSpec {
        let grouped = |count| telemetry::format_grouped_count_for_locale(count, loc::language());
        let snap = self
            .social
            .lock()
            .ok()
            .map(|g| g.youtube.clone())
            .unwrap_or_default();
        let mut blocks = Vec::new();
        let (title, subtitle) = if let Some(stats) = snap.data {
            let subs_compact = if stats.hidden_subscriber_count {
                "–".to_owned()
            } else {
                telemetry::format_social_compact_count(stats.subscriber_count)
            };
            blocks.push(FlyoutBlock::Hero {
                value: subs_compact,
                caption: Some(loc::t(loc::Key::SocialSubscribers).to_owned()),
                right_meta: Some(loc::t(loc::Key::WidgetSocialYouTube).to_owned()),
                centered: false,
                large: true,
            });
            blocks.push(FlyoutBlock::MetricTiles(vec![
                (
                    loc::t(loc::Key::SocialTotalViews).to_owned(),
                    grouped(stats.view_count),
                ),
                (
                    loc::t(loc::Key::SocialVideos).to_owned(),
                    grouped(stats.video_count),
                ),
            ]));
            if let Some(err) = snap.error {
                blocks.push(FlyoutBlock::Note(loc::t(err.status_key().cow())));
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
            blocks.push(FlyoutBlock::Note(loc::t(status_key.cow())));
            (
                loc::t(loc::Key::WidgetSocialYouTube).to_owned(),
                (!settings.youtube_channel_id.trim().is_empty())
                    .then(|| settings.youtube_channel_id.trim().to_owned()),
            )
        };
        let buttons = if configured {
            vec![
                FlyoutButton::new(1, loc::t(loc::Key::AiUsageRefresh), true).with_glyph(0xE72C),
                FlyoutButton::new(2, loc::t(loc::Key::Settings), false).with_glyph(0xE713),
            ]
        } else {
            vec![FlyoutButton::new(2, loc::t(loc::Key::Settings), true).with_glyph(0xE713)]
        };
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(buttons));
        FlyoutSpec {
            atmosphere: None,
            title: Cow::Owned(title),
            subtitle,
            width_dips: 350.0,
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
        let configured = telemetry::social_is_configured(platform.widget_id(), raw_handle);
        self.follower_panel(platform, raw_handle, configured)
    }

    pub(crate) fn follower_panel(
        &self,
        platform: telemetry::SocialFollowerPlatform,
        raw_handle: &str,
        configured: bool,
    ) -> FlyoutSpec {
        let handle = telemetry::format_social_handle(raw_handle);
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
            let primary_full = telemetry::format_grouped_count_for_locale(stats.followers, lang);
            // Put real 24h delta right beside the hero follower count (V8 hierarchy).
            let delta_meta = stats.delta_24h.and_then(telemetry::format_social_delta);
            blocks.push(FlyoutBlock::Hero {
                value: primary_full,
                caption: Some(loc::t(platform.primary_label_key()).to_owned()),
                right_meta: delta_meta,
                centered: false,
                large: true,
            });
            if platform.has_following() {
                let following_text = stats.following.map_or_else(
                    || "–".to_owned(),
                    |c| telemetry::format_grouped_count_for_locale(c, lang),
                );
                blocks.push(FlyoutBlock::StatRow {
                    label: Cow::Borrowed(loc::t(loc::Key::SocialFollowingShort)),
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
            blocks.push(FlyoutBlock::Note(loc::t(status_key.cow())));
        }
        let buttons = if configured {
            vec![
                opentaskbar_ui::flyout::FlyoutButton::new(
                    1,
                    loc::t(loc::Key::AiUsageRefresh),
                    true,
                ),
                opentaskbar_ui::flyout::FlyoutButton::new(2, loc::t(loc::Key::Settings), false),
            ]
        } else {
            vec![opentaskbar_ui::flyout::FlyoutButton::new(
                2,
                loc::t(loc::Key::Settings),
                true,
            )]
        };
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(buttons));
        FlyoutSpec {
            atmosphere: None,
            title: Cow::Owned(platform.platform_name().to_owned()),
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
            viewers: (!channel.viewers_unknown).then_some(channel.viewers),
            is_live: channel.is_live,
        };
        let primary = twitch_single_channel(&channels, &cache).map(to_row);
        stream_flyout_with_logins(
            stream_empty_status(
                &channels,
                &cache.channels,
                cache.error,
                loc::Key::TwitchUnconfigured,
            ),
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
        let offline_color = opentaskbar_design::active_palette(is_dark).text_secondary;
        let to_row = |channel: &telemetry::KickChannelStatus| StreamFlyoutChannel {
            login: channel.slug.clone(),
            display_name: channel.display_name.clone(),
            category: channel.category_name.clone(),
            followers: channel.followers,
            title: channel.title.clone(),
            viewers: (!channel.viewers_unknown).then_some(channel.viewers),
            is_live: channel.is_live,
        };
        let primary = if channels.len() == 1 {
            cache.primary_channel().map(to_row)
        } else {
            None
        };
        stream_flyout_with_logins(
            stream_empty_status(
                &channels,
                &cache.channels,
                cache.error,
                loc::Key::KickUnconfigured,
            ),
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
            |followers| {
                loc::t(loc::Key::KickFollowers.arg(&telemetry::format_kick_count(followers)))
            },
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

    pub fn friendly_app_session_name(app_name: &str) -> String {
        let trimmed = app_name.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("SystemSounds")
            || trimmed.eq_ignore_ascii_case("System Sounds")
        {
            loc::t(loc::Key::SystemSounds).to_owned()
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
        self.clock_page_spec(
            CalendarPage::new(shown, selected, view),
            panel,
            settings,
            is_dark,
        )
    }

    pub(super) fn clock_page_spec(
        &mut self,
        page: CalendarPage,
        panel: &mut reminders::ReminderPanel,
        settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        let book = self.reminders.book();
        let panel_blocks = (page.view == flyout::CalendarView::Days)
            .then(|| {
                page.selected
                    .map(|day| panel.blocks(day, book, settings, is_dark))
            })
            .flatten();
        let now = telemetry::local_clock_info();
        Self::calendar_at(
            page,
            book,
            panel_blocks,
            settings,
            (now.year, now.month, now.day),
            now.hour,
            now.minute,
            now.time_hm,
        )
    }

    pub fn build_calendar_spec(
        shown_y: i32,
        shown_m: u32,
        selected: Option<(i32, u32, u32)>,
        view: flyout::CalendarView,
        book: &reminders::ReminderBook,
        panel: Option<Vec<FlyoutBlock>>,
        settings: &DockSettings,
    ) -> FlyoutSpec {
        let info = telemetry::local_clock_info();
        Self::build_calendar_spec_with_now(
            shown_y,
            shown_m,
            selected,
            view,
            book,
            panel,
            settings,
            (info.year, info.month, info.day),
            info.hour,
            info.minute,
            info.time_hm,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn build_calendar_spec_with_now(
        shown_y: i32,
        shown_m: u32,
        selected: Option<(i32, u32, u32)>,
        view: flyout::CalendarView,
        book: &reminders::ReminderBook,
        panel: Option<Vec<FlyoutBlock>>,
        settings: &DockSettings,
        today: (i32, u32, u32),
        hour: u32,
        minute: u32,
        time_hm: String,
    ) -> FlyoutSpec {
        Self::calendar_at(
            CalendarPage::new((shown_y, shown_m), selected, view),
            book,
            panel,
            settings,
            today,
            hour,
            minute,
            time_hm,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn calendar_at(
        page: CalendarPage,
        book: &reminders::ReminderBook,
        panel: Option<Vec<FlyoutBlock>>,
        settings: &DockSettings,
        today: reminders::LocalDate,
        _hour: u32,
        _minute: u32,
        time_hm: String,
    ) -> FlyoutSpec {
        let CalendarPage {
            weeks,
            selected,
            view,
        } = page;
        let (shown_y, shown_m) = weeks.month();
        let calendar = super::calendar::Calendar::new(settings.calendar);
        // Annotations are indexed by day of the displayed month; the picker
        // views show no day captions.
        let labels = if view == flyout::CalendarView::Days {
            (1..=telemetry::days_in_month(shown_y, shown_m))
                .map(|d| calendar.day((shown_y, shown_m, d)).label())
                .collect()
        } else {
            Vec::new()
        };
        let ics_cells = 0;
        let (mut marked_cells, mut note_cells) = (0_u64, 0_u64);
        if view == flyout::CalendarView::Days {
            for cell in 0..flyout::CalendarWeeks::CELLS {
                let Some(date) = weeks.date(cell) else {
                    continue;
                };
                if book.has_reminder_on(date) {
                    marked_cells |= 1 << cell;
                }
                if book.has_note_on(date) {
                    note_cells |= 1 << cell;
                }
            }
        }
        let wd_name = telemetry::weekday_name(telemetry::weekday_of(today.0, today.1, today.2));
        let mut date_text =
            reminders::calendar_day_text(loc::current_locale(), today, Some(&wd_name));
        if let Some(title) = calendar.day(today).heading() {
            date_text.push_str(" · ");
            date_text.push_str(title);
        }
        let mut blocks = vec![
            FlyoutBlock::ClockHero {
                time_text: time_hm,
                date_text,
                today_id: 6,
                today_label: loc::t(loc::Key::Today).to_owned(),
            },
            FlyoutBlock::CalendarGrid {
                year: shown_y,
                month: shown_m,
                weeks,
                today,
                selected,
                view,
                prev_year_id: 1,
                prev_month_id: 2,
                title_id: 3,
                next_month_id: 4,
                next_year_id: 5,
                day_id_base: super::calendar::FIRST_CELL,
                marked_cells,
                note_cells,
                ics_cells,
                labels,
            },
        ];
        if let Some(panel) = panel {
            blocks.push(FlyoutBlock::Separator);
            if let Some(day) = selected {
                let detail = calendar.day(day).detail();
                if !detail.is_empty() {
                    blocks.push(FlyoutBlock::StatRow {
                        label: Cow::Owned(detail),
                        value: String::new(),
                    });
                }
            }
            blocks.extend(panel);
        }
        FlyoutSpec {
            atmosphere: None,
            title: Cow::Borrowed(""),
            subtitle: None,
            width_dips: 360.0,
            blocks,
        }
    }

    pub fn build_audio_mixer_spec(&self, is_dark: bool) -> FlyoutSpec {
        if self.is_preview() {
            return self.build_audio_mixer_spec_preview(is_dark);
        }
        self.build_audio_mixer_spec_with_picker(is_dark, None)
    }

    /// Fail-closed preview variant of [`Self::build_audio_mixer_spec`] that reads
    /// only in-memory `audio_vol`/`audio_muted` and deterministic synthetic sessions,
    /// never touching COM or OS audio.
    pub fn build_audio_mixer_spec_preview(&self, is_dark: bool) -> FlyoutSpec {
        let mut audio = telemetry::AudioTelemetry::default();
        audio.audio = (self.audio_vol, self.audio_muted);
        audio.mic = Some((48, false));
        audio.out_name = Some("Speakers · Realtek Audio".to_owned());
        audio.in_name = Some("Microphone · Studio USB".to_owned());
        let sessions = [
            media_ext::AudioAppSession {
                session_id: "preview-firefox".to_owned(),
                app_name: "Firefox".to_owned(),
                exe_path: None,
                volume: 80,
                muted: false,
                icon_glyph: 0xE774,
            },
            media_ext::AudioAppSession {
                session_id: "preview-steam".to_owned(),
                app_name: "Steam".to_owned(),
                exe_path: None,
                volume: 45,
                muted: false,
                icon_glyph: 0xE7FC,
            },
            media_ext::AudioAppSession {
                session_id: "preview-terminal".to_owned(),
                app_name: "Windows Terminal".to_owned(),
                exe_path: None,
                volume: 100,
                muted: false,
                icon_glyph: 0xE756,
            },
        ];
        Self::audio_panel(is_dark, None, &sessions, &audio)
    }

    pub fn build_audio_mixer_spec_with_picker(
        &self,
        is_dark: bool,
        picker: Option<bool>,
    ) -> FlyoutSpec {
        if self.is_preview() {
            return self.build_audio_mixer_spec_preview(is_dark);
        }
        let audio = telemetry::audio_snapshot(telemetry::AudioFetch::Full, None);
        self.build_audio_mixer_spec_with_sessions(is_dark, picker, &audio.sessions)
    }

    /// Builds the mixer from an already enumerated session list so a slider
    /// drag can repaint without walking every audio endpoint and session.
    pub fn build_audio_mixer_spec_with_sessions(
        &self,
        is_dark: bool,
        picker: Option<bool>,
        sessions: &[media_ext::AudioAppSession],
    ) -> FlyoutSpec {
        if self.is_preview() {
            let mut audio = telemetry::AudioTelemetry::default();
            audio.audio = (self.audio_vol, self.audio_muted);
            return Self::audio_panel(is_dark, picker, sessions, &audio);
        }
        let audio = telemetry::audio_snapshot(telemetry::AudioFetch::Detail, None);
        Self::audio_panel(is_dark, picker, sessions, &audio)
    }

    pub(super) fn audio_panel(
        is_dark: bool,
        picker: Option<bool>,
        sessions: &[media_ext::AudioAppSession],
        audio: &telemetry::AudioTelemetry,
    ) -> FlyoutSpec {
        let tones = gallery_tones(is_dark);
        let (out_vol, out_muted) = audio.audio;
        let out_name = audio
            .out_name
            .clone()
            .unwrap_or_else(|| loc::t(loc::Key::Speakers).to_owned());
        let mic = audio.mic;
        let (in_vol, in_muted) = mic.unwrap_or((0, true));
        let in_name = audio
            .in_name
            .clone()
            .unwrap_or_else(|| loc::t(loc::Key::NoMicDevice).to_owned());

        let mut blocks = vec![
            FlyoutBlock::PanelHeader {
                glyph: 0xE767,
                glyph_color: tones.blue,
                title: Cow::Borrowed(loc::t(loc::Key::AudioMixerTitle)),
                subtitle: None,
                action_id: None,
                action_glyph: None,
                action_active: false,
            },
            FlyoutBlock::AudioSliderSection {
                label: loc::t(loc::Key::AudioOutput).to_owned(),
                device_name: out_name.clone(),
                value_text: if out_muted {
                    loc::t(loc::Key::AudioMuted).to_owned()
                } else {
                    format_percent(out_vol)
                },
                ratio: out_vol as f32 / 100.0,
                muted: out_muted,
                mute_id: 1,
                slider_id: 2,
                icon: None,
                icon_glyph: 0,
                compact: false,
            },
        ];
        if picker == Some(false) {
            let devices = audio_output_devices();
            blocks.extend(devices.iter().take(100).enumerate().map(|(i, (_, name))| {
                FlyoutBlock::BadgeRow {
                    id: 200 + i as u32,
                    code: "\u{E7F5}".to_owned(),
                    title: name.clone(),
                    active: name.eq_ignore_ascii_case(&out_name),
                }
            }));
        }
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::AudioSliderSection {
            label: loc::t(loc::Key::AudioInput).to_owned(),
            device_name: in_name.clone(),
            value_text: if mic.is_none() {
                "–".to_owned()
            } else if in_muted {
                loc::t(loc::Key::AudioMuted).to_owned()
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
            icon_glyph: 0,
            compact: false,
        });
        if picker == Some(true) {
            let devices = audio_input_devices();
            blocks.extend(devices.iter().take(100).enumerate().map(|(i, (_, name))| {
                FlyoutBlock::BadgeRow {
                    id: 300 + i as u32,
                    code: "\u{E720}".to_owned(),
                    title: name.clone(),
                    active: name.eq_ignore_ascii_case(&in_name),
                }
            }));
        }
        // Per-app rows are deduplicated in `diagnostics` and rendered as compact single-line
        // mixer rows with real process icons (or session glyph fallbacks) under the Applications heading.
        if !sessions.is_empty() {
            blocks.push(FlyoutBlock::Separator);
            blocks.push(FlyoutBlock::Spacer(4.0));
            blocks.push(FlyoutBlock::StatRow {
                label: Cow::Borrowed(loc::t(loc::Key::AudioApps)),
                value: String::new(),
            });
            blocks.push(FlyoutBlock::Spacer(4.0));
            for (index, session) in sessions.iter().take(6).enumerate() {
                let icon = session.exe_path.as_deref().and_then(|exe| {
                    opentaskbar_platform::icon_cache::cached_process_icon(exe).map(|raw| {
                        opentaskbar_ui::flyout::FlyoutIcon {
                            width: raw.width,
                            height: raw.height,
                            bgra: raw.pixels.clone(),
                        }
                    })
                });
                blocks.push(FlyoutBlock::AudioSliderSection {
                    label: String::new(),
                    device_name: Self::friendly_app_session_name(&session.app_name),
                    value_text: if session.muted {
                        loc::t(loc::Key::AudioMuted).to_owned()
                    } else {
                        format_percent(session.volume)
                    },
                    ratio: session.volume as f32 / 100.0,
                    muted: session.muted,
                    mute_id: 100 + index as u32 * 2,
                    slider_id: 101 + index as u32 * 2,
                    icon,
                    icon_glyph: session.icon_glyph,
                    compact: true,
                });
            }
            if sessions.len() > 6 {
                blocks.push(FlyoutBlock::Note(Cow::Owned(format!(
                    "+{}",
                    sessions.len() - 6
                ))));
            }
        }
        FlyoutSpec {
            atmosphere: None,
            title: Cow::Borrowed(""),
            subtitle: None,
            width_dips: 432.0,
            blocks,
        }
    }

    pub fn build_stopwatch_spec(&self, is_dark: bool) -> FlyoutSpec {
        let elapsed_total_cs =
            self.stopwatch_secs.saturating_mul(100) + u64::from(self.stopwatch_cs);
        let has_elapsed = elapsed_total_cs > 0;
        let tones = gallery_tones(is_dark);
        let accent = tones.accent;
        let decimal = locale_decimal_sep();
        let whole = format_mm_secs(self.stopwatch_secs);
        let fraction = format!("{decimal}{:02}", self.stopwatch_cs);
        let toggle_label = if self.stopwatch_running {
            loc::t(loc::Key::TimedWidgetPause)
        } else if has_elapsed {
            loc::t(loc::Key::TimedWidgetResume)
        } else {
            loc::t(loc::Key::TimedWidgetStart)
        };

        let [title, lap_label, reset_label] = loc::t([
            loc::Key::WidgetStopwatch,
            loc::Key::StopwatchLap,
            loc::Key::Reset,
        ]);
        let mut blocks = vec![
            FlyoutBlock::HeaderBar {
                glyph: 0xE916,
                glyph_color: accent,
                title: Cow::Borrowed(title),
                right_text: None,
                right_text_color: None,
                action_id: None,
                action_glyph: None,
            },
            FlyoutBlock::StopwatchHero {
                whole,
                fraction,
                elapsed_cs: elapsed_total_cs,
                accent,
            },
            FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(1, toggle_label, true).with_accent(tones.accent),
                FlyoutButton::new(3, lap_label, false).with_disabled(!self.stopwatch_running),
                FlyoutButton::new(2, reset_label, false)
                    .with_disabled(!self.stopwatch_running && !has_elapsed),
            ]),
        ];

        if !self.stopwatch_laps.is_empty() {
            let mut prev_total_cs = 0u64;
            let mut split_cs: Vec<(u64, u64)> = Vec::with_capacity(self.stopwatch_laps.len());
            for &(lap_s, lap_cs) in &self.stopwatch_laps {
                let total_cs = lap_s.saturating_mul(100) + u64::from(lap_cs);
                let delta = total_cs.saturating_sub(prev_total_cs);
                prev_total_cs = total_cs;
                split_cs.push((delta, total_cs));
            }
            let fmt_cs = |cs: u64| format!("{}{decimal}{:02}", format_mm_secs(cs / 100), cs % 100);
            let best_idx = if split_cs.len() > 1 {
                split_cs
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, (delta, _))| *delta)
                    .map(|(i, _)| i)
            } else {
                None
            };
            let rows: Vec<(String, String, String, bool)> = split_cs
                .iter()
                .enumerate()
                .rev()
                .map(|(i, &(delta, total))| {
                    (
                        (i + 1).to_string(),
                        fmt_cs(delta),
                        fmt_cs(total),
                        best_idx == Some(i),
                    )
                })
                .collect();
            let summary = best_idx.map(|winner| {
                let best_delta = split_cs[winner].0;
                let last_total = split_cs.last().map_or(0, |&(_, t)| t);
                let avg_cs = (last_total + (split_cs.len() as u64 / 2)) / split_cs.len() as u64;
                loc::t(loc::Key::StopwatchLapSummary.args(&[
                    &(winner + 1).to_string(),
                    &fmt_cs(best_delta),
                    &fmt_cs(avg_cs),
                ]))
            });
            blocks.push(FlyoutBlock::LapTable {
                headers: [
                    loc::t(loc::Key::StopwatchLap).to_owned(),
                    loc::t(loc::Key::StopwatchLapTime).to_owned(),
                    loc::t(loc::Key::StopwatchTotalTime).to_owned(),
                ],
                rows,
                summary,
            });
        }

        FlyoutSpec {
            atmosphere: None,
            title: Cow::Borrowed(""),
            subtitle: None,
            width_dips: 360.0,
            blocks,
        }
    }

    pub fn build_countdown_spec(&self, is_dark: bool) -> FlyoutSpec {
        let ratio = if self.countdown_total_secs > 0 {
            (self.countdown_remaining_secs as f32 / self.countdown_total_secs as f32)
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let tones = gallery_tones(is_dark);
        let accent = tones.accent;
        let mins = (self.countdown_total_secs / 60).max(1);
        let finished = self.countdown_remaining_secs == 0 && !self.countdown_running;
        let paused = !self.countdown_running
            && self.countdown_remaining_secs > 0
            && self.countdown_remaining_secs < self.countdown_total_secs;
        let start_label = if self.countdown_running {
            loc::t(loc::Key::TimedWidgetPause)
        } else if paused {
            loc::t(loc::Key::TimedWidgetResume)
        } else {
            loc::t(loc::Key::TimedWidgetStart)
        };
        let status = if self.countdown_duration_invalid {
            Some(loc::t(loc::Key::TimerDurationInvalid).to_owned())
        } else if finished {
            Some(loc::t(loc::Key::CountdownFinished).to_owned())
        } else {
            None
        };
        let input_val = self
            .countdown_duration_draft
            .clone()
            .unwrap_or_else(|| mins.to_string());
        let [title, duration_label, reset_label] = loc::t([
            loc::Key::WidgetCountdown,
            loc::Key::TimerDurationMinutes,
            loc::Key::Reset,
        ]);

        FlyoutSpec {
            atmosphere: None,
            title: Cow::Borrowed(""),
            subtitle: None,
            width_dips: 360.0,
            blocks: vec![
                FlyoutBlock::HeaderBar {
                    glyph: 0xE823,
                    glyph_color: accent,
                    title: Cow::Borrowed(title),
                    right_text: None,
                    right_text_color: None,
                    action_id: None,
                    action_glyph: None,
                },
                FlyoutBlock::RadialCountdown {
                    ratio,
                    time_text: format_mm_secs(self.countdown_remaining_secs),
                    status,
                    accent,
                },
                FlyoutBlock::InlineNumberInput {
                    id: 50,
                    label: duration_label.to_owned(),
                    value: input_val,
                    min: 1.0,
                    max: 1440.0,
                    disabled: self.countdown_running,
                },
                FlyoutBlock::ButtonBar(vec![
                    FlyoutButton::new(1, start_label, true)
                        .with_accent(tones.accent)
                        .with_disabled(finished || self.countdown_duration_invalid),
                    FlyoutButton::new(2, reset_label, false),
                ]),
            ],
        }
    }

    /// Unified `SystemStatsWidget` flyout: tabbed CPU/GPU/RAM 60 s interactive
    /// area chart, summary stats, and sortable process table.
    pub fn build_stats_spec(&self, settings: &DockSettings, is_dark: bool) -> FlyoutSpec {
        let session = StatsFlyoutSession::new(false, self.stats_process_sort);
        self.build_stats_spec_with_session(&session, settings, is_dark)
    }

    /// Period progress flyout for `dayprogress`, `weekprogress`, `monthprogress`,
    /// or `yearprogress`, matching the four distinct designs in the gallery.
    pub fn build_period_progress_spec(canonical_id: &str, is_dark: bool) -> FlyoutSpec {
        let info = telemetry::local_clock_info();
        Self::build_period_progress_spec_at(
            canonical_id,
            info.year,
            info.month,
            info.day,
            info.hour,
            info.minute,
            is_dark,
        )
    }

    /// Deterministic builder for period progress flyouts at a given local date/time.
    pub fn build_period_progress_spec_at(
        canonical_id: &str,
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        is_dark: bool,
    ) -> FlyoutSpec {
        let lang = loc::language();
        let accent = gallery_tones(is_dark).accent;
        let elapsed_mins = hour * 60 + minute;
        let day_ratio = (elapsed_mins as f32 / 1440.0).clamp(0.0, 1.0);
        let fmt_days = |n: u32| loc::t("PeriodDaysValue".count(i64::from(n)));
        let fmt_pct = day_progress_percent_text;
        // Monday-based weekday index (0 = Mon .. 6 = Sun), matching the gallery HTML.
        let mon_idx = (telemetry::weekday_of(year, month, day) + 6) % 7;
        let monday_order: [u32; 7] = [1, 2, 3, 4, 5, 6, 0];
        let weekdays: Vec<String> = monday_order
            .iter()
            .map(|&dow| flyout::weekday_short_label(dow))
            .collect();

        match canonical_id {
            "weekprogress" => {
                let today_num =
                    opentaskbar_core::days_from_civil(year.into(), month.into(), day.into());
                let monday_num = today_num - i64::from(mon_idx);
                let days: Vec<(String, u32, f32, bool)> = (0..7u32)
                    .map(|i| {
                        let (_, _, d) = civil_from_days(monday_num + i64::from(i));
                        let fill = match i.cmp(&mon_idx) {
                            std::cmp::Ordering::Less => 1.0,
                            std::cmp::Ordering::Equal => day_ratio,
                            std::cmp::Ordering::Greater => 0.0,
                        };
                        (weekdays[i as usize].clone(), d, fill, i == mon_idx)
                    })
                    .collect();
                let (_, m0, d0) = civil_from_days(monday_num);
                let (_, m6, d6) = civil_from_days(monday_num + 6);
                let range_label = format_week_range(lang, m0, d0, m6, d6);
                let week_ratio = ((mon_idx as f32) + day_ratio) / 7.0;
                let remaining = 6 - mon_idx;
                FlyoutSpec {
                    atmosphere: None,
                    title: Cow::Borrowed(""),
                    subtitle: None,
                    width_dips: 360.0,
                    blocks: vec![
                        FlyoutBlock::HeaderBar {
                            glyph: 0xE8C0,
                            glyph_color: accent,
                            title: Cow::Borrowed(loc::t(loc::Key::WidgetWeekProgress)),
                            right_text: None,
                            right_text_color: None,
                            action_id: None,
                            action_glyph: None,
                        },
                        FlyoutBlock::PeriodVisual(flyout::PeriodVisual::WeekBars {
                            range_label,
                            percent_text: fmt_pct(week_ratio),
                            days,
                            accent,
                        }),
                        FlyoutBlock::PeriodFooter {
                            left_label: Cow::Borrowed(loc::t(loc::Key::PeriodDayOfWeek)),
                            left_value: format!("{} / 7", mon_idx + 1),
                            right_label: Cow::Borrowed(loc::t(loc::Key::PeriodAfterToday)),
                            right_value: fmt_days(remaining),
                        },
                    ],
                }
            }
            "monthprogress" => {
                let last = telemetry::days_in_month(year, month);
                let leading_blanks = ((telemetry::weekday_of(year, month, 1) + 6) % 7) as u8;
                let mut weekdays_left = 0u32;
                for n in (day + 1)..=last {
                    let wd = (telemetry::weekday_of(year, month, n) + 6) % 7;
                    if wd < 5 {
                        weekdays_left += 1;
                    }
                }
                let weekends_left = last.saturating_sub(day).saturating_sub(weekdays_left);
                let month_ratio =
                    ((day.saturating_sub(1) as f32) + day_ratio) / (last.max(1) as f32);
                FlyoutSpec {
                    atmosphere: None,
                    title: Cow::Borrowed(""),
                    subtitle: None,
                    width_dips: 360.0,
                    blocks: vec![
                        FlyoutBlock::HeaderBar {
                            glyph: 0xE787,
                            glyph_color: accent,
                            title: Cow::Borrowed(loc::t(loc::Key::WidgetMonthProgress)),
                            right_text: None,
                            right_text_color: None,
                            action_id: None,
                            action_glyph: None,
                        },
                        FlyoutBlock::PeriodVisual(flyout::PeriodVisual::MonthGrid {
                            month_label: telemetry::format_month_year(lang, year, month),
                            percent_text: fmt_pct(month_ratio),
                            weekdays,
                            leading_blanks,
                            days_in_month: last as u8,
                            today_day: day as u8,
                            accent,
                        }),
                        FlyoutBlock::PeriodFooter {
                            left_label: Cow::Borrowed(loc::t(loc::Key::PeriodWeekdaysLeft)),
                            left_value: fmt_days(weekdays_left),
                            right_label: Cow::Borrowed(loc::t(loc::Key::PeriodWeekendsLeft)),
                            right_value: fmt_days(weekends_left),
                        },
                    ],
                }
            }
            "yearprogress" => {
                let jan1 = opentaskbar_core::days_from_civil(year.into(), 1, 1);
                let next_jan1 = opentaskbar_core::days_from_civil((year + 1).into(), 1, 1);
                let today_num =
                    opentaskbar_core::days_from_civil(year.into(), month.into(), day.into());
                let total = (next_jan1 - jan1).max(365) as u16;
                let ordinal = ((today_num - jan1) + 1).clamp(1, i64::from(total)) as u16;
                let year_ratio =
                    ((f32::from(ordinal.saturating_sub(1))) + day_ratio) / f32::from(total);
                let remaining = u32::from(total.saturating_sub(ordinal));
                FlyoutSpec {
                    atmosphere: None,
                    title: Cow::Borrowed(""),
                    subtitle: None,
                    width_dips: 360.0,
                    blocks: vec![
                        FlyoutBlock::HeaderBar {
                            glyph: 0xE81C,
                            glyph_color: accent,
                            title: Cow::Borrowed(loc::t(loc::Key::WidgetYearProgress)),
                            right_text: None,
                            right_text_color: None,
                            action_id: None,
                            action_glyph: None,
                        },
                        FlyoutBlock::PeriodVisual(flyout::PeriodVisual::YearDots {
                            year_label: year.to_string(),
                            percent_text: fmt_pct(year_ratio),
                            day_of_year: ordinal,
                            days_in_year: total,
                            accent,
                        }),
                        FlyoutBlock::PeriodFooter {
                            left_label: Cow::Borrowed(loc::t(loc::Key::PeriodDayOfYear)),
                            left_value: format!("{ordinal} / {total}"),
                            right_label: Cow::Borrowed(loc::t(loc::Key::PeriodAfterToday)),
                            right_value: fmt_days(remaining),
                        },
                    ],
                }
            }
            _ => {
                let is_night = !(6..20).contains(&hour);
                let rem_mins = 1440u32.saturating_sub(elapsed_mins);
                let fmt_hm = |m: u32| format_period_hm(lang, m / 60, m % 60);
                let wd_name = telemetry::weekday_name(telemetry::weekday_of(year, month, day));
                let date_label = loc::t(loc::Key::PeriodDateWithWeekday.args(&[
                    &wd_name,
                    &telemetry::format_month_day(lang, month, day, false),
                ]));
                let _ = if is_night {
                    DayArcPhase::Night
                } else {
                    DayArcPhase::from_hour(hour)
                };
                FlyoutSpec {
                    atmosphere: None,
                    title: Cow::Borrowed(""),
                    subtitle: None,
                    width_dips: 360.0,
                    blocks: vec![
                        FlyoutBlock::HeaderBar {
                            glyph: 0xE706,
                            glyph_color: accent,
                            title: Cow::Borrowed(loc::t(loc::Key::WidgetDayProgress)),
                            right_text: None,
                            right_text_color: None,
                            action_id: None,
                            action_glyph: None,
                        },
                        FlyoutBlock::PeriodVisual(flyout::PeriodVisual::DayArc {
                            date_label,
                            percent_text: fmt_pct(day_ratio),
                            ratio: day_ratio,
                            time_text: format!("{hour:02}:{minute:02}"),
                            is_night,
                        }),
                        FlyoutBlock::PeriodFooter {
                            left_label: Cow::Borrowed(loc::t(loc::Key::WidgetDetailElapsed)),
                            left_value: fmt_hm(elapsed_mins),
                            right_label: Cow::Borrowed(loc::t(loc::Key::WidgetDetailRemaining)),
                            right_value: fmt_hm(rem_mins),
                        },
                    ],
                }
            }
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
        self.build_analytics_spec_for(id, settings, AnalyticsFlyoutView::default(), is_dark)
    }

    pub(crate) fn build_analytics_spec_for(
        &self,
        id: &str,
        settings: &DockSettings,
        view: AnalyticsFlyoutView,
        is_dark: bool,
    ) -> FlyoutSpec {
        let tones = gallery_tones(is_dark);
        let Some(meta) = telemetry::analytics_provider_meta(id) else {
            return Self::analytics_unavailable_spec(id);
        };
        let configured = telemetry::analytics_is_configured(meta.id, settings);
        let snap = self
            .analytics
            .lock()
            .ok()
            .map(|cache| {
                let base = cache.snapshot(meta.id);
                match cache.periods.get(&(meta.id, view.period)) {
                    Some(detail) if detail.primary_count.is_some() => detail.clone(),
                    Some(detail) if view.period != telemetry::AnalyticsPeriod::default() => {
                        detail.clone()
                    }
                    _ => base,
                }
            })
            .unwrap_or_default();
        let mut spec = gallery_spec(GallerySurface::Neutral, 360.0);
        let select = GallerySelect {
            id: ANALYTICS_SELECT_ID,
            value: loc::t(view.period.label_key()).to_owned(),
            width: 100.0,
            options: telemetry::AnalyticsPeriod::ALL
                .iter()
                .enumerate()
                .map(|(index, period)| {
                    (
                        ANALYTICS_OPTION_ID_BASE + index as u32,
                        loc::t(period.label_key()).to_owned(),
                        *period == view.period,
                    )
                })
                .collect(),
            open: view.menu_open,
        };
        spec.blocks.push(gallery(
            GalleryItem::Head {
                glyph: 0xe9d2,
                tone: tones.mint,
                title: loc::t(meta.primary_metric_key).to_owned(),
                right: None,
                select: Some(select),
            },
            16.0,
        ));
        if let Some(total) = snap.primary_count {
            let trend = snap.trend_pct.filter(|pct| pct.is_finite()).map(|pct| {
                let sign = if pct < 0.0 { "\u{2212}" } else { "+" };
                let number = crate::stock_market::format_number(pct.abs(), 1, false);
                let text = format!("{sign}{}", loc::t(loc::Key::Percent.arg(&number)));
                GalleryText::new(text, 14.0, true, trend_ink(tones, true, pct >= 0.0))
            });
            let has_bars = !snap.daily.is_empty();
            let has_sources = !snap.sources.is_empty();
            let tail = if snap.error.is_some() { 16.0 } else { 0.0 };
            spec.blocks.push(gallery(
                GalleryItem::Spread {
                    left: GalleryText::new(
                        crate::stock_market::format_number(total as f64, 0, true),
                        35.0,
                        true,
                        GalleryInk::Text,
                    ),
                    right: trend,
                    height: 41.3,
                },
                if has_bars || has_sources { 16.0 } else { tail },
            ));
            if has_bars {
                let labels: Vec<String> = snap
                    .daily
                    .iter()
                    .map(|point| {
                        format!(
                            "{} · {}",
                            analytics_date_label(&point.date),
                            crate::stock_market::format_number(point.count as f64, 0, true)
                        )
                    })
                    .collect();
                let axis = (
                    snap.daily
                        .first()
                        .map(|p| analytics_date_label(&p.date))
                        .unwrap_or_default(),
                    snap.daily
                        .last()
                        .map(|p| analytics_date_label(&p.date))
                        .unwrap_or_default(),
                );
                spec.blocks.push(gallery(
                    GalleryItem::Bars {
                        values: snap.daily.iter().map(|p| p.count as f32).collect(),
                        labels,
                        axis,
                        id_base: ANALYTICS_BAR_ID_BASE,
                    },
                    if has_sources { 16.0 } else { tail },
                ));
            }
            if has_sources {
                let sum: u64 = snap.sources.iter().map(|(_, count)| *count).sum();
                let rows = snap
                    .sources
                    .iter()
                    .map(|(name, count)| {
                        let share = if sum > 0 {
                            *count as f32 / sum as f32
                        } else {
                            0.0
                        };
                        (
                            name.clone(),
                            loc::t(loc::Key::Percent.arg(&format!("{:.0}", share * 100.0))),
                            share,
                        )
                    })
                    .collect();
                spec.blocks.push(gallery(
                    GalleryItem::Shares {
                        title: loc::t(loc::Key::AnalyticsTrafficSources).to_owned(),
                        rows,
                    },
                    tail,
                ));
            }
        }

        if !configured && snap.primary_count.is_none() {
            let msg = if !telemetry::analytics_has_api_key(meta.id) {
                loc::t(loc::Key::AnalyticsConfigureHint)
            } else {
                loc::t(loc::Key::AnalyticsSiteMissing)
            };
            spec.blocks
                .push(gallery(GalleryItem::Message(msg.to_owned()), 16.0));
            spec.blocks.push(gallery(
                GalleryItem::Button {
                    id: 3,
                    label: loc::t(loc::Key::Settings).to_owned(),
                    pressed: false,
                },
                9.0,
            ));
            spec.blocks.push(gallery(
                GalleryItem::Button {
                    id: 2,
                    label: loc::t(loc::Key::AiUsageOpenDashboard).to_owned(),
                    pressed: false,
                },
                0.0,
            ));
        } else if snap.loading && snap.primary_count.is_none() {
            spec.blocks.push(FlyoutBlock::StateBanner {
                kind: flyout::FlyoutStateKind::Loading,
                title: Cow::Borrowed(loc::t(loc::Key::AiUsageStatusLoading)),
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
            spec.blocks.push(FlyoutBlock::StateBanner {
                kind,
                title: loc::t(err.status_key().cow()),
                detail: None,
                action_id: Some(1),
                action_label: Some(loc::t(loc::Key::FlyoutRetry).to_owned()),
            });
        }
        spec
    }

    /// Multi-monitor brightness panel with one reading per display and shared controls.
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
        let mut blocks = vec![FlyoutBlock::PanelHeader {
            glyph: 0xE706,
            glyph_color: design::active_palette(is_dark).accent,
            title: Cow::Borrowed(loc::t(loc::Key::WidgetBrightness)),
            subtitle: None,
            action_id: None,
            action_glyph: None,
            action_active: false,
        }];

        if !snap.initialized && snap.loading {
            blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                loc::Key::BrightnessDetecting,
            ))));
        } else if snap.monitors.is_empty() {
            blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                loc::Key::BrightnessNoMonitors,
            ))));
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
                        .then(|| loc::t(loc::Key::BrightnessPrimaryBadge).to_owned()),
                    value_text: if supported {
                        format_percent(u32::from(mon.level))
                    } else {
                        "–".to_owned()
                    },
                    ratio: if supported {
                        f32::from(mon.level) / 100.0
                    } else {
                        0.0
                    },
                    is_internal: mon.is_internal,
                    supported,
                    unavailable_hint: (!supported)
                        .then(|| loc::t(loc::Key::BrightnessDdcUnavailable).to_owned()),
                });
            }
        }

        if !snap.monitors.is_empty() {
            blocks.push(FlyoutBlock::Separator);
            blocks.push(FlyoutBlock::Spacer(8.0));
        }
        if supported_count >= 2 {
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(
                    1,
                    loc::t(loc::Key::BrightnessLinkAll),
                    settings.brightness_unison(),
                )
                .with_full_width(true),
            ]));
        }
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(2, loc::t(loc::Key::AiUsageRefresh), false).with_glyph(0xE72C),
            FlyoutButton::new(3, loc::t(loc::Key::DisplayOpenSettings), false).with_glyph(0xE7F4),
        ]));

        FlyoutSpec {
            atmosphere: None,
            title: Cow::Borrowed(""),
            subtitle: None,
            width_dips: 360.0,
            blocks,
        }
    }

    /// Placeholder flyout for an analytics widget id that does not resolve to a provider.
    fn analytics_unavailable_spec(id: &str) -> FlyoutSpec {
        FlyoutSpec {
            atmosphere: None,
            title: Cow::Owned(widget_name(id)),
            subtitle: None,
            width_dips: 312.0,
            blocks: vec![FlyoutBlock::Note(Cow::Borrowed(loc::t(
                loc::Key::AnalyticsStatusUnavailable,
            )))],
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
                "stockmarket"
                    | "crypto"
                    | "awake"
                    | "clipboardhistory"
                    | "brightness"
                    | "bluetoothbattery"
            )
    }
}

/// NetSpeed flyout click id of the per-application enable/update action.
pub const NET_APPS_ENABLE_ID: u32 = 22;
/// Applications listed in the NetSpeed flyout (top 10 by network usage).
const NET_APPS_LIMIT: usize = 10;

impl WidgetRuntime {
    /// Per-application section of the NetSpeed flyout (shown while its widget
    /// setting is on): the busiest apps while the network monitor runs,
    /// otherwise what it is doing or a way to retry the setup.
    pub fn net_apps_blocks(&self, is_dark: bool) -> Vec<FlyoutBlock> {
        let pal = opentaskbar_design::active_palette(is_dark);
        let monitor = &self.net_monitor;
        let status = monitor.status();
        let rows = monitor.rows(NET_APPS_LIMIT);
        let (status_label, status_color) = match status {
            NetMonitorStatus::Running => (
                loc::t(loc::Key::NetworkAppsActive.arg(&rows.len().to_string())),
                pal.success,
            ),
            NetMonitorStatus::Idle
            | NetMonitorStatus::Checking
            | NetMonitorStatus::Starting
            | NetMonitorStatus::Configuring(_) => (
                loc::t(loc::Key::NetworkAppsStarting).to_owned(),
                pal.text_secondary,
            ),
            NetMonitorStatus::NotInstalled => (
                loc::t(loc::Key::WidgetDetailOff).to_owned(),
                pal.text_secondary,
            ),
            NetMonitorStatus::NeedsUpdate => (
                loc::t(loc::Key::NetworkAppsNeedsUpdate).to_owned(),
                pal.warning,
            ),
            NetMonitorStatus::Failed => {
                (loc::t(loc::Key::NetworkAppsFailed).to_owned(), pal.danger)
            }
        };
        let mut blocks = vec![FlyoutBlock::StatusHeader {
            title: Cow::Borrowed(loc::t(loc::Key::NetworkAppsTitle)),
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
                        label: loc::t(loc::Key::NetworkAppsIdleNow).to_owned(),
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
                                    bgra: raw.pixels.clone(),
                                },
                            )
                        }),
                        label: row.name,
                        detail: None,
                        value: loc::t(loc::Key::NetworkAppTraffic.args(&[&received, &sent])),
                    });
                }
            }
            NetMonitorStatus::NotInstalled | NetMonitorStatus::Failed => {
                blocks.push(FlyoutBlock::GlyphActionRow {
                    id: NET_APPS_ENABLE_ID,
                    glyph: 0xE774,
                    glyph_color: pal.accent,
                    title: loc::t(loc::Key::NetworkAppsEnable).to_owned(),
                    subtitle: Some(loc::t(loc::Key::NetworkAppsAdminOnce).to_owned()),
                    badge: None,
                });
            }
            NetMonitorStatus::NeedsUpdate => {
                blocks.push(FlyoutBlock::GlyphActionRow {
                    id: NET_APPS_ENABLE_ID,
                    glyph: 0xE777,
                    glyph_color: pal.warning,
                    title: loc::t(loc::Key::NetworkAppsUpdate).to_owned(),
                    subtitle: Some(loc::t(loc::Key::NetworkAppsAdminOnce).to_owned()),
                    badge: None,
                });
            }
            _ => {}
        }
        blocks
    }

    /// Expanded fixed-drives flyout for the Storage widget (`DriveType.Fixed && IsReady`),
    /// matching the gallery drive capacity list and inline Disk Cleanup toggle.
    pub fn build_storage_spec(drives: &[telemetry::DriveSpace], is_dark: bool) -> FlyoutSpec {
        build_storage_gallery_spec(&StorageFlyoutState::new(drives.to_vec()), is_dark)
    }
}

fn parse_iso_month_day(iso: &str) -> Option<String> {
    let mut parts = iso.trim().split('-');
    let _year: i32 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(telemetry::format_month_day(
        loc::language(),
        month,
        day,
        false,
    ))
}

fn locale_decimal_sep() -> char {
    l10n_format::number_symbols(loc::language()).decimal
}

/// Howard Hinnant's inverse of `days_from_civil` (days since 1970-01-01 -> `(year, month, day)`).
fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year as i32, m as u32, d as u32)
}

fn format_week_range(lang: &str, m0: u32, d0: u32, m6: u32, d6: u32) -> String {
    if m0 == m6 && lang.starts_with("tr") {
        let short_m: String = telemetry::month_name(m0).chars().take(3).collect();
        format!("{d0} – {d6} {short_m}")
    } else {
        let start = telemetry::format_month_day(lang, m0, d0, true);
        let end = telemetry::format_month_day(lang, m6, d6, true);
        format!("{start} – {end}")
    }
}

fn format_period_hm(lang: &str, hours: u32, mins: u32) -> String {
    if lang.starts_with("tr") {
        format!("{hours} sa {mins} dk")
    } else {
        loc::t(loc::Key::StatsUptimeHoursFormat.args(&[&hours.to_string(), &format!("{mins:02}")]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gallery_tones_guards_low_contrast_widget_blue_overrides() {
        // Light mode: pale/near-white AccentBrush override falls back to readable LIGHT.widget_blue.
        assert_eq!(
            resolve_readable_widget_blue((235, 238, 244), false),
            opentaskbar_design::LIGHT.widget_blue
        );
        // Dark mode: near-black override falls back to readable DARK.widget_blue.
        assert_eq!(
            resolve_readable_widget_blue((24, 28, 36), true),
            opentaskbar_design::DARK.widget_blue
        );
        // Readable custom overrides and stock palette values stay intact.
        assert_eq!(
            resolve_readable_widget_blue((37, 99, 235), false),
            (37, 99, 235)
        );
        assert_eq!(
            resolve_readable_widget_blue((96, 165, 250), true),
            (96, 165, 250)
        );
        assert_eq!(
            resolve_readable_widget_blue(opentaskbar_design::LIGHT.widget_blue, false),
            opentaskbar_design::LIGHT.widget_blue
        );
        assert_eq!(
            resolve_readable_widget_blue(opentaskbar_design::DARK.widget_blue, true),
            opentaskbar_design::DARK.widget_blue
        );
    }
}
