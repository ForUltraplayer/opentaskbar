use crate::telemetry::*;
use opentaskbar_core::settings::{
    StockMarketPeriod, is_us_stock_exchange, stock_exchange_yahoo_suffix,
};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MARKET_DATA_HOST: &str = "api.marketdata.app";
const YAHOO_FINANCE_HOST: &str = "query1.finance.yahoo.com";
const SEC_TICKERS_HOST: &str = "www.sec.gov";
const SEC_TICKERS_PATH: &str = "/files/company_tickers.json";
const SEC_USER_AGENT: &str = concat!(
    "OpenTaskbar/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/alztrk/opentaskbar)"
);
const MAX_STOCK_CATALOG_ENTRIES: usize = 150;
const MARKET_DATA_USER_AGENT: &str = concat!("OpenTaskbar/", env!("CARGO_PKG_VERSION"));
pub const STOCK_MARKET_API_KEY_SECRET: &str = "api-key:marketdata";
const MAX_MARKET_DATA_RESPONSE_BYTES: usize = 1_048_576;
const MAX_STOCK_CANDLES: usize = 400;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StockMarketStatus {
    #[default]
    Idle,
    Unconfigured,
    Loading,
    Available,
    Stale,
    InvalidSymbol,
    KeyRejected,
    EntitlementDenied,
    RateLimited,
    NoData,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StockCandle {
    pub timestamp_unix: u64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StockListQuote {
    pub symbol: String,
    pub price: f64,
    pub change_percent: Option<f64>,
}

/// Independent caches of additional Stock Market symbols, keyed by their dock widget ID
/// (`stockmarket:NVDA`).
#[derive(Debug, Default)]
pub struct StockMarketCaches {
    caches: std::collections::BTreeMap<String, Arc<Mutex<StockMarketCache>>>,
}

impl StockMarketCaches {
    pub fn cache_for(&mut self, id: &str) -> Arc<Mutex<StockMarketCache>> {
        Arc::clone(self.caches.entry(id.to_ascii_lowercase()).or_default())
    }

    pub fn retain_ids(&mut self, ids: &[String]) {
        self.caches
            .retain(|key, _| ids.iter().any(|id| id.eq_ignore_ascii_case(key)));
    }

    pub fn clear(&mut self) {
        self.caches.clear();
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StockMarketSnapshot {
    pub symbol: String,
    pub currency: Option<String>,
    pub smart_mid: f64,
    pub list: Vec<StockListQuote>,
    pub smart_mid_change_percent: Option<f64>,
    pub previous_close: Option<f64>,
    pub smart_mid_updated_unix: u64,
    pub last_trade: Option<f64>,
    pub last_trade_updated_unix: Option<u64>,
    pub candles: Vec<StockCandle>,
    pub retrieved_at_unix: u64,
}

#[derive(Clone, Debug)]
pub struct StockMarketCache {
    pub symbol: String,
    pub exchange: String,
    pub period: StockMarketPeriod,
    pub snapshot: Option<StockMarketSnapshot>,
    pub status: StockMarketStatus,
    pub loading: bool,
    last_success: Option<Instant>,
    retry_at: Option<Instant>,
    failures: u8,
    generation: u64,
    credential_revision: u32,
}

impl Default for StockMarketCache {
    fn default() -> Self {
        Self {
            symbol: String::new(),
            exchange: String::new(),
            period: StockMarketPeriod::Day,
            snapshot: None,
            status: StockMarketStatus::Idle,
            loading: false,
            last_success: None,
            retry_at: None,
            failures: 0,
            generation: 0,
            credential_revision: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum StockMarketFetchError {
    Unconfigured,
    InvalidKey,
    EntitlementDenied,
    RateLimited(Option<u32>),
    NoData,
    Failed,
}

struct StockMarketRefreshRequest<'a> {
    symbol: &'a str,
    exchange: &'a str,
    credential_revision: u32,
    refresh_minutes: u32,
    period: StockMarketPeriod,
    force: bool,
    include_list: bool,
}

/// Reads stock market data when the widget is enabled and refresh is due.
/// US exchanges use MarketData.app when an API key is configured; all other exchanges
/// (and unconfigured US lookups) use Yahoo Finance without requiring an API key.
#[allow(clippy::too_many_arguments)]
pub fn refresh_stock_market(
    cache: &Arc<Mutex<StockMarketCache>>,
    symbol: &str,
    exchange: &str,
    credential_revision: u32,
    refresh_minutes: u32,
    period: StockMarketPeriod,
    force: bool,
    include_list: bool,
) {
    let exchange_owned = exchange.trim().to_ascii_uppercase();
    refresh_stock_market_with(
        cache,
        StockMarketRefreshRequest {
            symbol,
            exchange: &exchange_owned,
            credential_revision,
            refresh_minutes,
            period,
            force,
            include_list,
        },
        move |symbol, exchange, period| {
            fetch_stock_market_snapshot(symbol, exchange, period, include_list)
        },
        spawn_named,
    );
}

fn refresh_stock_market_with<F, S>(
    cache: &Arc<Mutex<StockMarketCache>>,
    request: StockMarketRefreshRequest<'_>,
    fetch: F,
    spawn: S,
) where
    F: FnOnce(
            String,
            String,
            StockMarketPeriod,
        ) -> Result<StockMarketSnapshot, StockMarketFetchError>
        + Send
        + 'static,
    S: FnOnce(String, Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()>,
{
    let Some(symbol) = normalize_stock_symbol(request.symbol) else {
        if let Ok(mut guard) = cache.lock() {
            clear_stock_market_cache(&mut guard);
            guard.status = StockMarketStatus::InvalidSymbol;
        }
        return;
    };
    let exchange = request.exchange.trim().to_ascii_uppercase();

    let now = Instant::now();
    let generation = {
        let Ok(mut guard) = cache.lock() else {
            return;
        };
        if guard.symbol != symbol
            || guard.exchange != exchange
            || guard.period != request.period
            || guard.credential_revision != request.credential_revision
        {
            clear_stock_market_cache(&mut guard);
            guard.symbol.clone_from(&symbol);
            guard.exchange.clone_from(&exchange);
            guard.period = request.period;
            guard.credential_revision = request.credential_revision;
        }
        let interval = Duration::from_secs(u64::from(request.refresh_minutes.clamp(15, 60)) * 60);
        let retry_due = guard.retry_at.is_some_and(|retry_at| now >= retry_at);
        let retry_blocked = guard.retry_at.is_some_and(|retry_at| now < retry_at);
        let list_needed = request.include_list
            && guard
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.list.is_empty());
        let refresh_due = guard.retry_at.is_none()
            && (list_needed
                || guard
                    .last_success
                    .is_none_or(|last_success| now.duration_since(last_success) >= interval));
        if guard.loading || retry_blocked || (!request.force && !retry_due && !refresh_due) {
            return;
        }
        guard.loading = true;
        if guard.snapshot.is_none() {
            guard.status = StockMarketStatus::Loading;
        }
        guard.generation
    };

    let worker_cache = Arc::clone(cache);
    let worker_symbol = symbol.clone();
    let worker_exchange = exchange.clone();
    let worker_period = request.period;
    let work = Box::new(move || {
        let result = fetch(worker_symbol.clone(), worker_exchange, worker_period);
        complete_stock_market_fetch(
            &worker_cache,
            generation,
            &worker_symbol,
            worker_period,
            result,
            Instant::now(),
        );
    });
    if spawn("opentaskbar-stock-market".to_owned(), work).is_err() {
        complete_stock_market_fetch(
            cache,
            generation,
            &symbol,
            request.period,
            Err(StockMarketFetchError::Failed),
            Instant::now(),
        );
    }
}

pub fn clear_stock_market_cache(cache: &mut StockMarketCache) {
    cache.generation = cache.generation.wrapping_add(1);
    cache.symbol.clear();
    cache.exchange.clear();
    cache.period = StockMarketPeriod::Day;
    cache.snapshot = None;
    cache.status = StockMarketStatus::Idle;
    cache.loading = false;
    cache.last_success = None;
    cache.retry_at = None;
    cache.failures = 0;
}

fn complete_stock_market_fetch(
    cache: &Arc<Mutex<StockMarketCache>>,
    generation: u64,
    symbol: &str,
    period: StockMarketPeriod,
    result: Result<StockMarketSnapshot, StockMarketFetchError>,
    now: Instant,
) {
    let Ok(mut guard) = cache.lock() else {
        return;
    };
    if guard.generation != generation || guard.symbol != symbol || guard.period != period {
        return;
    }
    guard.loading = false;
    match result {
        Ok(snapshot) => {
            let has_prices = snapshot.smart_mid.is_finite()
                && snapshot.smart_mid > 0.0
                && snapshot.smart_mid_updated_unix > 0;
            if !has_prices {
                record_stock_market_failure(&mut guard, StockMarketFetchError::NoData, now);
                return;
            }
            guard.status = StockMarketStatus::Available;
            guard.snapshot = Some(snapshot);
            guard.last_success = Some(now);
            guard.retry_at = None;
            guard.failures = 0;
        }
        Err(error) => record_stock_market_failure(&mut guard, error, now),
    }
}

fn record_stock_market_failure(
    cache: &mut StockMarketCache,
    error: StockMarketFetchError,
    now: Instant,
) {
    cache.failures = cache.failures.saturating_add(1);
    let backoff = 2_u64
        .saturating_pow(u32::from(cache.failures.saturating_sub(1)))
        .min(15);
    let has_snapshot = cache.snapshot.is_some();
    match error {
        StockMarketFetchError::Unconfigured => {
            cache.snapshot = None;
            cache.status = StockMarketStatus::Unconfigured;
            cache.retry_at = Some(now + Duration::from_mins(5));
        }
        StockMarketFetchError::InvalidKey => {
            cache.snapshot = None;
            cache.status = StockMarketStatus::KeyRejected;
            cache.retry_at = Some(now + Duration::from_hours(1));
        }
        StockMarketFetchError::EntitlementDenied => {
            cache.snapshot = None;
            cache.status = StockMarketStatus::EntitlementDenied;
            cache.retry_at = Some(now + Duration::from_hours(1));
        }
        StockMarketFetchError::NoData => {
            cache.snapshot = None;
            cache.status = StockMarketStatus::NoData;
            cache.retry_at = Some(now + Duration::from_secs(backoff * 60));
        }
        StockMarketFetchError::RateLimited(retry_after) => {
            cache.status = StockMarketStatus::RateLimited;
            cache.retry_at = Some(
                now + Duration::from_secs(u64::from(retry_after.unwrap_or(300).clamp(60, 3600))),
            );
        }
        StockMarketFetchError::Failed => {
            cache.status = if has_snapshot {
                StockMarketStatus::Stale
            } else {
                StockMarketStatus::Failed
            };
            cache.retry_at = Some(now + Duration::from_secs(backoff * 60));
        }
    }
}

pub(crate) fn yahoo_symbol_for_exchange(symbol: &str, exchange: &str) -> String {
    let trimmed = symbol.trim().to_ascii_uppercase();
    if trimmed.contains('.') {
        return trimmed;
    }
    let suffix = stock_exchange_yahoo_suffix(exchange);
    if suffix.is_empty() {
        trimmed
    } else {
        format!("{trimmed}{suffix}")
    }
}

fn yahoo_chart_params(period: StockMarketPeriod) -> (&'static str, &'static str) {
    match period {
        StockMarketPeriod::Day => ("1d", "15m"),
        StockMarketPeriod::Week => ("5d", "60m"),
        StockMarketPeriod::Month => ("1mo", "1d"),
        StockMarketPeriod::Year => ("1y", "1d"),
    }
}

fn fetch_yahoo_stock_market_snapshot(
    symbol: &str,
    exchange: &str,
    period: StockMarketPeriod,
) -> Result<StockMarketSnapshot, StockMarketFetchError> {
    let yahoo_symbol = yahoo_symbol_for_exchange(symbol, exchange);
    let (range, interval) = yahoo_chart_params(period);
    let path = format!(
        "/v8/finance/chart/{yahoo_symbol}?range={range}&interval={interval}&includePrePost=false"
    );
    let (status, body, retry_after) = winhttp_json(
        "GET",
        YAHOO_FINANCE_HOST,
        &path,
        &[("User-Agent", MARKET_DATA_USER_AGENT)],
        None,
    )
    .ok_or(StockMarketFetchError::Failed)?;
    if body.len() > MAX_MARKET_DATA_RESPONSE_BYTES {
        return Err(StockMarketFetchError::Failed);
    }
    match status {
        200 => {}
        404 => return Err(StockMarketFetchError::NoData),
        429 => return Err(StockMarketFetchError::RateLimited(retry_after)),
        _ => return Err(StockMarketFetchError::Failed),
    }
    let json: Value = serde_json::from_str(&body).map_err(|_| StockMarketFetchError::Failed)?;
    parse_yahoo_stock_chart_json(&json, symbol)
}

fn parse_yahoo_stock_chart_json(
    json: &Value,
    symbol: &str,
) -> Result<StockMarketSnapshot, StockMarketFetchError> {
    let result = json
        .get("chart")
        .and_then(|c| c.get("result"))
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .ok_or(StockMarketFetchError::NoData)?;
    let meta = result.get("meta").ok_or(StockMarketFetchError::NoData)?;
    let currency = meta
        .get("currency")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|code| !code.is_empty())
        .map(str::to_ascii_uppercase);
    let price = meta
        .get("regularMarketPrice")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v > 0.0)
        .ok_or(StockMarketFetchError::NoData)?;
    let previous_close = meta
        .get("chartPreviousClose")
        .or_else(|| meta.get("previousClose"))
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v > 0.0);
    let change_percent = previous_close.map(|prev| ((price - prev) / prev) * 100.0);
    let updated_unix = meta
        .get("regularMarketTime")
        .and_then(Value::as_u64)
        .unwrap_or_else(unix_now_secs);

    let mut candles = Vec::new();
    if let (Some(timestamps), Some(quote)) = (
        result.get("timestamp").and_then(Value::as_array),
        result
            .get("indicators")
            .and_then(|i| i.get("quote"))
            .and_then(Value::as_array)
            .and_then(|q| q.first()),
    ) {
        let opens = quote.get("open").and_then(Value::as_array);
        let highs = quote.get("high").and_then(Value::as_array);
        let lows = quote.get("low").and_then(Value::as_array);
        let closes = quote.get("close").and_then(Value::as_array);
        if let (Some(opens), Some(highs), Some(lows), Some(closes)) = (opens, highs, lows, closes) {
            for (idx, ts) in timestamps.iter().enumerate() {
                let (Some(t), Some(o), Some(h), Some(l), Some(c)) = (
                    ts.as_u64(),
                    opens.get(idx).and_then(Value::as_f64),
                    highs.get(idx).and_then(Value::as_f64),
                    lows.get(idx).and_then(Value::as_f64),
                    closes.get(idx).and_then(Value::as_f64),
                ) else {
                    continue;
                };
                if o.is_finite() && h.is_finite() && l.is_finite() && c.is_finite() {
                    candles.push(StockCandle {
                        timestamp_unix: t,
                        open: o,
                        high: h,
                        low: l,
                        close: c,
                    });
                }
            }
        }
    }
    if candles.len() > MAX_STOCK_CANDLES {
        let start = candles.len() - MAX_STOCK_CANDLES;
        candles.drain(..start);
    }

    Ok(StockMarketSnapshot {
        symbol: symbol.to_owned(),
        currency,
        list: Vec::new(),
        smart_mid: price,
        smart_mid_change_percent: change_percent,
        previous_close,
        smart_mid_updated_unix: updated_unix,
        last_trade: Some(price),
        last_trade_updated_unix: Some(updated_unix),
        candles,
        retrieved_at_unix: unix_now_secs(),
    })
}

fn fetch_stock_market_snapshot(
    symbol: String,
    exchange: String,
    period: StockMarketPeriod,
    _include_list: bool,
) -> Result<StockMarketSnapshot, StockMarketFetchError> {
    let api_key =
        read_dpapi_secret(STOCK_MARKET_API_KEY_SECRET).filter(|key| !key.trim().is_empty());
    if !is_us_stock_exchange(&exchange) || api_key.is_none() {
        return fetch_yahoo_stock_market_snapshot(&symbol, &exchange, period);
    }
    let api_key = api_key.ok_or(StockMarketFetchError::Unconfigured)?;
    let path = format!("/v1/stocks/prices/{symbol}/");
    let prices = request_market_data(&path, &api_key)?;
    let list = Vec::new();
    let smart_mid = parse_stock_price(&prices, &symbol)?;
    let quotes = request_market_data(&format!("/v1/stocks/quotes/{symbol}/"), &api_key)?;
    let quote = parse_stock_quote(&quotes, &symbol)?;
    let candle_path = stock_candle_path(&symbol, period);
    let candle_response = request_market_data(&candle_path, &api_key)?;
    let candles = parse_stock_candles(&candle_response)?;
    let previous_close = smart_mid
        .change
        .map(|change| smart_mid.mid - change)
        .filter(|close| close.is_finite() && *close > 0.0);
    Ok(StockMarketSnapshot {
        symbol,
        currency: Some("USD".to_owned()),
        list,
        smart_mid: smart_mid.mid,
        smart_mid_change_percent: smart_mid.change_percent,
        previous_close,
        smart_mid_updated_unix: smart_mid.updated_unix,
        last_trade: quote.last,
        last_trade_updated_unix: quote.updated_unix,
        candles,
        retrieved_at_unix: unix_now_secs(),
    })
}

fn request_market_data(path: &str, api_key: &str) -> Result<Value, StockMarketFetchError> {
    let authorization = format!("Bearer {api_key}");
    let (status, body, retry_after) = winhttp_json(
        "GET",
        MARKET_DATA_HOST,
        path,
        &[
            ("Authorization", authorization.as_str()),
            ("User-Agent", MARKET_DATA_USER_AGENT),
        ],
        None,
    )
    .ok_or(StockMarketFetchError::Failed)?;
    if body.len() > MAX_MARKET_DATA_RESPONSE_BYTES {
        return Err(StockMarketFetchError::Failed);
    }
    classify_market_data_status(status, retry_after)?;
    serde_json::from_str(&body).map_err(|_| StockMarketFetchError::Failed)
}

fn classify_market_data_status(
    status: u32,
    retry_after: Option<u32>,
) -> Result<(), StockMarketFetchError> {
    match status {
        200 | 203 => Ok(()),
        204 | 404 => Err(StockMarketFetchError::NoData),
        401 => Err(StockMarketFetchError::InvalidKey),
        402 | 403 => Err(StockMarketFetchError::EntitlementDenied),
        429 => Err(StockMarketFetchError::RateLimited(retry_after)),
        _ => Err(StockMarketFetchError::Failed),
    }
}

#[derive(Debug, PartialEq)]
struct StockPriceFields {
    mid: f64,
    change: Option<f64>,
    change_percent: Option<f64>,
    updated_unix: u64,
}

fn parse_stock_price(
    value: &Value,
    expected_symbol: &str,
) -> Result<StockPriceFields, StockMarketFetchError> {
    let index = response_symbol_index(value, expected_symbol)?;
    let mid = number_at(value, "mid", index).filter(|price| *price > 0.0 && price.is_finite());
    let updated_unix = integer_at(value, "updated", index).filter(|time| *time > 0);
    let (Some(mid), Some(updated_unix)) = (mid, updated_unix) else {
        return Err(StockMarketFetchError::NoData);
    };
    Ok(StockPriceFields {
        mid,
        change: number_at(value, "change", index).filter(|change| change.is_finite()),
        change_percent: number_at(value, "changepct", index)
            .filter(|change| change.is_finite())
            .map(|change| change * 100.0),
        updated_unix,
    })
}

struct StockQuoteFields {
    last: Option<f64>,
    updated_unix: Option<u64>,
}

fn parse_stock_quote(
    value: &Value,
    expected_symbol: &str,
) -> Result<StockQuoteFields, StockMarketFetchError> {
    let index = response_symbol_index(value, expected_symbol)?;
    let last = number_at(value, "last", index).filter(|price| *price > 0.0 && price.is_finite());
    let updated_unix = integer_at(value, "updated", index).filter(|time| *time > 0);
    Ok(StockQuoteFields {
        last,
        updated_unix: last.and(updated_unix),
    })
}

fn parse_stock_candles(value: &Value) -> Result<Vec<StockCandle>, StockMarketFetchError> {
    match value.get("s").and_then(Value::as_str) {
        Some("no_data") => return Ok(Vec::new()),
        Some("ok") => {}
        _ => return Err(StockMarketFetchError::NoData),
    }
    let timestamps = value
        .get("t")
        .and_then(Value::as_array)
        .ok_or(StockMarketFetchError::NoData)?;
    let opens = value
        .get("o")
        .and_then(Value::as_array)
        .ok_or(StockMarketFetchError::NoData)?;
    let highs = value
        .get("h")
        .and_then(Value::as_array)
        .ok_or(StockMarketFetchError::NoData)?;
    let lows = value
        .get("l")
        .and_then(Value::as_array)
        .ok_or(StockMarketFetchError::NoData)?;
    let closes = value
        .get("c")
        .and_then(Value::as_array)
        .ok_or(StockMarketFetchError::NoData)?;
    let count = timestamps
        .len()
        .min(opens.len())
        .min(highs.len())
        .min(lows.len())
        .min(closes.len())
        .min(MAX_STOCK_CANDLES);
    let mut candles = Vec::with_capacity(count);
    for index in 0..count {
        let Some(timestamp_unix) = json_u64(&timestamps[index]) else {
            continue;
        };
        let (Some(open), Some(high), Some(low), Some(close)) = (
            json_f64(&opens[index]),
            json_f64(&highs[index]),
            json_f64(&lows[index]),
            json_f64(&closes[index]),
        ) else {
            continue;
        };
        if timestamp_unix == 0
            || ![open, high, low, close].into_iter().all(f64::is_finite)
            || low <= 0.0
            || high < low
            || open < low
            || open > high
            || close < low
            || close > high
        {
            continue;
        }
        candles.push(StockCandle {
            timestamp_unix,
            open,
            high,
            low,
            close,
        });
    }
    if candles.is_empty() {
        return Err(StockMarketFetchError::NoData);
    }
    Ok(candles)
}

fn response_symbol_index(
    value: &Value,
    expected_symbol: &str,
) -> Result<usize, StockMarketFetchError> {
    match value.get("s").and_then(Value::as_str) {
        Some("no_data") => return Err(StockMarketFetchError::NoData),
        Some("ok") => {}
        _ => return Err(StockMarketFetchError::NoData),
    }
    value
        .get("symbol")
        .and_then(Value::as_array)
        .and_then(|symbols| {
            symbols.iter().position(|symbol| {
                symbol
                    .as_str()
                    .is_some_and(|symbol| symbol.eq_ignore_ascii_case(expected_symbol))
            })
        })
        .ok_or(StockMarketFetchError::NoData)
}

fn number_at(value: &Value, key: &str, index: usize) -> Option<f64> {
    value.get(key)?.as_array()?.get(index).and_then(json_f64)
}

fn integer_at(value: &Value, key: &str, index: usize) -> Option<u64> {
    value.get(key)?.as_array()?.get(index).and_then(json_u64)
}

fn json_f64(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str()?.parse().ok())
}

fn json_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|number| u64::try_from(number).ok()))
        .or_else(|| value.as_str()?.parse().ok())
}

