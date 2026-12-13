//! Zero-API-key Markets (Crypto, FX & Gold) telemetry provider.
//!
//! Queries public read-only HTTPS endpoints through the shared WinHTTP client:
//! - Binance public 24hr ticker (`api.binance.com`) for any user-selected USDT spot pairs
//!   (plus `PAXGUSDT` for `GOLD` and `USDTTRY` for `USDTRY` 24h delta/fallback).
//! - ExchangeRate-API open endpoint (`open.er-api.com/v6/latest/USD`) for FX pairs when selected.
//!
//! Zero hardcoded symbol pools or fallback lists are used: the settings catalog is fetched
//! dynamically from Binance and ExchangeRate-API when opened, and runtime polling requests
//! only the user's configured symbols on a conservative 5-minute cadence with `Retry-After`
//! and exponential backoff.

use crate::telemetry::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

/// Conservative automatic polling interval (5 minutes).
pub const MARKETS_POLL_SECS: u64 = 300;
/// Minimum interval between user-triggered manual refreshes (15 seconds).
pub const MARKETS_MANUAL_COOLDOWN_SECS: u64 = 15;
/// Maximum retained intraday price samples per ticker for the flyout sparkline.
pub const MARKETS_HISTORY_CAP: usize = 32;
/// Backoff ceiling after consecutive network/rate-limit failures (15 minutes).
pub const MARKETS_MAX_BACKOFF_SECS: u64 = 900;

const BINANCE_HOST: &str = "api.binance.com";
const BINANCE_MINI_ALL_PATH: &str = "/api/v3/ticker/24hr?type=MINI";
const ER_API_HOST: &str = "open.er-api.com";
const ER_API_USD_PATH: &str = "/v6/latest/USD";
const MAX_MARKETS_CATALOG_CRYPTO: usize = 120;

/// Directional market regime driving the reactive Direct2D `SurfaceAtmosphere::Market` wash
/// and candlestick/equilibrium motifs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MarketTrend {
    /// 24h change strictly above `+0.5%`.
    Bullish,
    /// 24h change strictly below `-0.5%`.
    Bearish,
    /// Equilibrium band `-0.5%..=+0.5%` (or unavailable).
    #[default]
    Flat,
}

impl MarketTrend {
    /// Classifies a signed 24h percentage change into `Bullish`, `Bearish`, or `Flat`.
    #[must_use]
    pub fn from_change_pct(change_pct: f64) -> Self {
        if !change_pct.is_finite() {
            return Self::Flat;
        }
        if change_pct > 0.5 {
            Self::Bullish
        } else if change_pct < -0.5 {
            Self::Bearish
        } else {
            Self::Flat
        }
    }
}

/// Normalizes a user or persisted Markets symbol into its canonical uppercase code
/// (`"BTC"`, `"ETH"`, `"SOL"`, `"USDTRY"`, `"EURTRY"`, `"GOLD"`, ...).
#[must_use]
pub fn canonical_market_code(raw: &str) -> String {
    let compact: String = raw
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    match compact.as_str() {
        "PAXG" | "PAXGUSDT" | "XAU" | "XAUUSD" | "GOLD" => "GOLD".to_owned(),
        "USDTTRY" => "USDTRY".to_owned(),
        "ETHEREUM" => "ETH".to_owned(),
        "BITCOIN" => "BTC".to_owned(),
        other => other
            .strip_suffix("USDT")
            .filter(|base| !base.is_empty())
            .unwrap_or(other)
            .to_owned(),
    }
}

/// Splits a 6-letter fiat pair code (e.g. `"USDTRY"` -> `("USD", "TRY")`) when it matches
/// two 3-letter ISO-like currency codes.
#[must_use]
pub fn market_fx_pair(code: &str) -> Option<(&str, &str)> {
    let bytes = code.as_bytes();
    if bytes.len() == 6 && bytes.iter().all(u8::is_ascii_alphabetic) {
        let (base, quote) = code.split_at(3);
        // Common quote currencies for FX pairs in Markets.
        if matches!(
            quote,
            "TRY" | "USD" | "EUR" | "GBP" | "JPY" | "CHF" | "CAD" | "AUD"
        ) && base != quote
        {
            return Some((base, quote));
        }
    }
    None
}

/// Short display ticker for chips and headers (`"BTC"`, `"SOL"`, `"USD/TRY"`, `"GOLD"`).
#[must_use]
pub fn market_display_ticker(code: &str) -> String {
    let canonical = canonical_market_code(code);
    if let Some((base, quote)) = market_fx_pair(&canonical) {
        format!("{base}/{quote}")
    } else {
        canonical
    }
}

/// Descriptive instrument title for the flyout hero header.
#[must_use]
pub fn market_display_name(code: &str) -> String {
    let canonical = canonical_market_code(code);
    if canonical == "GOLD" {
        return format!("{} (XAU/USD)", loc::t("MarketsAssetGold"));
    }
    if let Some((base, quote)) = market_fx_pair(&canonical) {
        return format!("{base} / {quote}");
    }
    format!("{canonical} / USDT")
}

