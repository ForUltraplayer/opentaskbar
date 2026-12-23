use std::sync::{Arc, Mutex};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{
    DockSettings, StockMarketPeriod, parse_stock_market_instance_id, stock_market_instance_id,
};

use super::telemetry::{StockCandle, StockMarketCache, StockMarketSnapshot, StockMarketStatus};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StockMarketDisplay {
    pub symbol: String,
    pub exchange: String,
    pub currency: Option<String>,
    pub price: Option<String>,
    pub last_trade: Option<String>,
    pub previous_close: Option<String>,
    pub change: Option<String>,
    /// Unrounded value behind `change`.
    pub change_percent: Option<f64>,
    pub change_positive: bool,
    pub freshness: Option<String>,
    pub stale: bool,
    pub status_key: &'static str,
    pub period: StockMarketPeriod,
    pub candles: Vec<StockCandle>,
}

pub fn stock_market_display_from_shared(
    cache: &Arc<Mutex<StockMarketCache>>,
    settings: &DockSettings,
) -> StockMarketDisplay {
    let guard = match cache.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    stock_market_display(&guard, settings, false)
}

pub fn stock_market_display(
    cache: &StockMarketCache,
    settings: &DockSettings,
    include_candles: bool,
) -> StockMarketDisplay {
    build_stock_market_display(cache, settings, None, include_candles)
}

impl super::WidgetRuntime {
    /// Cache behind the Stock Market dock chip `id`: the original cache for the primary
    /// `stockmarket` chip, an independent per-symbol cache for `stockmarket:<SYMBOL>`.
    pub fn stock_market_cache_for(&self, id: &str) -> Arc<Mutex<StockMarketCache>> {
        if parse_stock_market_instance_id(id).is_none() {
            return Arc::clone(&self.stock_market);
        }
        self.stock_market_extra
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .cache_for(id)
    }

    pub fn stock_market_widget_display(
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
    pub fn refresh_stock_market_symbols(&self, settings: &DockSettings, force: bool) {
        let default_period = settings.stock_market_period();
        let exchange = settings.stock_market_exchange();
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
            &exchange,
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
                &exchange,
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
        apply_snapshot(&mut display, snapshot, include_candles);
    }
    display
}

fn apply_snapshot(
    display: &mut StockMarketDisplay,
    snapshot: &StockMarketSnapshot,
    include_candles: bool,
) {
    let currency = snapshot.currency.as_deref();
    display.symbol.clone_from(&snapshot.symbol);
    display.currency.clone_from(&snapshot.currency);
    display.price = Some(format_price_with_currency(snapshot.smart_mid, currency));
    display.last_trade = snapshot
        .last_trade
        .map(|value| format_price_with_currency(value, currency));
    display.previous_close = snapshot
        .previous_close
        .map(|value| format_price_with_currency(value, currency));
    display.change = snapshot.smart_mid_change_percent.map(format_stock_percent);
    display.change_percent = snapshot.smart_mid_change_percent;
    display.change_positive = snapshot
        .smart_mid_change_percent
        .is_some_and(|change| change >= 0.0);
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

pub fn island_stock_list_enabled(settings: &DockSettings) -> bool {
    ["markets", "stockmarket"]
        .into_iter()
        .any(|id| super::island_quotes::island_quote_enabled(settings, id))
}

pub fn format_price(value: f64) -> String {
    format_price_with_currency(value, None)
}

pub fn format_price_with_currency(value: f64, currency: Option<&str>) -> String {
    if !value.is_finite() || value <= 0.0 {
        return "—".to_owned();
    }
    let formatted = format_number(value, 2, true);
    let normalized = currency
        .map(str::trim)
        .filter(|code| !code.is_empty())
        .map(str::to_ascii_uppercase);
    match normalized.as_deref() {
        None | Some("USD") => format!("${formatted}"),
        Some("TRY") => format!("₺{formatted}"),
        Some("EUR") => format!("€{formatted}"),
        Some("GBP") => format!("£{formatted}"),
        Some("JPY" | "CNY") => format!("¥{formatted}"),
        Some(code) => format!("{code} {formatted}"),
    }
}

pub fn format_stock_percent(value: f64) -> String {
    if !value.is_finite() {
        return "—".to_owned();
    }
    let sign = if value >= 0.0 { "+" } else { "−" };
    let percent = loc::t(loc::Key::Percent.arg(&format_number(value.abs(), 2, false)));
    format!("{sign}{percent}")
}

pub(crate) fn format_number(value: f64, decimals: usize, group: bool) -> String {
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
    loc::t(loc::Key::StockMarketDataAge.arg(&minutes.to_string()))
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
    if ["bg", "fr", "pl", "ru", "sv", "uk"]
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
    [
        "bg", "de", "es", "fr", "id", "it", "nl", "pl", "pt", "ru", "sr", "sv", "tr", "uk",
    ]
    .iter()
    .any(|prefix| language.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn price_format_rejects_non_positive_values() {
        assert_eq!(format_price(0.0), "—");
        assert_eq!(format_price(f64::NAN), "—");
        assert_eq!(format_price_with_currency(-5.0, Some("TRY")), "—");
    }

    #[test]
    fn price_format_uses_currency_symbol_or_code() {
        let num = format_number(310.5, 2, true);
        assert_eq!(
            format_price_with_currency(310.5, Some("TRY")),
            format!("₺{num}")
        );
        assert_eq!(
            format_price_with_currency(310.5, Some("try")),
            format!("₺{num}")
        );
        assert_eq!(
            format_price_with_currency(310.5, Some("EUR")),
            format!("€{num}")
        );
        assert_eq!(
            format_price_with_currency(310.5, Some("USD")),
            format!("${num}")
        );
        assert_eq!(format_price_with_currency(310.5, None), format!("${num}"));
        assert_eq!(
            format_price_with_currency(310.5, Some("GBP")),
            format!("£{num}")
        );
        assert_eq!(
            format_price_with_currency(310.5, Some("JPY")),
            format!("¥{num}")
        );
        assert_eq!(
            format_price_with_currency(310.5, Some("CNY")),
            format!("¥{num}")
        );
        assert_eq!(
            format_price_with_currency(310.5, Some("CHF")),
            format!("CHF {num}")
        );
    }

    #[test]
    fn apply_snapshot_propagates_currency_to_all_price_fields() {
        let snapshot = StockMarketSnapshot {
            symbol: "THYAO".to_owned(),
            currency: Some("TRY".to_owned()),
            smart_mid: 310.5,
            list: Vec::new(),
            smart_mid_change_percent: Some(2.5),
            previous_close: Some(302.9),
            smart_mid_updated_unix: 1_700_000_100,
            last_trade: Some(310.75),
            last_trade_updated_unix: Some(1_700_000_100),
            candles: Vec::new(),
            retrieved_at_unix: 1_700_000_101,
        };
        let mut display = StockMarketDisplay::default();
        apply_snapshot(&mut display, &snapshot, false);
        assert_eq!(display.currency.as_deref(), Some("TRY"));
        assert!(display.price.as_deref().is_some_and(|p| p.starts_with('₺')));
        assert!(
            display
                .last_trade
                .as_deref()
                .is_some_and(|p| p.starts_with('₺'))
        );
        assert!(
            display
                .previous_close
                .as_deref()
                .is_some_and(|p| p.starts_with('₺'))
        );
    }
}