fn stock_candle_path(symbol: &str, period: StockMarketPeriod) -> String {
    let now = unix_now_secs();
    let (range_seconds, resolution, adjustment) = match period {
        StockMarketPeriod::Day => (86_400, "15", ""),
        StockMarketPeriod::Week => (7 * 86_400, "60", ""),
        StockMarketPeriod::Month => (30 * 86_400, "D", "&adjustdividends=false"),
        StockMarketPeriod::Year => (365 * 86_400, "D", "&adjustdividends=false"),
    };
    let from = now.saturating_sub(range_seconds);
    format!("/v1/stocks/candles/{resolution}/{symbol}/?from={from}&to={now}{adjustment}")
}

fn normalize_stock_symbol(value: &str) -> Option<String> {
    let symbol = value.trim().to_ascii_uppercase();
    (!symbol.is_empty()
        && symbol.len() <= 10
        && symbol
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-')))
    .then_some(symbol)
}

/// Curated zero-network BIST (Borsa Istanbul) ticker catalog.
pub const BIST_CURATED_CATALOG: &[(&str, &str)] = &[
    ("XU100", "BIST 100 Endeksi"),
    ("THYAO", "Türk Hava Yolları"),
    ("ASELS", "Aselsan"),
    ("GARAN", "Garanti BBVA"),
    ("AKBNK", "Akbank"),
    ("YKBNK", "Yapı Kredi"),
    ("ISCTR", "İş Bankası C"),
    ("KCHOL", "Koç Holding"),
    ("SAHOL", "Sabancı Holding"),
    ("TUPRS", "Tüpraş"),
    ("BIMAS", "BİM"),
    ("SISE", "Şişecam"),
    ("EREGL", "Ereğli Demir Çelik"),
    ("FROTO", "Ford Otosan"),
    ("TCELL", "Turkcell"),
    ("TTKOM", "Türk Telekom"),
    ("PETKM", "Petkim"),
    ("PGSUS", "Pegasus"),
    ("MGROS", "Migros"),
    ("ENKAI", "Enka İnşaat"),
    ("TOASO", "Tofaş"),
    ("ARCLK", "Arçelik"),
    ("SASA", "SASA Polyester"),
    ("KOZAL", "Koza Altın"),
];

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StockSymbolEntry {
    pub symbol: String,
    pub name: String,
}

fn bist_catalog_entries() -> Vec<StockSymbolEntry> {
    BIST_CURATED_CATALOG
        .iter()
        .map(|(symbol, name)| StockSymbolEntry {
            symbol: (*symbol).to_owned(),
            name: (*name).to_owned(),
        })
        .collect()
}

/// Returns whether `symbol` is in the curated BIST catalog.
#[must_use]
pub fn is_bist_curated_symbol(symbol: &str) -> bool {
    let trimmed = symbol.trim();
    BIST_CURATED_CATALOG
        .iter()
        .any(|(code, _)| code.eq_ignore_ascii_case(trimmed))
}

/// Normalizes a user-entered ticker for `exchange`.
/// When `BIST` is selected, a trailing `.IS` suffix is stripped so canonical
/// symbols like `THYAO` are stored while Yahoo requests append `.IS`.
#[must_use]
pub fn normalize_stock_symbol_for_exchange(value: &str, exchange: &str) -> Option<String> {
    let symbol = opentaskbar_core::settings::normalized_stock_symbol(value)?;
    if exchange.trim().eq_ignore_ascii_case("BIST")
        && let Some(stripped) = symbol.strip_suffix(".IS")
    {
        return (!stripped.is_empty()).then(|| stripped.to_owned());
    }
    Some(symbol)
}

/// Returns a replacement default ticker when switching to `new_exchange` and
/// `current_symbol` does not belong to that exchange (`NASDAQ -> BIST` picks
/// `THYAO`, `BIST -> NASDAQ` picks `AAPL`).
#[must_use]
pub fn default_symbol_for_exchange_switch(
    current_symbol: &str,
    new_exchange: &str,
) -> Option<&'static str> {
    let exchange = new_exchange.trim().to_ascii_uppercase();
    let symbol = current_symbol.trim().to_ascii_uppercase();
    if exchange == "BIST" {
        let canonical = symbol.strip_suffix(".IS").unwrap_or(&symbol);
        return (!is_bist_curated_symbol(canonical)).then_some("THYAO");
    }
    if is_us_stock_exchange(&exchange) {
        let is_bist = symbol.strip_suffix(".IS").is_some() || is_bist_curated_symbol(&symbol);
        return is_bist.then_some("AAPL");
    }
    None
}