/// True when the Markets ticker is quoted in Turkish Lira (`USDTRY`, `EURTRY`, ...).
#[must_use]
pub fn market_is_try_quoted(code: &str) -> bool {
    market_fx_pair(&canonical_market_code(code)).is_some_and(|(_, quote)| quote == "TRY")
}

/// Maps a canonical Markets code to its Binance `/api/v3/ticker/24hr` symbol, if applicable.
#[must_use]
pub fn binance_pair_for_market(code: &str) -> Option<String> {
    let canonical = canonical_market_code(code);
    if canonical.is_empty() {
        return None;
    }
    if canonical == "GOLD" {
        return Some("PAXGUSDT".to_owned());
    }
    if canonical == "USDTRY" {
        return Some("USDTTRY".to_owned());
    }
    if market_fx_pair(&canonical).is_some() {
        return None;
    }
    Some(format!("{canonical}USDT"))
}

/// Live quote, 24h OHLCV statistics, and retained intraday price history for one ticker.
#[derive(Clone, Debug, PartialEq)]
pub struct MarketQuote {
    pub symbol: String,
    pub price: f64,
    pub change_pct: f64,
    pub open_24h: Option<f64>,
    pub high_24h: Option<f64>,
    pub low_24h: Option<f64>,
    pub volume_24h: Option<f64>,
    pub quote_volume_24h: Option<f64>,
    pub history: VecDeque<f64>,
}

impl MarketQuote {
    #[must_use]
    pub fn trend(&self) -> MarketTrend {
        MarketTrend::from_change_pct(self.change_pct)
    }

    #[must_use]
    pub fn compact_price(&self) -> String {
        format_market_price_compact(&self.symbol, self.price)
    }

    #[must_use]
    pub fn full_price(&self) -> String {
        format_market_price_full(&self.symbol, self.price)
    }

    #[must_use]
    pub fn signed_delta(&self) -> String {
        format_market_delta(self.change_pct)
    }

    #[must_use]
    pub fn normalized_sparkline(&self) -> Vec<f32> {
        let prices: Vec<f64> = self.history.iter().copied().collect();
        normalize_market_sparkline(&prices)
    }
}

/// Latest transport/refresh status of the Markets provider.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarketsStatus {
    #[default]
    Idle,
    Loading,
    Ok,
    RateLimited,
    Error,
}

/// Shared in-memory Markets cache owned by `WidgetRuntime`.
#[derive(Clone, Debug, Default)]
pub struct MarketsCache {
    pub symbols: Vec<String>,
    pub quotes: HashMap<String, MarketQuote>,
    pub loading: bool,
    pub last_fetch: Option<Instant>,
    pub last_manual_refresh: Option<Instant>,
    pub next_retry_at: Option<Instant>,
    pub consecutive_failures: u32,
    pub status: MarketsStatus,
    pub generation: u64,
}

impl MarketsCache {
    #[must_use]
    pub fn quote(&self, symbol: &str) -> Option<&MarketQuote> {
        let canonical = canonical_market_code(symbol);
        self.quotes.get(&canonical)
    }

    #[must_use]
    pub fn has_any_quote(&self) -> bool {
        !self.quotes.is_empty()
    }

