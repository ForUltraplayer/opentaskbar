use crate::telemetry::*;
use opentaskbar_core::settings::{normalized_crypto_quote, normalized_crypto_symbol};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock};

const KRAKEN_HOST: &str = "api.kraken.com";
const MAX_KRAKEN_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_KRAKEN_CANDLES: usize = 721;
const REQUEST_SPACING: std::time::Duration = std::time::Duration::from_millis(1_100);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CryptoStatus {
    #[default]
    Idle,
    Loading,
    Available,
    Unavailable,
    Failed,
    Stale,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CryptoAssetStatus {
    #[default]
    Unavailable,
    Available,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CryptoAssetSnapshot {
    pub symbol: String,
    pub pair: String,
    pub status: CryptoAssetStatus,
    pub close_price: Option<f64>,
    pub high_price: Option<f64>,
    pub low_price: Option<f64>,
    pub change_percent: Option<f64>,
    pub day_change_percent: Option<f64>,
    pub history: Vec<f64>,
    pub last_closed_at_unix: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CryptoMarketSnapshot {
    pub watchlist: Vec<String>,
    pub quote: String,
    pub period_hours: u32,
    pub retrieved_at_unix_ms: u64,
    pub assets: Vec<CryptoAssetSnapshot>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CryptoCandle {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CryptoFetchOutcome {
    Available(CryptoMarketSnapshot),
    AvailableWithCandles {
        snapshot: CryptoMarketSnapshot,
        candles_by_symbol: BTreeMap<String, Vec<CryptoCandle>>,
    },
}

pub(super) struct CryptoRefreshRequest<'a> {
    pub watchlist: &'a [String],
    pub quote: &'a str,
    pub refresh_minutes: u32,
    pub period_hours: u32,
    pub force: bool,
}

#[derive(Clone, Debug)]
pub struct CryptoCache {
    pub watchlist: Vec<String>,
    pub quote: String,
    pub period_hours: u32,
    pub snapshot: Option<CryptoMarketSnapshot>,
    pub status: CryptoStatus,
    pub loading: bool,
    candles_by_symbol: BTreeMap<String, Vec<CryptoCandle>>,
    last_success: Option<Instant>,
    retry_at: Option<Instant>,
    failures: u8,
    generation: u64,
}

impl CryptoCache {
    #[must_use]
    pub fn candles_for(&self, symbol: &str) -> &[CryptoCandle] {
        self.candles_by_symbol
            .get(symbol)
            .map_or(&[], Vec::as_slice)
    }

    pub fn set_candles_for(&mut self, symbol: impl Into<String>, mut candles: Vec<CryptoCandle>) {
        if candles.len() > MAX_KRAKEN_CANDLES {
            let start = candles.len() - MAX_KRAKEN_CANDLES;
            candles.drain(..start);
        }
        self.candles_by_symbol.insert(symbol.into(), candles);
    }
}

impl Default for CryptoCache {
    fn default() -> Self {
        Self {
            watchlist: Vec::new(),
            quote: String::new(),
            period_hours: 0,
            snapshot: None,
            status: CryptoStatus::Idle,
            loading: false,
            candles_by_symbol: BTreeMap::new(),
            last_success: None,
            retry_at: None,
            failures: 0,
            generation: 0,
        }
    }
}

/// Refreshes every selected spot pair on one worker, spacing public API calls by more than one
/// second and publishing only while the same watchlist, quote and period remain active.
pub fn refresh_crypto(
    cache: &std::sync::Arc<std::sync::Mutex<CryptoCache>>,
    watchlist: &[String],
    quote: &str,
    refresh_minutes: u32,
    period_hours: u32,
    force: bool,
    include_day_change: bool,
) {
    refresh_crypto_with(
        cache,
        CryptoRefreshRequest {
            watchlist,
            quote,
            refresh_minutes,
            period_hours,
            force,
        },
        move |list, quote, hours| {
            fetch_kraken_crypto_snapshot(list, quote, hours, include_day_change)
        },
        spawn_named,
    );
}

pub(super) fn refresh_crypto_with<F, S>(
    cache: &std::sync::Arc<std::sync::Mutex<CryptoCache>>,
    request: CryptoRefreshRequest<'_>,
    fetch: F,
    spawn: S,
) where
    F: FnOnce(&[String], &str, u32) -> Result<CryptoFetchOutcome, String> + Send + 'static,
    S: FnOnce(String, Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()>,
{
    let Some((watchlist, quote, period_hours)) =
        normalize_crypto_settings(request.watchlist, request.quote, request.period_hours)
    else {
        if let Ok(mut guard) = cache.lock() {
            invalidate_crypto_cache(&mut guard);
            guard.status = CryptoStatus::Unavailable;
        }
        return;
    };

    let now = Instant::now();
    let generation = {
        let Ok(mut guard) = cache.lock() else {
            return;
        };
        if guard.watchlist != watchlist
            || guard.quote != quote
            || guard.period_hours != period_hours
        {
            invalidate_crypto_cache(&mut guard);
            guard.watchlist.clone_from(&watchlist);
            guard.quote.clone_from(&quote);
            guard.period_hours = period_hours;
        }
        let interval =
            std::time::Duration::from_secs(u64::from(request.refresh_minutes.clamp(5, 60)) * 60);
        let retry_due = guard.retry_at.is_some_and(|retry_at| now >= retry_at);
        let refresh_due = guard.retry_at.is_none()
            && guard
                .last_success
                .is_none_or(|last_success| now.duration_since(last_success) >= interval);
        if guard.loading || (!request.force && !retry_due && !refresh_due) {
            return;
        }
        guard.loading = true;
        if guard.snapshot.is_none() {
            guard.status = CryptoStatus::Loading;
        }
        guard.generation
    };

    let worker_cache = std::sync::Arc::clone(cache);
    let worker_watchlist = watchlist.clone();
    let worker_quote = quote.clone();
    let work = Box::new(move || {
        let result = fetch(&worker_watchlist, &worker_quote, period_hours);
        complete_crypto_fetch(
            &worker_cache,
            generation,
            &worker_watchlist,
            &worker_quote,
            period_hours,
            result,
            Instant::now(),
        );
    });
    if spawn("opentaskbar-crypto".to_owned(), work).is_err() {
        complete_crypto_fetch(
            cache,
            generation,
            &watchlist,
            &quote,
            period_hours,
            Err("crypto worker could not start".to_owned()),
            now,
        );
    }
}

pub fn clear_crypto_cache(cache: &mut CryptoCache) {
    invalidate_crypto_cache(cache);
}

fn normalize_crypto_settings(
    watchlist: &[String],
    quote: &str,
    period_hours: u32,
) -> Option<(Vec<String>, String, u32)> {
    let mut normalized_watchlist = Vec::with_capacity(watchlist.len());
    for symbol in watchlist {
        let symbol = normalized_crypto_symbol(symbol)?;
        if !normalized_watchlist.contains(&symbol) {
            normalized_watchlist.push(symbol);
        }
    }
    let quote = normalized_crypto_quote(quote)?;
    (!normalized_watchlist.is_empty() && matches!(period_hours, 1 | 24 | 168)).then_some((
        normalized_watchlist,
        quote,
        period_hours,
    ))
}

fn invalidate_crypto_cache(cache: &mut CryptoCache) {
    cache.generation = cache.generation.wrapping_add(1);
    cache.watchlist.clear();
    cache.quote.clear();
    cache.period_hours = 0;
    cache.snapshot = None;
    cache.status = CryptoStatus::Idle;
    cache.loading = false;
    cache.candles_by_symbol.clear();
    cache.last_success = None;
    cache.retry_at = None;
    cache.failures = 0;
}

fn complete_crypto_fetch(
    cache: &std::sync::Arc<std::sync::Mutex<CryptoCache>>,
    generation: u64,
    watchlist: &[String],
    quote: &str,
    period_hours: u32,
    result: Result<CryptoFetchOutcome, String>,
    now: Instant,
) {
    let Ok(mut guard) = cache.lock() else {
        return;
    };
    if guard.generation != generation
        || guard.watchlist != watchlist
        || guard.quote != quote
        || guard.period_hours != period_hours
    {
        return;
    }
    guard.loading = false;
    match result {
        Ok(outcome) => {
            let (snapshot, candles_by_symbol) = match outcome {
                CryptoFetchOutcome::Available(snapshot) => (snapshot, BTreeMap::new()),
                CryptoFetchOutcome::AvailableWithCandles {
                    snapshot,
                    candles_by_symbol,
                } => (snapshot, candles_by_symbol),
            };
            if !valid_crypto_snapshot(&snapshot, watchlist, quote, period_hours) {
                mark_crypto_failure(&mut guard, now);
                return;
            }
            let available = snapshot
                .assets
                .iter()
                .filter(|asset| asset.status == CryptoAssetStatus::Available);
            let stale_after = period_interval_seconds(period_hours).saturating_mul(2);
            let stale = available.clone().any(|asset| {
                asset
                    .last_closed_at_unix
                    .is_some_and(|closed| unix_now_secs().saturating_sub(closed) > stale_after)
            });
            guard.status = if available.count() == 0 {
                CryptoStatus::Unavailable
            } else if stale {
                CryptoStatus::Stale
            } else {
                CryptoStatus::Available
            };
            guard.candles_by_symbol = candles_by_symbol
                .into_iter()
                .filter(|(symbol, _)| watchlist.iter().any(|item| item == symbol))
                .map(|(symbol, mut candles)| {
                    if candles.len() > MAX_KRAKEN_CANDLES {
                        let start = candles.len() - MAX_KRAKEN_CANDLES;
                        candles.drain(..start);
                    }
                    (symbol, candles)
                })
                .collect();
            guard.snapshot = Some(snapshot);
            guard.last_success = Some(now);
            guard.retry_at = None;
            guard.failures = 0;
        }
        Err(_) => mark_crypto_failure(&mut guard, now),
    }
}

fn valid_crypto_snapshot(
    snapshot: &CryptoMarketSnapshot,
    watchlist: &[String],
    quote: &str,
    period_hours: u32,
) -> bool {
    snapshot.watchlist == watchlist
        && snapshot.quote == quote
        && snapshot.period_hours == period_hours
        && snapshot.assets.len() == watchlist.len()
        && snapshot
            .assets
            .iter()
            .zip(watchlist)
            .all(|(asset, symbol)| {
                asset.symbol == *symbol
                    && asset.pair == format!("{symbol}/{quote}")
                    && match asset.status {
                        CryptoAssetStatus::Available => {
                            asset
                                .close_price
                                .is_some_and(|price| price.is_finite() && price > 0.0)
                                && !asset.history.is_empty()
                                && asset
                                    .history
                                    .iter()
                                    .all(|price| price.is_finite() && *price > 0.0)
                                && asset.last_closed_at_unix.is_some()
                        }
                        CryptoAssetStatus::Unavailable => {
                            asset.close_price.is_none()
                                && asset.high_price.is_none()
                                && asset.low_price.is_none()
                                && asset.change_percent.is_none()
                                && asset.day_change_percent.is_none()
                                && asset.history.is_empty()
                                && asset.last_closed_at_unix.is_none()
                        }
                    }
            })
}

fn mark_crypto_failure(cache: &mut CryptoCache, now: Instant) {
    cache.failures = cache.failures.saturating_add(1);
    let backoff_minutes = 2u64.saturating_pow(u32::from(cache.failures - 1)).min(15);
    cache.retry_at = Some(now + std::time::Duration::from_secs(backoff_minutes * 60));
    let has_usable_snapshot = cache.snapshot.as_ref().is_some_and(|snapshot| {
        snapshot
            .assets
            .iter()
            .any(|asset| asset.status == CryptoAssetStatus::Available)
    });
    cache.status = if has_usable_snapshot {
        CryptoStatus::Stale
    } else {
        CryptoStatus::Failed
    };
}

fn fetch_kraken_crypto_snapshot(
    watchlist: &[String],
    quote: &str,
    period_hours: u32,
    include_day_change: bool,
) -> Result<CryptoFetchOutcome, String> {
    let (interval_minutes, point_count) = crypto_period_config(period_hours)
        .ok_or_else(|| "crypto period is unsupported".to_owned())?;
    let mut assets = Vec::with_capacity(watchlist.len());
    let mut candles_by_symbol = BTreeMap::new();
    for (index, symbol) in watchlist.iter().enumerate() {
        if index > 0 {
            std::thread::sleep(REQUEST_SPACING);
        }
        let (mut asset, candles) =
            fetch_kraken_asset(symbol, quote, interval_minutes, point_count)?;
        if !candles.is_empty() {
            candles_by_symbol.insert(symbol.clone(), candles);
        }
        // The one-minute response covers at most twelve hours. Keep the configured
        // minute history and read the rolling day from five-minute closes.
        if include_day_change && period_hours == 1 && asset.status == CryptoAssetStatus::Available {
            std::thread::sleep(REQUEST_SPACING);
            asset.day_change_percent = fetch_kraken_asset(symbol, quote, 5, 288)
                .ok()
                .and_then(|(day, _)| day.day_change_percent);
        }
        assets.push(asset);
    }
    Ok(CryptoFetchOutcome::AvailableWithCandles {
        snapshot: CryptoMarketSnapshot {
            watchlist: watchlist.to_vec(),
            quote: quote.to_owned(),
            period_hours,
            retrieved_at_unix_ms: unix_now_millis(),
            assets,
        },
        candles_by_symbol,
    })
}

fn fetch_kraken_asset(
    symbol: &str,
    quote: &str,
    interval_minutes: u32,
    point_count: usize,
) -> Result<(CryptoAssetSnapshot, Vec<CryptoCandle>), String> {
    let path = format!(
        "/0/public/OHLC?pair={symbol}%2F{quote}&interval={interval_minutes}&assetVersion=1"
    );
    let (status, body) = winhttp_get(KRAKEN_HOST, &path, &[("Accept", "application/json")])
        .ok_or_else(|| "Kraken request failed".to_owned())?;
    if status != 200 {
        return Err(format!("Kraken returned HTTP {status}"));
    }
    parse_kraken_ohlc(&body, symbol, quote, interval_minutes, point_count)
}

pub(super) fn parse_kraken_ohlc(
    body: &str,
    symbol: &str,
    quote: &str,
    interval_minutes: u32,
    point_count: usize,
) -> Result<(CryptoAssetSnapshot, Vec<CryptoCandle>), String> {
    let pair = format!("{symbol}/{quote}");
    let unavailable = || {
        (
            CryptoAssetSnapshot {
                symbol: symbol.to_owned(),
                pair: pair.clone(),
                status: CryptoAssetStatus::Unavailable,
                close_price: None,
                high_price: None,
                low_price: None,
                change_percent: None,
                day_change_percent: None,
                history: Vec::new(),
                last_closed_at_unix: None,
            },
            Vec::new(),
        )
    };
    if body.len() > MAX_KRAKEN_RESPONSE_BYTES {
        return Err("Kraken response exceeds the supported size".to_owned());
    }
    let root: Value =
        serde_json::from_str(body).map_err(|_| "Kraken response is malformed".to_owned())?;
    let errors = root
        .get("error")
        .and_then(Value::as_array)
        .ok_or_else(|| "Kraken response schema is unsupported".to_owned())?;
    if !errors.is_empty() {
        if errors.iter().all(|error| {
            error
                .as_str()
                .is_some_and(|message| message.contains("Unknown asset pair"))
        }) {
            return Ok(unavailable());
        }
        return Err("Kraken returned an API error".to_owned());
    }
    let result = root
        .get("result")
        .and_then(Value::as_object)
        .ok_or_else(|| "Kraken response schema is unsupported".to_owned())?;
    if result.get("last").and_then(Value::as_u64).is_none() {
        return Err("Kraken response is missing its cursor".to_owned());
    }
    let Some(rows) = result.get(&pair).and_then(Value::as_array) else {
        return Ok(unavailable());
    };
    if rows.len() > MAX_KRAKEN_CANDLES {
        return Err("Kraken response has too many candles".to_owned());
    }
    // Kraken documents the final row as the current, uncommitted interval.
    let Some(closed_rows) = rows.get(..rows.len().saturating_sub(1)) else {
        return Ok(unavailable());
    };
    if closed_rows.is_empty() {
        return Ok(unavailable());
    }
    let mut candles = Vec::with_capacity(closed_rows.len());
    for row in closed_rows {
        let fields = row
            .as_array()
            .filter(|fields| fields.len() == 8)
            .ok_or_else(|| "Kraken candle row is malformed".to_owned())?;
        let opened_at = fields[0]
            .as_u64()
            .ok_or_else(|| "Kraken candle timestamp is invalid".to_owned())?;
        let open = fields[1]
            .as_str()
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value > 0.0);
        let high = fields[2]
            .as_str()
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value > 0.0);
        let low = fields[3]
            .as_str()
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value > 0.0);
        let close = fields[4]
            .as_str()
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value > 0.0)
            .ok_or_else(|| "Kraken candle close is invalid".to_owned())?;
        if candles.last().is_some_and(
            |(previous, _, _, _, _): &(u64, Option<f64>, f64, Option<f64>, Option<f64>)| {
                opened_at <= *previous
            },
        ) {
            return Err("Kraken candles are not ordered".to_owned());
        }
        candles.push((opened_at, open, close, high, low));
    }
    let Some((last_opened_at, _, close_price, _, _)) = candles.last().copied() else {
        return Ok(unavailable());
    };
    let history_start = candles.len().saturating_sub(point_count);
    let window = &candles[history_start..];
    let history = window
        .iter()
        .map(|(_, _, price, _, _)| *price)
        .collect::<Vec<_>>();
    let window_candles = window
        .iter()
        .filter_map(|(_, open, close, high, low)| {
            let (open, high, low) = ((*open)?, (*high)?, (*low)?);
            (high >= low).then_some(CryptoCandle {
                open,
                high,
                low,
                close: *close,
            })
        })
        .collect::<Vec<_>>();
    let high_price = window
        .iter()
        .filter_map(|(_, _, _, high, _)| *high)
        .reduce(f64::max);
    let low_price = window
        .iter()
        .filter_map(|(_, _, _, _, low)| *low)
        .reduce(f64::min);
    let change_percent = (candles.len() > point_count)
        .then(|| {
            let previous = candles[candles.len() - point_count - 1].2;
            (close_price / previous - 1.0) * 100.0
        })
        .filter(|change| change.is_finite());
    let day_change_percent = last_opened_at.checked_sub(86_400).and_then(|start| {
        let index = candles
            .binary_search_by_key(&start, |candle| candle.0)
            .ok()?;
        let change = (close_price / candles[index].2 - 1.0) * 100.0;
        change.is_finite().then_some(change)
    });
    Ok((
        CryptoAssetSnapshot {
            symbol: symbol.to_owned(),
            pair,
            status: CryptoAssetStatus::Available,
            close_price: Some(close_price),
            high_price,
            low_price,
            change_percent,
            day_change_percent,
            history,
            last_closed_at_unix: Some(
                last_opened_at.saturating_add(u64::from(interval_minutes) * 60),
            ),
        },
        window_candles,
    ))
}

// ---- Live-fetched Kraken Spot symbol catalog (zero hardcoded fallback) ----

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CryptoCatalog {
    pub quotes: Vec<String>,
    pub assets_by_quote: BTreeMap<String, Vec<String>>,
}

impl CryptoCatalog {
    #[must_use]
    pub fn assets_for_quote(&self, quote: &str) -> &[String] {
        self.assets_by_quote
            .get(&quote.trim().to_ascii_uppercase())
            .map_or(&[], Vec::as_slice)
    }
}

#[derive(Default)]
struct CryptoCatalogState {
    status: SymbolCatalogStatus,
    catalog: CryptoCatalog,
}

static CRYPTO_CATALOG: OnceLock<Mutex<CryptoCatalogState>> = OnceLock::new();

const MAX_CRYPTO_CATALOG_CACHE_BYTES: usize = 512 * 1024;

fn crypto_catalog_cache_path() -> std::path::PathBuf {
    catalog_cache_path("crypto-catalog.json")
}

#[must_use]
pub fn crypto_catalog_snapshot() -> (SymbolCatalogStatus, CryptoCatalog) {
    let lock = CRYPTO_CATALOG.get_or_init(|| Mutex::new(CryptoCatalogState::default()));
    let guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    (guard.status, guard.catalog.clone())
}

/// Starts a one-shot background HTTPS fetch of Kraken's public Spot AssetPairs catalog.
pub fn ensure_crypto_catalog_loaded() {
    let lock = CRYPTO_CATALOG.get_or_init(|| Mutex::new(CryptoCatalogState::default()));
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
        if let Some(catalog) = load_fresh_catalog::<CryptoCatalog>(
            &crypto_catalog_cache_path(),
            MAX_CRYPTO_CATALOG_CACHE_BYTES,
        ) && !catalog.quotes.is_empty()
        {
            guard.catalog = catalog;
            guard.status = SymbolCatalogStatus::Ready;
            return;
        }
        guard.status = SymbolCatalogStatus::Loading;
    }
    spawn_crypto_catalog_worker(lock);
}