/// Returns the symbol catalog for `exchange`:
/// - `BIST`: instant zero-network 24-ticker curated catalog.
/// - U.S. exchanges: live SEC EDGAR catalog snapshot.
/// - Other exchanges: empty ready list (configured and custom tickers stay available).
#[must_use]
pub fn stock_symbol_catalog_for_exchange(
    exchange: &str,
) -> (SymbolCatalogStatus, Vec<StockSymbolEntry>) {
    let normalized = exchange.trim().to_ascii_uppercase();
    if normalized == "BIST" {
        return (SymbolCatalogStatus::Ready, bist_catalog_entries());
    }
    if is_us_stock_exchange(&normalized) {
        return stock_symbol_catalog_snapshot();
    }
    (SymbolCatalogStatus::Ready, Vec::new())
}

#[derive(Default)]
struct StockSymbolCatalogState {
    status: SymbolCatalogStatus,
    entries: Vec<StockSymbolEntry>,
}

static STOCK_SYMBOL_CATALOG: std::sync::OnceLock<Mutex<StockSymbolCatalogState>> =
    std::sync::OnceLock::new();

const MAX_STOCK_CATALOG_CACHE_BYTES: usize = 4 * 1024 * 1024;

fn stock_catalog_cache_path() -> std::path::PathBuf {
    catalog_cache_path("stock-catalog.json")
}