    /// Drops every cached quote and sparkline history when the widget is turned off and
    /// bumps `generation` so any in-flight worker discards its late response.
    pub fn release(&mut self) {
        self.symbols.clear();
        self.quotes.clear();
        self.loading = false;
        self.last_fetch = None;
        self.last_manual_refresh = None;
        self.next_retry_at = None;
        self.consecutive_failures = 0;
        self.status = MarketsStatus::Idle;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Updates or inserts a quote while appending `price` to its bounded intraday history.
    pub fn record_quote(
        &mut self,
        symbol: &str,
        price: f64,
        change_pct: Option<f64>,
        stats: MarketQuoteStats,
    ) {
        if !price.is_finite() || price <= 0.0 {
            return;
        }
        let canonical = canonical_market_code(symbol);
        if canonical.is_empty() {
            return;
        }
        let seed_ohl = match (stats.open_24h, stats.low_24h, stats.high_24h) {
            (Some(o), Some(l), Some(h))
                if o.is_finite()
                    && l.is_finite()
                    && h.is_finite()
                    && o > 0.0
                    && l > 0.0
                    && h > 0.0 =>
            {
                Some((o, l, h))
            }
            _ => None,
        };
        if let Some(existing) = self.quotes.get_mut(&canonical) {
            existing.price = price;
            if existing.history.len() >= MARKETS_HISTORY_CAP {
                existing.history.pop_front();
            }
            existing.history.push_back(price);
            existing.change_pct = change_pct.unwrap_or_else(|| {
                existing
                    .history
                    .front()
                    .copied()
                    .filter(|&first| first > 0.0)
                    .map_or(0.0, |first| ((price - first) / first) * 100.0)
            });
            if stats.open_24h.is_some() {
                existing.open_24h = stats.open_24h;
            }
            if stats.high_24h.is_some() {
                existing.high_24h = stats.high_24h;
            }
            if stats.low_24h.is_some() {
                existing.low_24h = stats.low_24h;
            }
            if stats.volume_24h.is_some() {
                existing.volume_24h = stats.volume_24h;
            }
            if stats.quote_volume_24h.is_some() {
                existing.quote_volume_24h = stats.quote_volume_24h;
            }
        } else {
            let mut history = VecDeque::with_capacity(MARKETS_HISTORY_CAP);
            if let Some((open, low, high)) = seed_ohl {
                history.push_back(open);
                if price >= open {
                    history.push_back(low);
                    history.push_back(high);
                } else {
                    history.push_back(high);
                    history.push_back(low);
                }
            }
            history.push_back(price);
            self.quotes.insert(
                canonical.clone(),
                MarketQuote {
                    symbol: canonical,
                    price,
                    change_pct: change_pct.filter(|v| v.is_finite()).unwrap_or(0.0),
                    open_24h: stats.open_24h,
                    high_24h: stats.high_24h,
                    low_24h: stats.low_24h,
                    volume_24h: stats.volume_24h,
                    quote_volume_24h: stats.quote_volume_24h,
                    history,
                },
            );
        }
    }
}

/// Optional 24h OHLCV statistics attached to a market quote update.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MarketQuoteStats {
    pub open_24h: Option<f64>,
    pub high_24h: Option<f64>,
    pub low_24h: Option<f64>,
    pub volume_24h: Option<f64>,
    pub quote_volume_24h: Option<f64>,
}

/// Parsed Binance `/api/v3/ticker/24hr` entry.
#[derive(Clone, Debug, PartialEq)]
pub struct BinanceTicker {
    pub symbol: String,
    pub last_price: f64,
    pub change_pct: f64,
    pub open_price: Option<f64>,
    pub high_price: Option<f64>,
    pub low_price: Option<f64>,
    pub volume: Option<f64>,
    pub quote_volume: Option<f64>,
}

/// Parsed ExchangeRate-API USD-based currency map (`currency_code -> units per 1 USD`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FxRates {
    pub rates: BTreeMap<String, f64>,
}

impl FxRates {
    /// Computes `BASE / QUOTE` from the USD-referenced rate map.
    #[must_use]
    pub fn pair_rate(&self, base: &str, quote: &str) -> Option<f64> {
        let base_per_usd = if base == "USD" {
            1.0
        } else {
            *self.rates.get(base)?
        };
        let quote_per_usd = if quote == "USD" {
            1.0
        } else {
            *self.rates.get(quote)?
        };
        if !base_per_usd.is_finite()
            || !quote_per_usd.is_finite()
            || base_per_usd <= 0.0
            || quote_per_usd <= 0.0
        {
            return None;
        }
        let rate = quote_per_usd / base_per_usd;
        (rate.is_finite() && rate > 0.0).then_some(rate)
    }
}

fn json_f64(value: &serde_json::Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
        .filter(|v| v.is_finite())
}

/// Parses Binance `/api/v3/ticker/24hr` JSON array payload into typed tickers.
#[must_use]
pub fn parse_binance_tickers(body: &str) -> Option<Vec<BinanceTicker>> {
    let root: serde_json::Value = serde_json::from_str(body).ok()?;
    let entries = root.as_array()?;
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        let Some(symbol) = entry.get("symbol").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(last_price) = entry.get("lastPrice").and_then(json_f64) else {
            continue;
        };
        if last_price <= 0.0 {
            continue;
        }
        let change_pct = entry
            .get("priceChangePercent")
            .and_then(json_f64)
            .unwrap_or(0.0);
        let open_price = entry
            .get("openPrice")
            .and_then(json_f64)
            .filter(|&v| v > 0.0);
        let high_price = entry
            .get("highPrice")
            .and_then(json_f64)
            .filter(|&v| v > 0.0);
        let low_price = entry
            .get("lowPrice")
            .and_then(json_f64)
            .filter(|&v| v > 0.0);
        let volume = entry.get("volume").and_then(json_f64).filter(|&v| v > 0.0);
        let quote_volume = entry
            .get("quoteVolume")
            .and_then(json_f64)
            .filter(|&v| v > 0.0);
        out.push(BinanceTicker {
            symbol: symbol.to_ascii_uppercase(),
            last_price,
            change_pct,
            open_price,
            high_price,
            low_price,
            volume,
            quote_volume,
        });
    }
    (!out.is_empty()).then_some(out)
}