pub fn reload_crypto_catalog() {
    let lock = CRYPTO_CATALOG.get_or_init(|| Mutex::new(CryptoCatalogState::default()));
    {
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.status == SymbolCatalogStatus::Loading {
            return;
        }
        guard.status = SymbolCatalogStatus::Loading;
    }
    spawn_crypto_catalog_worker(lock);
}

fn spawn_crypto_catalog_worker(lock: &'static Mutex<CryptoCatalogState>) {
    ensure_catalog_worker(
        lock,
        "otb-crypto-catalog",
        || {
            winhttp_get_catalog(
                KRAKEN_HOST,
                "/0/public/AssetPairs",
                &[("Accept", "application/json")],
            )
            .filter(|(status, _)| *status == 200)
            .and_then(|(_, body)| parse_kraken_asset_pairs(&body))
        },
        |lock, catalog| {
            if catalog.quotes.is_empty() {
                return false;
            }
            {
                let mut guard = lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.catalog = catalog.clone();
                guard.status = SymbolCatalogStatus::Ready;
            }
            store_catalog(&crypto_catalog_cache_path(), &catalog);
            true
        },
    );
}

impl CatalogStatusState for CryptoCatalogState {
    fn catalog_status_mut(&mut self) -> &mut SymbolCatalogStatus {
        &mut self.status
    }
}

