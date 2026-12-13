use std::sync::{Arc, Mutex};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{
    DockSettings, StockMarketPeriod, parse_stock_market_instance_id, stock_market_instance_id,
};

use super::telemetry::{StockCandle, StockMarketCache, StockMarketSnapshot, StockMarketStatus};

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct StockMarketDisplay {
    pub symbol: String,
    pub exchange: String,
    pub price: Option<String>,
    pub last_trade: Option<String>,
    pub previous_close: Option<String>,
    pub change: Option<String>,
    pub change_positive: bool,
    pub freshness: Option<String>,
    pub smart_mid_source_time: Option<String>,
    pub last_trade_source_time: Option<String>,
    pub stale: bool,
    pub status_key: &'static str,
    pub period: StockMarketPeriod,
    pub candles: Vec<StockCandle>,
}

pub(crate) fn stock_market_display_from_shared(
    cache: &Arc<Mutex<StockMarketCache>>,
    settings: &DockSettings,
) -> StockMarketDisplay {
    let guard = match cache.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    stock_market_display(&guard, settings, false)
}

pub(crate) fn stock_market_flyout_display_from_shared(
    cache: &Arc<Mutex<StockMarketCache>>,
    settings: &DockSettings,
) -> StockMarketDisplay {
    let guard = match cache.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    stock_market_display(&guard, settings, true)
}

pub(crate) fn stock_market_display(
    cache: &StockMarketCache,
    settings: &DockSettings,
    include_candles: bool,
) -> StockMarketDisplay {
    build_stock_market_display(cache, settings, None, include_candles)
}

impl super::WidgetRuntime {
    /// Cache behind the Stock Market dock chip `id`: the original cache for the primary
    /// `stockmarket` chip, an independent per-symbol cache for `stockmarket:<SYMBOL>`.
    pub(crate) fn stock_market_cache_for(&self, id: &str) -> Arc<Mutex<StockMarketCache>> {
        if parse_stock_market_instance_id(id).is_none() {
            return Arc::clone(&self.stock_market);
        }
        self.stock_market_extra
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .cache_for(id)
    }

    pub(crate) fn stock_market_widget_display(
        &self,
        id: &str,
        settings: &DockSettings,
        include_candles: bool,
    ) -> StockMarketDisplay {
        let cache = self.stock_market_cache_for(id);
        let guard = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let fallback_symbol = settings.stock_market_symbol_for_widget(id);
        build_stock_market_display(
            &guard,
            settings,
            fallback_symbol.as_deref(),
            include_candles,
        )
    }

    /// Refreshes every configured Stock Market symbol and drops caches for removed symbols.
    pub(crate) fn refresh_stock_market_symbols(&self, settings: &DockSettings, force: bool) {
        let default_period = settings.stock_market_period();
        let primary = settings.stock_market_symbol();
        let primary_period = self.stock_market.lock().map_or(default_period, |cache| {
            if cache.symbol == primary {
                cache.period
            } else {
                default_period
            }
        });
        super::telemetry::refresh_stock_market(
            &self.stock_market,
            &primary,
            settings.stock_market_credential_revision(),
            settings.stock_market_refresh_minutes(),
            primary_period,
            force,
            false,
        );

        let extra = settings.stock_market_extra_symbols();
        let ids: Vec<String> = extra
            .iter()
            .map(|sym| stock_market_instance_id(sym))
            .collect();
        let mut caches_guard = self
            .stock_market_extra
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        caches_guard.retain_ids(&ids);
        let caches: Vec<_> = ids.iter().map(|id| caches_guard.cache_for(id)).collect();
        drop(caches_guard);
        for (sym, cache) in extra.iter().zip(caches) {
            let period = cache.lock().map_or(default_period, |guard| {
                if guard.symbol == *sym {
                    guard.period
                } else {
                    default_period
                }
            });
            super::telemetry::refresh_stock_market(
                &cache,
                sym,
                settings.stock_market_credential_revision(),
                settings.stock_market_refresh_minutes(),
                period,
                force,
                false,
            );
        }
    }
}