/// Parses `open.er-api.com/v6/latest/USD` JSON into a dynamic map of currency rates.
#[must_use]
pub fn parse_er_api_fx(body: &str) -> Option<FxRates> {
    let root: serde_json::Value = serde_json::from_str(body).ok()?;
    if root
        .get("result")
        .and_then(|v| v.as_str())
        .is_some_and(|r| !r.eq_ignore_ascii_case("success"))
    {
        return None;
    }
    let rates_obj = root.get("rates")?.as_object()?;
    let mut rates = BTreeMap::new();
    for (code, value) in rates_obj {
        let code = code.trim().to_ascii_uppercase();
        if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_alphabetic()) {
            continue;
        }
        if let Some(rate) = json_f64(value).filter(|&r| r > 0.0) {
            rates.insert(code, rate);
        }
    }
    (!rates.is_empty()).then_some(FxRates { rates })
}

/// Formats a compact chip price (`$96.4k`, `$2.68k`, `₺34.85`, `$0.542`).
#[must_use]
pub fn format_market_price_compact(symbol: &str, price: f64) -> String {
    if !price.is_finite() || price <= 0.0 {
        return "—".to_owned();
    }
    if market_is_try_quoted(symbol) {
        format!("₺{price:.2}")
    } else if price >= 10_000.0 {
        format!("${:.1}k", price / 1_000.0)
    } else if price >= 1_000.0 {
        format!("${:.2}k", price / 1_000.0)
    } else if price >= 1.0 {
        format!("${price:.2}")
    } else if price >= 0.01 {
        format!("${price:.4}")
    } else {
        format!("${price:.6}")
    }
}