fn normalize_kraken_ticker(raw: &str) -> String {
    match raw.trim().to_ascii_uppercase().as_str() {
        "XBT" => "BTC".to_owned(),
        "XDG" => "DOGE".to_owned(),
        other => other.to_owned(),
    }
}

pub(super) fn parse_kraken_asset_pairs(body: &str) -> Option<CryptoCatalog> {
    let root: Value = serde_json::from_str(body).ok()?;
    let result = root.get("result")?.as_object()?;
    let mut by_quote: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for entry in result.values() {
        if entry
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.eq_ignore_ascii_case("online"))
        {
            continue;
        }
        let Some(wsname) = entry.get("wsname").and_then(Value::as_str) else {
            continue;
        };
        let Some((raw_base, raw_quote)) = wsname.split_once('/') else {
            continue;
        };
        let base = normalize_kraken_ticker(raw_base);
        let quote = normalize_kraken_ticker(raw_quote);
        let (Some(base), Some(quote)) = (
            normalized_crypto_symbol(&base),
            normalized_crypto_quote(&quote),
        ) else {
            continue;
        };
        by_quote.entry(quote).or_default().insert(base);
    }
    let quotes: Vec<String> = by_quote.keys().cloned().collect();
    let assets_by_quote: BTreeMap<String, Vec<String>> = by_quote
        .into_iter()
        .map(|(q, assets)| (q, assets.into_iter().collect()))
        .collect();
    (!quotes.is_empty()).then_some(CryptoCatalog {
        quotes,
        assets_by_quote,
    })
}

fn crypto_period_config(period_hours: u32) -> Option<(u32, usize)> {
    match period_hours {
        1 => Some((1, 60)),
        24 => Some((60, 24)),
        168 => Some((240, 42)),
        _ => None,
    }
}

fn period_interval_seconds(period_hours: u32) -> u64 {
    crypto_period_config(period_hours).map_or(0, |(interval, _)| u64::from(interval) * 60)
}