/// Returns the live stock ticker catalog fetched from SEC EDGAR (zero hardcoded fallback).
#[must_use]
pub fn stock_symbol_catalog_snapshot() -> (SymbolCatalogStatus, Vec<StockSymbolEntry>) {
    let lock = STOCK_SYMBOL_CATALOG.get_or_init(|| Mutex::new(StockSymbolCatalogState::default()));
    let guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    (guard.status, guard.entries.clone())
}

/// Starts a one-shot background HTTPS fetch of the SEC US public company ticker
/// catalog the first time the Stock Market settings drawer opens.
pub fn ensure_stock_symbol_catalog_loaded() {
    let lock = STOCK_SYMBOL_CATALOG.get_or_init(|| Mutex::new(StockSymbolCatalogState::default()));
    {
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if matches!(
            guard.status,
            SymbolCatalogStatus::Loading | SymbolCatalogStatus::Ready
        ) {
            return;
        }
        // A catalog persisted by an earlier process is used before touching the network.
        if let Some(entries) = load_fresh_catalog::<Vec<StockSymbolEntry>>(
            &stock_catalog_cache_path(),
            MAX_STOCK_CATALOG_CACHE_BYTES,
        ) && !entries.is_empty()
        {
            guard.entries = entries;
            guard.status = SymbolCatalogStatus::Ready;
            return;
        }
        guard.status = SymbolCatalogStatus::Loading;
    }
    spawn_stock_catalog_worker(lock);
}