fn format_grouped_integer(value: u64) -> String {
    let digits = value.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Formats a full precision trading-desk price for the flyout hero and stats.
#[must_use]
pub fn format_market_price_full(symbol: &str, price: f64) -> String {
    if !price.is_finite() || price <= 0.0 {
        return "—".to_owned();
    }
    if market_is_try_quoted(symbol) {
        format!("₺{price:.2}")
    } else if price >= 10_000.0 {
        format!("${}", format_grouped_integer(price.round() as u64))
    } else if price >= 1.0 {
        let cents = (price * 100.0).round() as u64;
        format!(
            "${}.{:02}",
            format_grouped_integer(cents / 100),
            cents % 100
        )
    } else if price >= 0.01 {
        format!("${price:.4}")
    } else {
        format!("${price:.6}")
    }
}

/// Formats compact 24h quote volume (`$1.42B`, `$324.5M`, `$84.2K`).
#[must_use]
pub fn format_market_volume_compact(volume_usd: f64) -> String {
    if !volume_usd.is_finite() || volume_usd <= 0.0 {
        return "—".to_owned();
    }
    if volume_usd >= 1_000_000_000.0 {
        format!("${:.2}B", volume_usd / 1_000_000_000.0)
    } else if volume_usd >= 1_000_000.0 {
        format!("${:.1}M", volume_usd / 1_000_000.0)
    } else if volume_usd >= 1_000.0 {
        format!("${:.1}K", volume_usd / 1_000.0)
    } else {
        format!("${volume_usd:.0}")
    }
}

/// Formats a signed 24h percentage change (`+2.4%`, `-1.8%`, `0.0%`).
#[must_use]
pub fn format_market_delta(change_pct: f64) -> String {
    if !change_pct.is_finite() || change_pct.abs() < 0.05 {
        loc::t_fmt("Percent", &[&culture_number(0.0, 1)])
    } else if change_pct > 0.0 {
        loc::t_fmt(
            "Percent",
            &[&format!("+{}", culture_number(change_pct.abs(), 1))],
        )
    } else {
        loc::t_fmt("Percent", &[&culture_number(change_pct, 1)])
    }
}

/// Normalizes a price series into `[0.18..=0.95]` so `FlyoutBlock::Chart` (which scales
/// relative to the series maximum) renders price movement across the full plot height.
#[must_use]
pub fn normalize_market_sparkline(prices: &[f64]) -> Vec<f32> {
    let valid: Vec<f64> = prices
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .collect();
    if valid.is_empty() {
        return Vec::new();
    }
    if valid.len() == 1 {
        return vec![0.55, 0.55];
    }
    let min = valid.iter().copied().fold(f64::INFINITY, f64::min);
    let max = valid.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span = max - min;
    if !span.is_finite() || span <= f64::EPSILON * max.max(1.0) {
        return vec![0.55; valid.len()];
    }
    valid
        .into_iter()
        .map(|v| (0.18 + ((v - min) / span) * 0.77) as f32)
        .collect()
}

/// Computes the backoff delay (in seconds) after a failed or rate-limited fetch.
#[must_use]
pub fn markets_backoff_secs(consecutive_failures: u32, retry_after: Option<u32>) -> u64 {
    if let Some(ra) = retry_after {
        return u64::from(ra).clamp(30, MARKETS_MAX_BACKOFF_SECS);
    }
    let shift = consecutive_failures.saturating_sub(1).min(4);
    (120_u64.saturating_mul(1_u64 << shift)).min(MARKETS_MAX_BACKOFF_SECS)
}

/// Applies parsed Binance + ER-API payloads into `cache`, updating quotes, sparklines, and status.
pub fn apply_markets_payload(
    cache: &mut MarketsCache,
    requested_symbols: &[String],
    binance: Option<&[BinanceTicker]>,
    fx: Option<&FxRates>,
    rate_limited: bool,
    retry_after: Option<u32>,
    now: Instant,
) {
    let mut updated_any = false;
    let mut binance_usdt_try: Option<&BinanceTicker> = None;

    if let Some(tickers) = binance {
        for ticker in tickers {
            if ticker.symbol == "USDTTRY" {
                binance_usdt_try = Some(ticker);
                continue;
            }
            let code = canonical_market_code(&ticker.symbol);
            if code.is_empty() {
                continue;
            }
            cache.record_quote(
                &code,
                ticker.last_price,
                Some(ticker.change_pct),
                MarketQuoteStats {
                    open_24h: ticker.open_price,
                    high_24h: ticker.high_price,
                    low_24h: ticker.low_price,
                    volume_24h: ticker.volume,
                    quote_volume_24h: ticker.quote_volume,
                },
            );
            updated_any = true;
        }
    }

    for raw in requested_symbols {
        let code = canonical_market_code(raw);
        let Some((base, quote)) = market_fx_pair(&code) else {
            continue;
        };
        if let Some(rates) = fx
            && let Some(rate) = rates.pair_rate(base, quote)
        {
            let (delta, stats) = if code == "USDTRY" {
                (
                    binance_usdt_try.map(|t| t.change_pct),
                    binance_usdt_try.map_or(MarketQuoteStats::default(), |t| MarketQuoteStats {
                        open_24h: t.open_price,
                        high_24h: t.high_price,
                        low_24h: t.low_price,
                        volume_24h: None,
                        quote_volume_24h: None,
                    }),
                )
            } else {
                (None, MarketQuoteStats::default())
            };
            cache.record_quote(&code, rate, delta, stats);
            updated_any = true;
        } else if code == "USDTRY"
            && let Some(usdt_try) = binance_usdt_try
        {
            cache.record_quote(
                &code,
                usdt_try.last_price,
                Some(usdt_try.change_pct),
                MarketQuoteStats {
                    open_24h: usdt_try.open_price,
                    high_24h: usdt_try.high_price,
                    low_24h: usdt_try.low_price,
                    volume_24h: usdt_try.volume,
                    quote_volume_24h: usdt_try.quote_volume,
                },
            );
            updated_any = true;
        }
    }

    cache.loading = false;
    if updated_any {
        cache.last_fetch = Some(now);
        cache.consecutive_failures = 0;
        cache.status = if rate_limited {
            MarketsStatus::RateLimited
        } else {
            MarketsStatus::Ok
        };
        cache.next_retry_at = if rate_limited {
            Some(now + Duration::from_secs(markets_backoff_secs(1, retry_after)))
        } else {
            Some(now + Duration::from_secs(MARKETS_POLL_SECS))
        };
    } else {
        cache.consecutive_failures = cache.consecutive_failures.saturating_add(1);
        cache.status = if rate_limited {
            MarketsStatus::RateLimited
        } else {
            MarketsStatus::Error
        };
        let delay = markets_backoff_secs(cache.consecutive_failures, retry_after);
        cache.next_retry_at = Some(now + Duration::from_secs(delay));
    }
}

/// Checks whether a refresh should start right now and claims the single in-flight slot.
pub(crate) fn claim_markets_refresh(
    cache: &mut MarketsCache,
    symbols: &[String],
    manual: bool,
    now: Instant,
) -> Option<u64> {
    let normalized: Vec<String> = symbols
        .iter()
        .map(|s| canonical_market_code(s))
        .filter(|s| !s.is_empty())
        .collect();
    if normalized.is_empty() || cache.loading {
        return None;
    }
    let missing_any = normalized.iter().any(|sym| !cache.quotes.contains_key(sym));
    if cache.symbols != normalized {
        cache.symbols = normalized;
        cache
            .quotes
            .retain(|key, _| cache.symbols.iter().any(|s| s == key));
    }
    if manual {
        if cache.last_manual_refresh.is_some_and(|at| {
            now.saturating_duration_since(at) < Duration::from_secs(MARKETS_MANUAL_COOLDOWN_SECS)
        }) {
            return None;
        }
        cache.last_manual_refresh = Some(now);
    } else if !missing_any {
        if let Some(next_at) = cache.next_retry_at {
            if now < next_at {
                return None;
            }
        } else if cache.last_fetch.is_some_and(|at| {
            now.saturating_duration_since(at) < Duration::from_secs(MARKETS_POLL_SECS)
        }) {
            return None;
        }
    }
    cache.loading = true;
    if !cache.has_any_quote() {
        cache.status = MarketsStatus::Loading;
    }
    Some(cache.generation)
}

fn build_binance_ticker_path(symbols: &[String]) -> Option<String> {
    let mut pairs: Vec<String> = Vec::new();
    for sym in symbols {
        if let Some(pair) = binance_pair_for_market(sym)
            && !pairs.contains(&pair)
        {
            pairs.push(pair);
        }
    }
    if pairs.is_empty() {
        return None;
    }
    let encoded = pairs
        .iter()
        .map(|p| format!("%22{p}%22"))
        .collect::<Vec<_>>()
        .join(",");
    Some(format!("/api/v3/ticker/24hr?symbols=%5B{encoded}%5D"))
}

/// Spawns at most one background WinHTTP worker to refresh Binance + ER-API quotes for
/// `symbols`, then invokes `on_complete` so any open live flyout repaints immediately.
pub fn request_markets_refresh_with<F>(
    cache: &Arc<Mutex<MarketsCache>>,
    symbols: &[String],
    manual: bool,
    on_complete: F,
) -> bool
where
    F: FnOnce() + Send + 'static,
{
    let (generation, active_symbols) = {
        let Ok(mut guard) = cache.lock() else {
            return false;
        };
        let Some(claimed_gen) = claim_markets_refresh(&mut guard, symbols, manual, Instant::now())
        else {
            return false;
        };
        (claimed_gen, guard.symbols.clone())
    };

    let worker_cache = Arc::clone(cache);
    let spawned = std::thread::Builder::new()
        .name("opentaskbar-markets".to_owned())
        .spawn(move || {
            let headers = [("Accept", "application/json")];
            let mut rate_limited = false;
            let mut retry_after: Option<u32> = None;

            let binance = build_binance_ticker_path(&active_symbols).and_then(|path| {
                match winhttp_json("GET", BINANCE_HOST, &path, &headers, None) {
                    Some((200, body, _)) => parse_binance_tickers(&body),
                    Some((429, _, ra)) => {
                        rate_limited = true;
                        retry_after = retry_after.max(ra);
                        None
                    }
                    Some((status, _, ra)) if is_retryable_status(status) => {
                        retry_after = retry_after.max(ra);
                        None
                    }
                    _ => None,
                }
            });

            let needs_fx = active_symbols
                .iter()
                .any(|sym| market_fx_pair(sym).is_some());
            let fx = if needs_fx {
                match winhttp_json("GET", ER_API_HOST, ER_API_USD_PATH, &headers, None) {
                    Some((200, body, _)) => parse_er_api_fx(&body),
                    Some((429, _, ra)) => {
                        rate_limited = true;
                        retry_after = retry_after.max(ra);
                        None
                    }
                    Some((status, _, ra)) if is_retryable_status(status) => {
                        retry_after = retry_after.max(ra);
                        None
                    }
                    _ => None,
                }
            } else {
                None
            };

            if let Ok(mut guard) = worker_cache.lock() {
                if guard.generation != generation {
                    return;
                }
                apply_markets_payload(
                    &mut guard,
                    &active_symbols,
                    binance.as_deref(),
                    fx.as_ref(),
                    rate_limited,
                    retry_after,
                    Instant::now(),
                );
            }
            on_complete();
        })
        .is_ok();

    if !spawned
        && let Ok(mut guard) = cache.lock()
        && guard.generation == generation
    {
        guard.loading = false;
        guard.status = MarketsStatus::Error;
    }
    spawned
}

// ---- Live-fetched Markets symbol catalog (zero hardcoded fallback) ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketCatalogEntry {
    pub code: String,
    pub label: String,
}