fn build_stock_market_display(
    cache: &StockMarketCache,
    settings: &DockSettings,
    fallback_symbol: Option<&str>,
    include_candles: bool,
) -> StockMarketDisplay {
    let snapshot = cache.snapshot.as_ref();
    let mut display = StockMarketDisplay {
        symbol: if cache.symbol.is_empty() {
            fallback_symbol.map_or_else(|| settings.stock_market_symbol(), str::to_owned)
        } else {
            cache.symbol.clone()
        },
        exchange: settings.stock_market_exchange(),
        status_key: status_key(cache.status),
        stale: matches!(
            cache.status,
            StockMarketStatus::Stale | StockMarketStatus::RateLimited
        ),
        period: if cache.symbol.is_empty() {
            settings.stock_market_period()
        } else {
            cache.period
        },
        ..StockMarketDisplay::default()
    };
    if let Some(snapshot) = snapshot {
        apply_snapshot(&mut display, snapshot, settings, include_candles);
    }
    display
}

fn apply_snapshot(
    display: &mut StockMarketDisplay,
    snapshot: &StockMarketSnapshot,
    settings: &DockSettings,
    include_candles: bool,
) {
    display.symbol.clone_from(&snapshot.symbol);
    display.price = Some(format_price(snapshot.smart_mid));
    display.last_trade = snapshot.last_trade.map(format_price);
    display.previous_close = snapshot.previous_close.map(format_price);
    display.change = snapshot.smart_mid_change_percent.map(format_stock_percent);
    display.change_positive = snapshot
        .smart_mid_change_percent
        .is_some_and(|change| change >= 0.0);
    display.smart_mid_source_time = Some(format_source_time(
        snapshot.smart_mid_updated_unix,
        settings,
    ));
    display.last_trade_source_time = snapshot
        .last_trade_updated_unix
        .map(|timestamp| format_source_time(timestamp, settings));
    display.freshness = Some(format_freshness(snapshot.smart_mid_updated_unix));
    if include_candles {
        display.candles.clone_from(&snapshot.candles);
    }
}

fn status_key(status: StockMarketStatus) -> &'static str {
    match status {
        StockMarketStatus::Idle | StockMarketStatus::Loading => "CryptoLoading",
        StockMarketStatus::Unconfigured => "StockMarketNotConfigured",
        StockMarketStatus::Available => "CryptoAvailable",
        StockMarketStatus::Stale => "CryptoStale",
        StockMarketStatus::InvalidSymbol => "StockMarketInvalidSymbol",
        StockMarketStatus::KeyRejected => "StockMarketKeyRejected",
        StockMarketStatus::EntitlementDenied => "StockMarketEntitlementDenied",
        StockMarketStatus::RateLimited => "StockMarketRateLimited",
        StockMarketStatus::NoData => "StockMarketNoData",
        StockMarketStatus::Failed => "StockMarketFailed",
    }
}

pub(crate) fn island_stock_list_enabled(settings: &DockSettings) -> bool {
    ["markets", "stockmarket"]
        .into_iter()
        .any(|id| super::island_quotes::island_quote_enabled(settings, id))
}

pub(crate) fn format_price(value: f64) -> String {
    if !value.is_finite() || value <= 0.0 {
        return "—".to_owned();
    }
    format!("${}", format_number(value, 2, true))
}

pub(crate) fn format_stock_percent(value: f64) -> String {
    if !value.is_finite() {
        return "—".to_owned();
    }
    let sign = if value >= 0.0 { "+" } else { "−" };
    loc::t_fmt(
        "Percent",
        &[&format!("{sign}{}", format_number(value.abs(), 2, false))],
    )
}

fn format_number(value: f64, decimals: usize, group: bool) -> String {
    let raw = format!("{value:.decimals$}");
    let (integer, fraction) = raw.split_once('.').unwrap_or((&raw, ""));
    let integer = if group {
        group_integer(integer)
    } else {
        integer.to_owned()
    };
    if fraction.is_empty() {
        integer
    } else {
        format!("{integer}{}{fraction}", decimal_separator())
    }
}