/// Forces a retry of the SEC stock symbol catalog fetch.
pub fn reload_stock_symbol_catalog() {
    let lock = STOCK_SYMBOL_CATALOG.get_or_init(|| Mutex::new(StockSymbolCatalogState::default()));
    {
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.status == SymbolCatalogStatus::Loading {
            return;
        }
        guard.status = SymbolCatalogStatus::Loading;
    }
    spawn_stock_catalog_worker(lock);
}

fn spawn_stock_catalog_worker(lock: &'static Mutex<StockSymbolCatalogState>) {
    ensure_catalog_worker(
        lock,
        "otb-stock-catalog",
        || {
            winhttp_get_catalog(
                SEC_TICKERS_HOST,
                SEC_TICKERS_PATH,
                &[("User-Agent", SEC_USER_AGENT)],
            )
            .filter(|(status, _)| *status == 200)
            .and_then(|(_, body)| serde_json::from_str::<Value>(&body).ok())
            .map(|value| parse_sec_company_tickers(&value, MAX_STOCK_CATALOG_ENTRIES))
        },
        |lock, entries| {
            if entries.is_empty() {
                return false;
            }
            {
                let mut guard = lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.entries.clone_from(&entries);
                guard.status = SymbolCatalogStatus::Ready;
            }
            store_catalog(&stock_catalog_cache_path(), &entries);
            true
        },
    );
}