#[derive(Default)]
struct MarketsCatalogState {
    status: SymbolCatalogStatus,
    entries: Vec<MarketCatalogEntry>,
}

static MARKETS_CATALOG: OnceLock<Mutex<MarketsCatalogState>> = OnceLock::new();

#[must_use]
pub fn markets_catalog_snapshot() -> (SymbolCatalogStatus, Vec<MarketCatalogEntry>) {
    let lock = MARKETS_CATALOG.get_or_init(|| Mutex::new(MarketsCatalogState::default()));
    let guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    (guard.status, guard.entries.clone())
}

/// Starts a one-shot background HTTPS fetch of active Binance USDT tickers (sorted by 24h
/// quote volume) plus live FX pairs from ExchangeRate-API.
pub fn ensure_markets_catalog_loaded() {
    let lock = MARKETS_CATALOG.get_or_init(|| Mutex::new(MarketsCatalogState::default()));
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
        guard.status = SymbolCatalogStatus::Loading;
    }
    spawn_markets_catalog_worker(lock);
}

/// Forces a retry of the Markets symbol catalog fetch (e.g. after an offline failure).
pub fn reload_markets_catalog() {
    let lock = MARKETS_CATALOG.get_or_init(|| Mutex::new(MarketsCatalogState::default()));
    {
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.status == SymbolCatalogStatus::Loading {
            return;
        }
        guard.status = SymbolCatalogStatus::Loading;
    }
    spawn_markets_catalog_worker(lock);
}