fn group_integer(value: &str) -> String {
    let separator = group_separator();
    let mut grouped = String::with_capacity(value.len() + value.len() / 3);
    for (index, digit) in value.chars().enumerate() {
        if index > 0 && (value.len() - index).is_multiple_of(3) {
            grouped.push(separator);
        }
        grouped.push(digit);
    }
    grouped
}

fn format_freshness(updated_unix: u64) -> String {
    let now = super::telemetry::now_unix_sec()
        .and_then(|timestamp| u64::try_from(timestamp).ok())
        .unwrap_or(updated_unix);
    let minutes = now.saturating_sub(updated_unix) / 60;
    loc::t_fmt("StockMarketDataAge", &[&minutes.to_string()])
}

fn format_source_time(timestamp: u64, settings: &DockSettings) -> String {
    let offset = if is_eastern_daylight_time(timestamp) {
        4 * 60 * 60
    } else {
        5 * 60 * 60
    };
    let eastern_timestamp = timestamp.saturating_sub(offset);
    let days = (eastern_timestamp / 86_400) as i64;
    let seconds = eastern_timestamp % 86_400;
    let (year, month, day) = civil_from_days(days);
    let date = super::telemetry::format_date_parts(year, month, day, settings.date_format);
    let time = format!("{:02}:{:02} ET", seconds / 3_600, (seconds / 60) % 60);
    loc::t_fmt("StockMarketSourceTime", &[&date, &time])
}

fn is_eastern_daylight_time(timestamp: u64) -> bool {
    let year = civil_from_days((timestamp / 86_400) as i64).0;
    let march_first = days_from_civil(year, 3, 1);
    let march_first_weekday = (march_first + 4).rem_euclid(7);
    let march_second_sunday = 1 + (7 - march_first_weekday) % 7 + 7;
    let november_first = days_from_civil(year, 11, 1);
    let november_first_weekday = (november_first + 4).rem_euclid(7);
    let november_first_sunday = 1 + (7 - november_first_weekday) % 7;
    let starts = (days_from_civil(year, 3, march_second_sunday) as u64)
        .saturating_mul(86_400)
        .saturating_add(7 * 3_600);
    let ends = (days_from_civil(year, 11, november_first_sunday) as u64)
        .saturating_mul(86_400)
        .saturating_add(6 * 3_600);
    (starts..ends).contains(&timestamp)
}

fn days_from_civil(year: i32, month: i64, day: i64) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_part = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_part + 2) / 5 + 1;
    let month = month_part + if month_part < 10 { 3 } else { -9 };
    let year = year + i64::from(month <= 2);
    (year as i32, month as u32, day as u32)
}

fn decimal_separator() -> char {
    if locale_uses_decimal_comma() {
        ','
    } else {
        '.'
    }
}

fn group_separator() -> char {
    let language = loc::language().to_ascii_lowercase();
    if ["fr", "pl", "ru", "uk"]
        .iter()
        .any(|prefix| language.starts_with(prefix))
    {
        '\u{202f}'
    } else if locale_uses_decimal_comma() {
        '.'
    } else {
        ','
    }
}

fn locale_uses_decimal_comma() -> bool {
    let language = loc::language().to_ascii_lowercase();
    ["de", "es", "fr", "it", "nl", "pl", "pt", "ru", "tr", "uk"]
        .iter()
        .any(|prefix| language.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_timestamp_uses_calendar_date_without_inventing_exchange_local_time() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
    }

    #[test]
    fn eastern_daylight_time_observes_both_transition_boundaries() {
        let daylight_start = (days_from_civil(2026, 3, 8) as u64) * 86_400 + 7 * 3_600;
        let standard_start = (days_from_civil(2026, 11, 1) as u64) * 86_400 + 6 * 3_600;
        assert!(!is_eastern_daylight_time(daylight_start - 1));
        assert!(is_eastern_daylight_time(daylight_start));
        assert!(is_eastern_daylight_time(standard_start - 1));
        assert!(!is_eastern_daylight_time(standard_start));
    }

    #[test]
    fn price_format_rejects_non_positive_values() {
        assert_eq!(format_price(0.0), "—");
        assert_eq!(format_price(f64::NAN), "—");
    }
}