impl CatalogStatusState for StockSymbolCatalogState {
    fn catalog_status_mut(&mut self) -> &mut SymbolCatalogStatus {
        &mut self.status
    }
}

fn parse_sec_company_tickers(value: &Value, limit: usize) -> Vec<StockSymbolEntry> {
    let Some(map) = value.as_object() else {
        return Vec::new();
    };
    let mut numbered: Vec<(usize, StockSymbolEntry)> = Vec::new();
    for (key, row) in map {
        let Ok(rank) = key.parse::<usize>() else {
            continue;
        };
        let Some(raw_ticker) = row.get("ticker").and_then(Value::as_str) else {
            continue;
        };
        let Some(symbol) = opentaskbar_core::settings::normalized_stock_symbol(raw_ticker) else {
            continue;
        };
        let name = row
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .unwrap_or(&symbol)
            .to_owned();
        numbered.push((rank, StockSymbolEntry { symbol, name }));
    }
    numbered.sort_by_key(|(rank, _)| *rank);
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(limit.min(numbered.len()));
    for (_, entry) in numbered {
        if seen.insert(entry.symbol.clone()) {
            out.push(entry);
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn snapshot() -> StockMarketSnapshot {
        StockMarketSnapshot {
            list: Vec::new(),
            symbol: "MSFT".to_owned(),
            currency: Some("USD".to_owned()),
            smart_mid: 425.18,
            smart_mid_change_percent: Some(0.84),
            previous_close: Some(421.64),
            smart_mid_updated_unix: 1_700_000_000,
            last_trade: Some(425.2),
            last_trade_updated_unix: Some(1_700_000_001),
            candles: Vec::new(),
            retrieved_at_unix: 1_700_000_002,
        }
    }

    #[test]
    fn price_parser_matches_symbol_and_converts_provider_change_ratio() {
        let response = json!({
            "s": "ok",
            "symbol": ["AAPL", "MSFT"],
            "mid": [200.0, 425.18],
            "change": [1.0, 3.54],
            "changepct": [0.005, 0.0084],
            "updated": [1_700_000_000, 1_700_000_100]
        });
        let parsed = parse_stock_price(&response, "msft").unwrap();
        assert_eq!(parsed.mid, 425.18);
        assert_eq!(parsed.change, Some(3.54));
        assert_eq!(parsed.change_percent, Some(0.84));
        assert_eq!(parsed.updated_unix, 1_700_000_100);
        assert_eq!(
            parse_stock_price(&response, "NVDA"),
            Err(StockMarketFetchError::NoData)
        );
    }

    #[test]
    fn quote_parser_keeps_last_trade_separate_from_smart_mid() {
        let response = json!({
            "s": "ok",
            "symbol": ["MSFT"],
            "mid": [425.18],
            "last": [425.20],
            "updated": [1_700_000_100]
        });
        let parsed = parse_stock_quote(&response, "MSFT").unwrap();
        assert_eq!(parsed.last, Some(425.20));
        assert_eq!(parsed.updated_unix, Some(1_700_000_100));
    }

    #[test]
    fn candle_parser_bounds_and_validates_ohlc_rows() {
        let response = json!({
            "s": "ok",
            "t": [1_700_000_000, 1_700_000_900],
            "o": [100.0, 10.0],
            "h": [105.0, 9.0],
            "l": [98.0, 8.0],
            "c": [103.0, 8.5]
        });
        let candles = parse_stock_candles(&response).unwrap();
        assert_eq!(candles.len(), 1);
        assert_eq!(candles[0].timestamp_unix, 1_700_000_000);
        assert_eq!(
            (
                candles[0].open,
                candles[0].high,
                candles[0].low,
                candles[0].close
            ),
            (100.0, 105.0, 98.0, 103.0)
        );
        assert_eq!(
            parse_stock_candles(&json!({ "s": "no_data" })).unwrap(),
            [] as [StockCandle; 0]
        );
        assert_eq!(
            parse_stock_candles(&json!({ "s": "ok" })),
            Err(StockMarketFetchError::NoData)
        );
    }

    #[test]
    fn provider_statuses_keep_auth_entitlement_and_retry_paths_distinct() {
        assert_eq!(classify_market_data_status(200, None), Ok(()));
        assert_eq!(
            classify_market_data_status(404, None),
            Err(StockMarketFetchError::NoData)
        );
        assert_eq!(
            classify_market_data_status(401, None),
            Err(StockMarketFetchError::InvalidKey)
        );
        assert_eq!(
            classify_market_data_status(402, None),
            Err(StockMarketFetchError::EntitlementDenied)
        );
        assert_eq!(
            classify_market_data_status(403, None),
            Err(StockMarketFetchError::EntitlementDenied)
        );
        assert_eq!(
            classify_market_data_status(429, Some(120)),
            Err(StockMarketFetchError::RateLimited(Some(120)))
        );
        assert_eq!(
            classify_market_data_status(503, None),
            Err(StockMarketFetchError::Failed)
        );
    }

    #[test]
    fn rate_limit_preserves_snapshot_but_marks_it_stale() {
        let now = Instant::now();
        let mut cache = StockMarketCache {
            symbol: "MSFT".to_owned(),
            snapshot: Some(snapshot()),
            status: StockMarketStatus::Available,
            ..StockMarketCache::default()
        };
        record_stock_market_failure(
            &mut cache,
            StockMarketFetchError::RateLimited(Some(120)),
            now,
        );
        assert_eq!(cache.status, StockMarketStatus::RateLimited);
        assert!(cache.snapshot.is_some());
        assert_eq!(cache.retry_at, Some(now + Duration::from_mins(2)));
    }

    #[test]
    fn manual_refresh_cannot_bypass_provider_retry_after() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        let fetch_calls = Arc::clone(&calls);
        let now = Instant::now();
        let cache = Arc::new(Mutex::new(StockMarketCache {
            symbol: "MSFT".to_owned(),
            exchange: "NASDAQ".to_owned(),
            status: StockMarketStatus::RateLimited,
            retry_at: Some(now + Duration::from_mins(2)),
            credential_revision: 1,
            ..StockMarketCache::default()
        }));

        refresh_stock_market_with(
            &cache,
            StockMarketRefreshRequest {
                symbol: "MSFT",
                exchange: "NASDAQ",
                credential_revision: 1,
                refresh_minutes: 15,
                period: StockMarketPeriod::Day,
                force: true,
                include_list: false,
            },
            move |_, _, _| {
                fetch_calls.fetch_add(1, Ordering::SeqCst);
                Ok(snapshot())
            },
            |_, work| {
                work();
                Ok(())
            },
        );

        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(cache.lock().unwrap().status, StockMarketStatus::RateLimited);
    }

    #[test]
    fn rejected_key_clears_snapshot_and_worker_results_after_clear_are_ignored() {
        let mut cache = StockMarketCache {
            symbol: "MSFT".to_owned(),
            snapshot: Some(snapshot()),
            status: StockMarketStatus::Available,
            ..StockMarketCache::default()
        };
        record_stock_market_failure(
            &mut cache,
            StockMarketFetchError::InvalidKey,
            Instant::now(),
        );
        assert_eq!(cache.status, StockMarketStatus::KeyRejected);
        assert!(cache.snapshot.is_none());

        cache.symbol = "MSFT".to_owned();
        cache.loading = true;
        let generation = cache.generation;
        let shared = Arc::new(Mutex::new(cache));
        clear_stock_market_cache(&mut shared.lock().unwrap());
        complete_stock_market_fetch(
            &shared,
            generation,
            "MSFT",
            StockMarketPeriod::Day,
            Ok(snapshot()),
            Instant::now(),
        );
        let guard = shared.lock().unwrap();
        assert_eq!(guard.status, StockMarketStatus::Idle);
        assert!(guard.snapshot.is_none());
        assert!(!guard.loading);
        drop(guard);
    }

    #[test]
    fn parse_sec_company_tickers_orders_by_rank_and_deduplicates() {
        let json: Value = serde_json::json!({
            "1": { "cik_str": 789_019, "ticker": "msft", "title": "MICROSOFT CORP" },
            "0": { "cik_str": 320_193, "ticker": "AAPL", "title": "Apple Inc." },
            "2": { "cik_str": 320_193, "ticker": "AAPL", "title": "Duplicate" },
            "3": { "cik_str": 0, "ticker": "BAD SYMBOL!", "title": "Invalid" }
        });
        let entries = parse_sec_company_tickers(&json, 10);
        assert_eq!(
            entries,
            vec![
                StockSymbolEntry {
                    symbol: "AAPL".to_owned(),
                    name: "Apple Inc.".to_owned(),
                },
                StockSymbolEntry {
                    symbol: "MSFT".to_owned(),
                    name: "MICROSOFT CORP".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn yahoo_symbol_appends_exchange_suffix_unless_explicit() {
        assert_eq!(yahoo_symbol_for_exchange("MSFT", "NASDAQ"), "MSFT");
        assert_eq!(yahoo_symbol_for_exchange("thyao", "BIST"), "THYAO.IS");
        assert_eq!(yahoo_symbol_for_exchange("THYAO.IS", "BIST"), "THYAO.IS");
        assert_eq!(yahoo_symbol_for_exchange("7203", "TSE"), "7203.T");
        assert_eq!(yahoo_symbol_for_exchange("SAP", "XETRA"), "SAP.DE");
    }

    #[test]
    fn parse_yahoo_stock_chart_extracts_price_change_and_candles() {
        let json: Value = serde_json::json!({
            "chart": {
                "result": [{
                    "meta": {
                        "regularMarketPrice": 310.0,
                        "chartPreviousClose": 300.0,
                        "regularMarketTime": 1_700_000_100_u64
                    },
                    "timestamp": [1_700_000_000_u64, 1_700_000_060_u64],
                    "indicators": {
                        "quote": [{
                            "open": [300.0, 305.0],
                            "high": [306.0, 311.0],
                            "low": [299.0, 304.0],
                            "close": [305.0, 310.0]
                        }]
                    }
                }]
            }
        });
        let snap = parse_yahoo_stock_chart_json(&json, "THYAO").expect("valid yahoo chart");
        assert_eq!(snap.symbol, "THYAO");
        assert_eq!(snap.smart_mid, 310.0);
        assert_eq!(snap.previous_close, Some(300.0));
        assert!((snap.smart_mid_change_percent.unwrap() - 3.333_333_3).abs() < 0.01);
        assert_eq!(snap.candles.len(), 2);
        assert_eq!(snap.candles[1].close, 310.0);
        assert_eq!(snap.currency, None);
    }

    #[test]
    fn parse_yahoo_stock_chart_extracts_uppercased_currency() {
        let make_chart = |currency: &str| {
            serde_json::json!({
                "chart": {
                    "result": [{
                        "meta": {
                            "currency": currency,
                            "regularMarketPrice": 310.5,
                            "chartPreviousClose": 300.0,
                            "regularMarketTime": 1_700_000_100_u64
                        }
                    }]
                }
            })
        };
        let try_snap =
            parse_yahoo_stock_chart_json(&make_chart("try"), "THYAO").expect("valid TRY chart");
        assert_eq!(try_snap.currency.as_deref(), Some("TRY"));
        let eur_snap =
            parse_yahoo_stock_chart_json(&make_chart(" eur "), "SAP").expect("valid EUR chart");
        assert_eq!(eur_snap.currency.as_deref(), Some("EUR"));
        let usd_snap =
            parse_yahoo_stock_chart_json(&make_chart("USD"), "AAPL").expect("valid USD chart");
        assert_eq!(usd_snap.currency.as_deref(), Some("USD"));
    }

    #[test]
    fn bist_catalog_is_ready_without_network_and_contains_24_curated_tickers() {
        let (status, entries) = stock_symbol_catalog_for_exchange("BIST");
        assert_eq!(status, SymbolCatalogStatus::Ready);
        assert_eq!(entries.len(), 24);
        assert_eq!(entries[0].symbol, "XU100");
        assert_eq!(entries[1].symbol, "THYAO");
        assert!(entries.iter().any(|entry| entry.symbol == "ASELS"));
        assert!(entries.iter().any(|entry| entry.symbol == "KOZAL"));
        let (lower_status, lower_entries) = stock_symbol_catalog_for_exchange(" bist ");
        assert_eq!(lower_status, SymbolCatalogStatus::Ready);
        assert_eq!(lower_entries.len(), 24);
    }

    #[test]
    fn bist_symbol_normalization_strips_is_suffix() {
        assert_eq!(
            normalize_stock_symbol_for_exchange("thyao.is", "BIST").as_deref(),
            Some("THYAO")
        );
        assert_eq!(
            normalize_stock_symbol_for_exchange(" THYAO.IS ", "bist").as_deref(),
            Some("THYAO")
        );
        assert_eq!(
            normalize_stock_symbol_for_exchange("xu100", "BIST").as_deref(),
            Some("XU100")
        );
        assert_eq!(normalize_stock_symbol_for_exchange(".IS", "BIST"), None);
        assert_eq!(
            normalize_stock_symbol_for_exchange("brk.b", "NYSE").as_deref(),
            Some("BRK.B")
        );
        assert_eq!(yahoo_symbol_for_exchange("XU100", "BIST"), "XU100.IS");
    }

    #[test]
    fn exchange_switch_picks_default_ticker_when_current_does_not_match() {
        assert_eq!(
            default_symbol_for_exchange_switch("AAPL", "BIST"),
            Some("THYAO")
        );
        assert_eq!(
            default_symbol_for_exchange_switch("MSFT", "BIST"),
            Some("THYAO")
        );
        assert_eq!(default_symbol_for_exchange_switch("THYAO", "BIST"), None);
        assert_eq!(default_symbol_for_exchange_switch("XU100", "BIST"), None);
        assert_eq!(default_symbol_for_exchange_switch("THYAO.IS", "BIST"), None);
        assert_eq!(
            default_symbol_for_exchange_switch("THYAO", "NASDAQ"),
            Some("AAPL")
        );
        assert_eq!(
            default_symbol_for_exchange_switch("XU100", "NYSE"),
            Some("AAPL")
        );
        assert_eq!(default_symbol_for_exchange_switch("AAPL", "NYSE"), None);
        assert_eq!(default_symbol_for_exchange_switch("NVDA", "NASDAQ"), None);
    }
}