fn spawn_markets_catalog_worker(lock: &'static Mutex<MarketsCatalogState>) {
    let _ = std::thread::Builder::new()
        .name("otb-markets-catalog".to_owned())
        .spawn(move || {
            let headers = [("Accept", "application/json")];
            let binance_entries =
                winhttp_get_catalog(BINANCE_HOST, BINANCE_MINI_ALL_PATH, &headers)
                    .filter(|(status, _)| *status == 200)
                    .and_then(|(_, body)| parse_binance_catalog(&body, MAX_MARKETS_CATALOG_CRYPTO))
                    .unwrap_or_default();
            let fx_entries = winhttp_get_catalog(ER_API_HOST, ER_API_USD_PATH, &headers)
                .filter(|(status, _)| *status == 200)
                .and_then(|(_, body)| parse_er_api_fx(&body))
                .map(|fx| build_fx_catalog_entries(&fx))
                .unwrap_or_default();

            let mut entries = Vec::with_capacity(binance_entries.len() + fx_entries.len());
            let mut seen = HashSet::new();
            for entry in binance_entries.into_iter().chain(fx_entries) {
                if seen.insert(entry.code.clone()) {
                    entries.push(entry);
                }
            }
            let mut guard = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if entries.is_empty() {
                guard.status = SymbolCatalogStatus::Failed;
            } else {
                guard.entries = entries;
                guard.status = SymbolCatalogStatus::Ready;
            }
        });
}

fn parse_binance_catalog(body: &str, limit: usize) -> Option<Vec<MarketCatalogEntry>> {
    let tickers = parse_binance_tickers(body)?;
    let mut ranked: Vec<(f64, MarketCatalogEntry)> = Vec::new();
    for ticker in tickers {
        if ticker.symbol == "PAXGUSDT" {
            ranked.push((
                ticker.quote_volume.unwrap_or(0.0),
                MarketCatalogEntry {
                    code: "GOLD".to_owned(),
                    label: "GOLD (XAU/USD)".to_owned(),
                },
            ));
            continue;
        }
        let Some(base) = ticker.symbol.strip_suffix("USDT") else {
            continue;
        };
        if base.is_empty()
            || base.len() > 12
            || !base.bytes().all(|b| b.is_ascii_alphanumeric())
            || matches!(
                base,
                "USDC" | "FDUSD" | "TUSD" | "USDP" | "BUSD" | "DAI" | "EUR" | "GBP" | "AUD"
            )
        {
            continue;
        }
        let vol = ticker.quote_volume.unwrap_or(0.0);
        ranked.push((
            vol,
            MarketCatalogEntry {
                code: base.to_owned(),
                label: format!("{base} / USDT"),
            },
        ));
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(limit.min(ranked.len()));
    for (_, entry) in ranked {
        if seen.insert(entry.code.clone()) {
            out.push(entry);
            if out.len() >= limit {
                break;
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

fn build_fx_catalog_entries(fx: &FxRates) -> Vec<MarketCatalogEntry> {
    let mut out = Vec::new();
    let bases = ["USD", "EUR", "GBP", "CHF", "JPY"];
    let quotes = ["TRY", "USD", "EUR", "GBP"];
    for base in bases {
        for quote in quotes {
            if base == quote {
                continue;
            }
            if fx.pair_rate(base, quote).is_some() {
                out.push(MarketCatalogEntry {
                    code: format!("{base}{quote}"),
                    label: format!("{base} / {quote}"),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn market_trend_classifies_thresholds_and_non_finite() {
        assert_eq!(MarketTrend::from_change_pct(2.4), MarketTrend::Bullish);
        assert_eq!(MarketTrend::from_change_pct(0.51), MarketTrend::Bullish);
        assert_eq!(MarketTrend::from_change_pct(0.5), MarketTrend::Flat);
        assert_eq!(MarketTrend::from_change_pct(0.0), MarketTrend::Flat);
        assert_eq!(MarketTrend::from_change_pct(-0.5), MarketTrend::Flat);
        assert_eq!(MarketTrend::from_change_pct(-0.51), MarketTrend::Bearish);
        assert_eq!(MarketTrend::from_change_pct(-4.2), MarketTrend::Bearish);
        assert_eq!(MarketTrend::from_change_pct(f64::NAN), MarketTrend::Flat);
        assert_eq!(
            MarketTrend::from_change_pct(f64::INFINITY),
            MarketTrend::Flat
        );
    }

    #[test]
    fn canonical_market_code_and_pair_mapping() {
        assert_eq!(canonical_market_code("btc"), "BTC");
        assert_eq!(canonical_market_code("SOLUSDT"), "SOL");
        assert_eq!(canonical_market_code("USD/TRY"), "USDTRY");
        assert_eq!(canonical_market_code("PAXGUSDT"), "GOLD");
        assert_eq!(market_display_ticker("USDTRY"), "USD/TRY");
        assert_eq!(market_display_ticker("SOL"), "SOL");
        assert_eq!(binance_pair_for_market("SOL").as_deref(), Some("SOLUSDT"));
        assert_eq!(binance_pair_for_market("GOLD").as_deref(), Some("PAXGUSDT"));
        assert_eq!(binance_pair_for_market("EURTRY"), None);
    }

    #[test]
    fn parses_binance_24hr_ticker_array_with_volume() {
        let payload = r#"[
            {"symbol":"BTCUSDT","lastPrice":"96420.50","priceChangePercent":"2.43","openPrice":"94133.10","highPrice":"97200.00","lowPrice":"93800.00","volume":"12345.6","quoteVolume":"1190000000"},
            {"symbol":"SOLUSDT","lastPrice":"184.50","priceChangePercent":"-1.85","openPrice":"188.00","highPrice":"190.00","lowPrice":"180.00"},
            {"symbol":"PAXGUSDT","lastPrice":"2650.25","priceChangePercent":"0.12"},
            {"symbol":"USDTTRY","lastPrice":"34.86","priceChangePercent":"0.22"},
            {"symbol":"BAD","lastPrice":"-5"}
        ]"#;
        let tickers = parse_binance_tickers(payload).expect("valid Binance array");
        assert_eq!(tickers.len(), 4);
        assert_eq!(tickers[0].symbol, "BTCUSDT");
        assert!((tickers[0].last_price - 96420.50).abs() < 1e-6);
        assert_eq!(tickers[0].quote_volume, Some(1_190_000_000.0));
        assert!(parse_binance_tickers("[]").is_none());
        assert!(parse_binance_tickers("not json").is_none());
    }

    #[test]
    fn parses_er_api_usd_rates_and_computes_any_pair() {
        let payload = r#"{
            "result": "success",
            "base_code": "USD",
            "rates": { "USD": 1, "TRY": 34.85, "EUR": 0.945 }
        }"#;
        let fx = parse_er_api_fx(payload).expect("valid ER-API payload");
        assert!((fx.pair_rate("USD", "TRY").unwrap() - 34.85).abs() < 1e-6);
        assert!((fx.pair_rate("EUR", "TRY").unwrap() - (34.85 / 0.945)).abs() < 1e-6);
        assert!(parse_er_api_fx(r#"{"result":"error","rates":{"TRY":34.8}}"#).is_none());
    }

    #[test]
    fn formats_compact_full_prices_volumes_and_deltas() {
        assert_eq!(format_market_price_compact("BTC", 96_420.5), "$96.4k");
        assert_eq!(format_market_price_compact("ETH", 2_684.5), "$2.68k");
        assert_eq!(format_market_price_compact("GOLD", 950.25), "$950.25");
        assert_eq!(format_market_price_compact("USDTRY", 34.85), "₺34.85");
        assert_eq!(format_market_price_full("BTC", 96_420.4), "$96,420");
        assert_eq!(format_market_price_full("USDTRY", 34.85), "₺34.85");
        assert_eq!(format_market_price_compact("BTC", 0.0), "—");
        assert_eq!(format_market_volume_compact(1_420_000_000.0), "$1.42B");
        assert_eq!(format_market_delta(2.43), "+2.4%");
        assert_eq!(format_market_delta(-1.85), "-1.9%");
        assert_eq!(format_market_delta(0.02), "0.0%");
    }

    #[test]
    fn apply_payload_stores_dynamic_symbols_and_ohlcv_stats() {
        let mut cache = MarketsCache::default();
        let now = Instant::now();
        let binance = vec![BinanceTicker {
            symbol: "SOLUSDT".to_owned(),
            last_price: 184.5,
            change_pct: 3.1,
            open_price: Some(179.0),
            high_price: Some(188.0),
            low_price: Some(176.0),
            volume: Some(500_000.0),
            quote_volume: Some(92_000_000.0),
        }];
        let mut rates = BTreeMap::new();
        rates.insert("TRY".to_owned(), 34.85);
        rates.insert("EUR".to_owned(), 0.945);
        let fx = FxRates { rates };
        let req = vec!["SOL".to_owned(), "EURTRY".to_owned()];
        apply_markets_payload(
            &mut cache,
            &req,
            Some(&binance),
            Some(&fx),
            false,
            None,
            now,
        );
        assert_eq!(cache.status, MarketsStatus::Ok);
        let sol = cache.quote("SOL").expect("SOL quote");
        assert_eq!(sol.trend(), MarketTrend::Bullish);
        assert_eq!(sol.high_24h, Some(188.0));
        assert_eq!(sol.low_24h, Some(176.0));
        assert_eq!(sol.quote_volume_24h, Some(92_000_000.0));
        assert!(cache.quote("EURTRY").is_some());
    }
}
