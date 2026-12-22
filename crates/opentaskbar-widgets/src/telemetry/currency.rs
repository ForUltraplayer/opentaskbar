use crate::telemetry::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock};

const ECB_HOST: &str = "data-api.ecb.europa.eu";
const YAHOO_FX_HOST: &str = "query1.finance.yahoo.com";
const FX_OPEN_HOST: &str = "open.er-api.com";
const FX_OPEN_PATH: &str = "/v6/latest/EUR";
const MAX_FX_OPEN_BYTES: usize = 256 * 1024;
const OBSERVATIONS_PER_SERIES: usize = 40;
const MAX_ECB_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_ECB_ROWS: usize = 4_096;
const HISTORY_POINTS: usize = 30;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CurrencyStatus {
    #[default]
    Idle,
    Loading,
    Available,
    Unavailable,
    Failed,
    Stale,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CurrencyRatePoint {
    pub date: String,
    pub value: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CurrencyQuoteSnapshot {
    pub base: String,
    pub quote: String,
    pub published_on: String,
    pub latest_reference_date: String,
    pub retrieved_at_unix_ms: u64,
    pub rate: f64,
    pub change_percent: Option<f64>,
    pub history: Vec<CurrencyRatePoint>,
    pub eur_to_quote: Option<f64>,
    pub gbp_to_quote: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CurrencyFetchOutcome {
    Available(CurrencyQuoteSnapshot),
    Unavailable,
}

#[derive(Clone, Debug)]
pub struct CurrencyCache {
    pub base: String,
    pub quote: String,
    pub snapshot: Option<CurrencyQuoteSnapshot>,
    pub status: CurrencyStatus,
    pub loading: bool,
    last_success: Option<Instant>,
    retry_at: Option<Instant>,
    failures: u8,
    generation: u64,
}

impl Default for CurrencyCache {
    fn default() -> Self {
        Self {
            base: String::new(),
            quote: String::new(),
            snapshot: None,
            status: CurrencyStatus::Idle,
            loading: false,
            last_success: None,
            retry_at: None,
            failures: 0,
            generation: 0,
        }
    }
}

pub(super) type EcbRates = BTreeMap<String, BTreeMap<String, f64>>;
/// Refreshes all configured currency pairs in a single batched ECB request; empty caches are
/// hydrated from the last verified on-disk snapshot on the worker thread when available.
pub fn refresh_currency_batch(
    entries: &[(
        String,
        String,
        std::sync::Arc<std::sync::Mutex<CurrencyCache>>,
    )],
    refresh_minutes: u32,
    force: bool,
) {
    if entries.is_empty() {
        return;
    }
    let needs_hydration = entries
        .iter()
        .any(|(_, _, cache)| cache.lock().is_ok_and(|g| g.snapshot.is_none()));

    let now = Instant::now();
    let interval = std::time::Duration::from_secs(u64::from(refresh_minutes.clamp(15, 120)) * 60);
    let mut claimed: Vec<(
        String,
        String,
        u64,
        std::sync::Arc<std::sync::Mutex<CurrencyCache>>,
    )> = Vec::new();
    let mut codes = BTreeSet::new();

    for (raw_base, raw_quote, cache) in entries {
        let Some((base, quote)) = normalize_currency_pair(raw_base, raw_quote) else {
            if let Ok(mut guard) = cache.lock() {
                invalidate_currency_cache(&mut guard);
                guard.status = CurrencyStatus::Unavailable;
            }
            continue;
        };
        let Ok(mut guard) = cache.lock() else {
            continue;
        };
        if guard.base != base || guard.quote != quote {
            invalidate_currency_cache(&mut guard);
            guard.base.clone_from(&base);
            guard.quote.clone_from(&quote);
        }
        let retry_due = guard.retry_at.is_some_and(|retry_at| now >= retry_at);
        let refresh_due = guard.retry_at.is_none()
            && guard
                .last_success
                .is_none_or(|last_success| now.duration_since(last_success) >= interval);
        if guard.loading || (!force && !retry_due && !refresh_due) {
            continue;
        }
        guard.loading = true;
        if guard.snapshot.is_none() {
            guard.status = CurrencyStatus::Loading;
        }
        let generation = guard.generation;
        drop(guard);
        if base != "EUR" {
            codes.insert(base.clone());
        }
        if quote != "EUR" {
            codes.insert(quote.clone());
        }
        claimed.push((base, quote, generation, std::sync::Arc::clone(cache)));
    }

    if claimed.is_empty() {
        return;
    }

    let path = ecb_batch_path(&codes);
    let worker_claimed = claimed.clone();
    let spawned = spawn_named(
        "opentaskbar-currency".to_owned(),
        Box::new(move || {
            // Hydrate empty caches from the last verified on-disk snapshots here, off the UI
            // thread, so a restart still shows data before the network answers.
            if needs_hydration {
                hydrate_currency_caches(
                    &worker_claimed,
                    load_disk_ecb_rates().as_ref(),
                    load_disk_open_er().as_ref(),
                );
            }
            let ecb_fetched = winhttp_get_catalog(ECB_HOST, &path, &[("Accept", "text/csv")])
                .ok_or_else(|| "ECB request failed".to_owned())
                .and_then(|(status, body)| {
                    if status != 200 {
                        return Err(format!("ECB returned HTTP {status}"));
                    }
                    let rates = parse_ecb_rates_csv(&body)?;
                    save_disk_ecb_csv(&body);
                    Ok(rates)
                });
            let mut unresolved = Vec::new();
            let mut resolved = Vec::new();
            match &ecb_fetched {
                Ok(rates) => {
                    for item in worker_claimed {
                        if let Some(snapshot) = build_currency_snapshot(rates, &item.0, &item.1) {
                            resolved.push((item, CurrencyFetchOutcome::Available(snapshot)));
                        } else {
                            unresolved.push(item);
                        }
                    }
                }
                Err(_) => {
                    unresolved = worker_claimed;
                }
            }
            // Any pair not published by ECB (e.g. RUB/TRY, AZN/TRY, AED/USD) first fetches
            // 1-month daily USD-pivoted history from Yahoo Finance so the hoverable chart and
            // daily change % work, then falls back to open.er-api.com spot rates if needed.
            let yahoo_series = if unresolved.is_empty() {
                BTreeMap::new()
            } else {
                let mut yahoo_codes = BTreeSet::new();
                for (base, quote, _, _) in &unresolved {
                    if base != "USD" {
                        yahoo_codes.insert(base.clone());
                    }
                    if quote != "USD" {
                        yahoo_codes.insert(quote.clone());
                    }
                }
                fetch_yahoo_usd_series_batch(&yahoo_codes)
            };
            let mut still_unresolved = Vec::new();
            for item in unresolved {
                if let Some(snapshot) = build_yahoo_fx_snapshot(&yahoo_series, &item.0, &item.1) {
                    resolved.push((item, CurrencyFetchOutcome::Available(snapshot)));
                } else {
                    still_unresolved.push(item);
                }
            }
            let open_er = if still_unresolved.is_empty() {
                None
            } else {
                fetch_open_er_snapshot().ok()
            };
            let done_at = Instant::now();
            for ((base, quote, generation, cache), outcome) in resolved {
                complete_currency_fetch(&cache, generation, &base, &quote, Ok(outcome), done_at);
            }
            for (base, quote, generation, cache) in still_unresolved {
                let result = if let Some(fx) = open_er.as_ref() {
                    Ok(build_open_er_snapshot(fx, &base, &quote).map_or(
                        CurrencyFetchOutcome::Unavailable,
                        CurrencyFetchOutcome::Available,
                    ))
                } else if let Err(ref error) = ecb_fetched {
                    Err(error.clone())
                } else {
                    Ok(CurrencyFetchOutcome::Unavailable)
                };
                complete_currency_fetch(&cache, generation, &base, &quote, result, done_at);
            }
        }),
    )
    .is_ok();

    if !spawned {
        for (base, quote, generation, cache) in claimed {
            complete_currency_fetch(
                &cache,
                generation,
                &base,
                &quote,
                Err("currency worker could not start".to_owned()),
                now,
            );
        }
    }
}

pub fn clear_currency_cache(cache: &mut CurrencyCache) {
    invalidate_currency_cache(cache);
}

fn invalidate_currency_cache(cache: &mut CurrencyCache) {
    cache.generation = cache.generation.wrapping_add(1);
    cache.base.clear();
    cache.quote.clear();
    cache.snapshot = None;
    cache.status = CurrencyStatus::Idle;
    cache.loading = false;
    cache.last_success = None;
    cache.retry_at = None;
    cache.failures = 0;
}

/// Fills caches that still have no snapshot from the last verified on-disk reads. Runs on
/// the currency worker, never on the UI thread.
fn hydrate_currency_caches(
    entries: &[(
        String,
        String,
        u64,
        std::sync::Arc<std::sync::Mutex<CurrencyCache>>,
    )],
    disk_rates: Option<&EcbRates>,
    disk_open_er: Option<&OpenErSnapshot>,
) {
    for (base, quote, generation, cache) in entries {
        let Ok(mut guard) = cache.lock() else {
            continue;
        };
        if guard.generation != *generation || guard.snapshot.is_some() {
            continue;
        }
        if let Some(snapshot) = disk_rates
            .and_then(|rates| build_currency_snapshot(rates, base, quote))
            .or_else(|| disk_open_er.and_then(|fx| build_open_er_snapshot(fx, base, quote)))
        {
            guard.status = if snapshot.published_on < snapshot.latest_reference_date {
                CurrencyStatus::Stale
            } else {
                CurrencyStatus::Available
            };
            guard.snapshot = Some(snapshot);
        }
    }
}

fn complete_currency_fetch(
    cache: &std::sync::Arc<std::sync::Mutex<CurrencyCache>>,
    generation: u64,
    base: &str,
    quote: &str,
    result: Result<CurrencyFetchOutcome, String>,
    now: Instant,
) {
    let Ok(mut guard) = cache.lock() else {
        return;
    };
    if guard.generation != generation || guard.base != base || guard.quote != quote {
        return;
    }
    guard.loading = false;
    match result {
        Ok(CurrencyFetchOutcome::Available(snapshot)) => {
            if snapshot.base != base || snapshot.quote != quote {
                mark_currency_failure(&mut guard, now);
                return;
            }
            guard.status = if snapshot.published_on < snapshot.latest_reference_date {
                CurrencyStatus::Stale
            } else {
                CurrencyStatus::Available
            };
            guard.snapshot = Some(snapshot);
            guard.last_success = Some(now);
            guard.retry_at = None;
            guard.failures = 0;
        }
        Ok(CurrencyFetchOutcome::Unavailable) => {
            guard.snapshot = None;
            guard.status = CurrencyStatus::Unavailable;
            guard.last_success = Some(now);
            guard.retry_at = None;
            guard.failures = 0;
        }
        Err(_) => mark_currency_failure(&mut guard, now),
    }
}

fn mark_currency_failure(cache: &mut CurrencyCache, now: Instant) {
    cache.failures = cache.failures.saturating_add(1);
    let backoff_minutes = 2u64.saturating_pow(u32::from(cache.failures - 1)).min(15);
    cache.retry_at = Some(now + std::time::Duration::from_secs(backoff_minutes * 60));
    cache.status = if cache.snapshot.is_some() {
        CurrencyStatus::Stale
    } else {
        CurrencyStatus::Failed
    };
}

#[cfg(test)]
pub(super) fn refresh_currency_with<F, S>(
    cache: &std::sync::Arc<std::sync::Mutex<CurrencyCache>>,
    base: &str,
    quote: &str,
    refresh_minutes: u32,
    force: bool,
    fetch: F,
    spawn: S,
) where
    F: FnOnce(&str, &str) -> Result<CurrencyFetchOutcome, String> + Send + 'static,
    S: FnOnce(String, Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()>,
{
    let Some((base, quote)) = normalize_currency_pair(base, quote) else {
        if let Ok(mut guard) = cache.lock() {
            invalidate_currency_cache(&mut guard);
            guard.status = CurrencyStatus::Unavailable;
        }
        return;
    };

    let now = Instant::now();
    let generation = {
        let Ok(mut guard) = cache.lock() else {
            return;
        };
        if guard.base != base || guard.quote != quote {
            invalidate_currency_cache(&mut guard);
            guard.base.clone_from(&base);
            guard.quote.clone_from(&quote);
        }
        let interval =
            std::time::Duration::from_secs(u64::from(refresh_minutes.clamp(15, 120)) * 60);
        let retry_due = guard.retry_at.is_some_and(|retry_at| now >= retry_at);
        let refresh_due = guard.retry_at.is_none()
            && guard
                .last_success
                .is_none_or(|last_success| now.duration_since(last_success) >= interval);
        if guard.loading || (!force && !retry_due && !refresh_due) {
            return;
        }
        guard.loading = true;
        if guard.snapshot.is_none() {
            guard.status = CurrencyStatus::Loading;
        }
        guard.generation
    };

    let worker_cache = std::sync::Arc::clone(cache);
    let worker_base = base.clone();
    let worker_quote = quote.clone();
    let work = Box::new(move || {
        let result = fetch(&worker_base, &worker_quote);
        complete_currency_fetch(
            &worker_cache,
            generation,
            &worker_base,
            &worker_quote,
            result,
            Instant::now(),
        );
    });
    if spawn("opentaskbar-currency".to_owned(), work).is_err() {
        complete_currency_fetch(
            cache,
            generation,
            &base,
            &quote,
            Err("currency worker could not start".to_owned()),
            now,
        );
    }
}

#[cfg(test)]
const ECB_RATES_SHARE_WINDOW: std::time::Duration = std::time::Duration::from_secs(60);

#[cfg(test)]
pub(super) struct EcbRatesMemo {
    slot: std::sync::Mutex<Option<(Instant, std::sync::Arc<EcbRates>)>>,
}

#[cfg(test)]
impl EcbRatesMemo {
    pub(super) const fn new() -> Self {
        Self {
            slot: std::sync::Mutex::new(None),
        }
    }

    /// Returns rates fetched within `window` of `now`, or runs `fetch` once. The lock is held
    /// while fetching, so workers for several pairs started together wait for one request
    /// instead of each downloading the same document. Failures are never memoized.
    pub(super) fn get_or_fetch(
        &self,
        now: Instant,
        window: std::time::Duration,
        fetch: impl FnOnce() -> Result<EcbRates, String>,
    ) -> Result<std::sync::Arc<EcbRates>, String> {
        let mut slot = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((fetched_at, rates)) = slot.as_ref()
            && now.saturating_duration_since(*fetched_at) < window
        {
            return Ok(std::sync::Arc::clone(rates));
        }
        // Holding the lock across `fetch` is deliberate (see above): concurrent pairs wait
        // for this download instead of starting their own.
        let rates = std::sync::Arc::new(fetch()?);
        *slot = Some((now, std::sync::Arc::clone(&rates)));
        drop(slot);
        Ok(rates)
    }
}

#[cfg(test)]
pub(super) fn shared_currency_snapshot(
    memo: &EcbRatesMemo,
    now: Instant,
    base: &str,
    quote: &str,
    fetch_rates: impl FnOnce() -> Result<EcbRates, String>,
) -> Result<CurrencyFetchOutcome, String> {
    let rates = memo.get_or_fetch(now, ECB_RATES_SHARE_WINDOW, fetch_rates)?;
    Ok(build_currency_snapshot(&rates, base, quote).map_or(
        CurrencyFetchOutcome::Unavailable,
        CurrencyFetchOutcome::Available,
    ))
}

/// Independent caches of the additional currency pairs, keyed by their dock widget ID
/// (`currency:EUR-TRY`). The primary pair keeps the runtime's original cache, so its state
/// survives unchanged when pairs are added or removed.
#[derive(Debug, Default)]
pub struct CurrencyPairCaches {
    caches: BTreeMap<String, std::sync::Arc<std::sync::Mutex<CurrencyCache>>>,
}

impl CurrencyPairCaches {
    /// The cache of `id`, created on first use.
    pub fn cache_for(&mut self, id: &str) -> std::sync::Arc<std::sync::Mutex<CurrencyCache>> {
        std::sync::Arc::clone(self.caches.entry(id.to_ascii_lowercase()).or_default())
    }

    pub fn get(&self, id: &str) -> Option<std::sync::Arc<std::sync::Mutex<CurrencyCache>>> {
        self.caches
            .get(&id.to_ascii_lowercase())
            .map(std::sync::Arc::clone)
    }

    /// Drops caches of pairs that are no longer configured.
    pub fn retain_ids(&mut self, ids: &[String]) {
        self.caches
            .retain(|key, _| ids.iter().any(|id| id.eq_ignore_ascii_case(key)));
    }

    pub fn len(&self) -> usize {
        self.caches.len()
    }

    pub fn is_empty(&self) -> bool {
        self.caches.is_empty()
    }
}

pub(super) fn parse_yahoo_fx_chart_json(body: &str) -> Option<BTreeMap<String, f64>> {
    if body.len() > MAX_FX_OPEN_BYTES {
        return None;
    }
    let parsed: serde_json::Value = serde_json::from_str(body).ok()?;
    let result = parsed.get("chart")?.get("result")?.as_array()?.first()?;
    let timestamps = result.get("timestamp")?.as_array()?;
    let closes = result
        .get("indicators")?
        .get("quote")?
        .as_array()?
        .first()?
        .get("close")?
        .as_array()?;
    let mut series = BTreeMap::new();
    for (ts_val, close_val) in timestamps.iter().zip(closes.iter()) {
        let Some(ts) = ts_val.as_i64().filter(|v| *v > 0) else {
            continue;
        };
        let Some(close) = close_val.as_f64().filter(|v| v.is_finite() && *v > 0.0) else {
            continue;
        };
        series.insert(format_unix_iso_date(ts), close);
    }
    (!series.is_empty()).then_some(series)
}

fn fetch_yahoo_usd_series_batch(codes: &BTreeSet<String>) -> EcbRates {
    let mut out = EcbRates::new();
    for code in codes {
        let path = format!("/v8/finance/chart/{code}=X?range=1mo&interval=1d");
        let headers = [
            ("User-Agent", "Mozilla/5.0"),
            ("Accept", "application/json"),
        ];
        if let Some((200, body)) = winhttp_get_catalog(YAHOO_FX_HOST, &path, &headers)
            && let Some(series) = parse_yahoo_fx_chart_json(&body)
        {
            out.insert(code.clone(), series);
        }
    }
    out
}

pub(super) fn build_yahoo_fx_snapshot(
    rates: &EcbRates,
    base: &str,
    quote: &str,
) -> Option<CurrencyQuoteSnapshot> {
    let (base, quote) = normalize_currency_pair(base, quote)?;
    let usd_rate = |code: &str, date: &str| -> Option<f64> {
        if code == "USD" {
            Some(1.0)
        } else {
            rates.get(code)?.get(date).copied()
        }
    };
    let candidate_dates: BTreeSet<&str> = if base == "USD" {
        rates.get(&quote)?.keys().map(String::as_str).collect()
    } else if quote == "USD" {
        rates.get(&base)?.keys().map(String::as_str).collect()
    } else {
        let b = rates.get(&base)?;
        let q = rates.get(&quote)?;
        b.keys()
            .filter(|d| q.contains_key(*d))
            .map(String::as_str)
            .collect()
    };
    let mut derived: Vec<(String, f64)> = Vec::new();
    for date in candidate_dates {
        if let (Some(b), Some(q)) = (usd_rate(&base, date), usd_rate(&quote, date))
            && let Some(rate) = checked_exchange_rate(q, b)
        {
            derived.push((date.to_owned(), rate));
        }
    }
    if derived.is_empty() {
        return None;
    }
    let start = derived.len().saturating_sub(HISTORY_POINTS);
    let recent = &derived[start..];
    let current = recent.last()?;
    let change_percent = recent
        .len()
        .checked_sub(2)
        .and_then(|idx| recent.get(idx))
        .and_then(|prev| {
            let pct = ((current.1 - prev.1) / prev.1) * 100.0;
            pct.is_finite().then_some(pct)
        });
    let history = recent
        .iter()
        .map(|(date, value)| CurrencyRatePoint {
            date: date.clone(),
            value: Some(*value),
        })
        .collect();
    Some(CurrencyQuoteSnapshot {
        base,
        quote,
        published_on: current.0.clone(),
        latest_reference_date: current.0.clone(),
        retrieved_at_unix_ms: unix_now_millis(),
        rate: current.1,
        change_percent,
        history,
        eur_to_quote: None,
        gbp_to_quote: None,
    })
}

fn open_er_disk_cache_path() -> std::path::PathBuf {
    opentaskbar_core::paths::shared_app_data_dir()
        .join("rust-cache")
        .join("fx-latest.json")
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct OpenErSnapshot {
    pub date: String,
    pub rates: BTreeMap<String, f64>,
}

fn format_unix_iso_date(unix_secs: i64) -> String {
    let (year, month, day) = opentaskbar_core::civil_from_days(unix_secs.div_euclid(86_400));
    format!("{year:04}-{month:02}-{day:02}")
}

pub(super) fn parse_open_er_json(body: &str) -> Result<OpenErSnapshot, String> {
    if body.len() > MAX_FX_OPEN_BYTES {
        return Err("FX response exceeds supported size".to_owned());
    }
    let parsed: serde_json::Value =
        serde_json::from_str(body).map_err(|_| "FX JSON is malformed".to_owned())?;
    if parsed.get("result").and_then(serde_json::Value::as_str) != Some("success") {
        return Err("FX response did not succeed".to_owned());
    }
    let unix = parsed
        .get("time_last_update_unix")
        .and_then(serde_json::Value::as_i64)
        .filter(|ts| *ts > 0)
        .ok_or_else(|| "FX timestamp is missing".to_owned())?;
    let rates_obj = parsed
        .get("rates")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| "FX rates map is missing".to_owned())?;
    let mut rates = BTreeMap::new();
    for (code, val) in rates_obj {
        if valid_currency_code(code)
            && let Some(rate) = val.as_f64()
            && rate.is_finite()
            && rate > 0.0
        {
            rates.insert(code.clone(), rate);
        }
    }
    if rates.is_empty() {
        return Err("FX rates map is empty".to_owned());
    }
    rates.entry("EUR".to_owned()).or_insert(1.0);
    Ok(OpenErSnapshot {
        date: format_unix_iso_date(unix),
        rates,
    })
}

pub(super) fn build_open_er_snapshot(
    fx: &OpenErSnapshot,
    base: &str,
    quote: &str,
) -> Option<CurrencyQuoteSnapshot> {
    let (base, quote) = normalize_currency_pair(base, quote)?;
    let base_per_eur = if base == "EUR" {
        1.0
    } else {
        *fx.rates.get(&base)?
    };
    let quote_per_eur = if quote == "EUR" {
        1.0
    } else {
        *fx.rates.get(&quote)?
    };
    let rate = quote_per_eur / base_per_eur;
    if !rate.is_finite() || rate <= 0.0 {
        return None;
    }
    let eur_to_quote = (quote != "EUR").then_some(quote_per_eur);
    let gbp_to_quote = fx
        .rates
        .get("GBP")
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|gbp_per_eur| quote_per_eur / gbp_per_eur);
    Some(CurrencyQuoteSnapshot {
        base,
        quote,
        published_on: fx.date.clone(),
        latest_reference_date: fx.date.clone(),
        retrieved_at_unix_ms: unix_now_millis(),
        rate,
        change_percent: None,
        history: vec![CurrencyRatePoint {
            date: fx.date.clone(),
            value: Some(rate),
        }],
        eur_to_quote,
        gbp_to_quote,
    })
}

fn load_disk_open_er() -> Option<OpenErSnapshot> {
    load_json_cache(&open_er_disk_cache_path(), MAX_FX_OPEN_BYTES, |body| {
        parse_open_er_json(body).ok()
    })
}

fn save_disk_open_er(body: &str) {
    if body.len() > MAX_FX_OPEN_BYTES {
        return;
    }
    let _ = atomic_write_file(&open_er_disk_cache_path(), body.as_bytes());
}

fn fetch_open_er_snapshot() -> Result<OpenErSnapshot, String> {
    let now = Instant::now();
    if let Some(body) = cached_open_er_body("EUR", now) {
        return parse_open_er_json(&body);
    }
    let (status, body) = winhttp_get_catalog(
        FX_OPEN_HOST,
        FX_OPEN_PATH,
        &[("Accept", "application/json")],
    )
    .ok_or_else(|| "FX request failed".to_owned())?;
    if status != 200 {
        return Err(format!("FX returned HTTP {status}"));
    }
    let parsed = parse_open_er_json(&body)?;
    save_disk_open_er(&body);
    publish_open_er_body("EUR", now, &body);
    Ok(parsed)
}

/// One shared `open.er-api.com` response body per base currency for the currency and
/// markets widgets. The provider updates its rates at most once a day, so a body fetched
/// by either widget is reused by the other for one markets poll interval instead of
/// opening a second request. Keyed by base currency: the currency widget reads the EUR
/// base and markets the USD base, and their rate maps are not interchangeable.
type OpenErBodySlot = Mutex<std::collections::HashMap<String, (Instant, std::sync::Arc<String>)>>;
static OPEN_ER_BODY: OnceLock<OpenErBodySlot> = OnceLock::new();
const OPEN_ER_SHARE_WINDOW: Duration = Duration::from_secs(300);

fn open_er_body_slot() -> &'static OpenErBodySlot {
    OPEN_ER_BODY.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

pub(super) fn cached_open_er_body(base: &str, now: Instant) -> Option<std::sync::Arc<String>> {
    let slot = open_er_body_slot().lock().ok()?;
    let (fetched_at, body) = slot.get(base)?;
    if now.saturating_duration_since(*fetched_at) >= OPEN_ER_SHARE_WINDOW {
        return None;
    }
    let body = std::sync::Arc::clone(body);
    drop(slot);
    Some(body)
}

pub(super) fn publish_open_er_body(base: &str, now: Instant, body: &str) -> std::sync::Arc<String> {
    let body = std::sync::Arc::new(body.to_owned());
    if let Ok(mut slot) = open_er_body_slot().lock() {
        slot.insert(base.to_owned(), (now, std::sync::Arc::clone(&body)));
    }
    body
}

fn ecb_disk_cache_path() -> std::path::PathBuf {
    opentaskbar_core::paths::shared_app_data_dir()
        .join("rust-cache")
        .join("ecb-rates.csv")
}

fn load_disk_ecb_rates() -> Option<EcbRates> {
    let path = ecb_disk_cache_path();
    let meta = std::fs::metadata(&path).ok()?;
    if meta.len() > MAX_ECB_RESPONSE_BYTES as u64 {
        return None;
    }
    let body = std::fs::read_to_string(&path).ok()?;
    parse_ecb_rates_csv(&body).ok()
}

fn save_disk_ecb_csv(body: &str) {
    if body.len() > MAX_ECB_RESPONSE_BYTES {
        return;
    }
    let path = ecb_disk_cache_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("csv.tmp");
    if std::fs::write(&tmp, body).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

fn ecb_batch_path(codes: &BTreeSet<String>) -> String {
    let key = codes.iter().cloned().collect::<Vec<_>>().join("+");
    format!(
        "/service/data/EXR/D.{key}.EUR.SP00.A?lastNObservations={OBSERVATIONS_PER_SERIES}&format=csvdata&detail=dataonly"
    )
}

fn ecb_catalog_path() -> &'static str {
    "/service/data/EXR/D..EUR.SP00.A?lastNObservations=1&format=csvdata&detail=dataonly"
}

pub(super) fn normalize_currency_pair(base: &str, quote: &str) -> Option<(String, String)> {
    let base = base.trim().to_ascii_uppercase();
    let quote = quote.trim().to_ascii_uppercase();
    (base != quote && valid_currency_code(&base) && valid_currency_code(&quote))
        .then_some((base, quote))
}

// ---- Live-fetched ECB currency catalog (zero hardcoded fallback) ----

#[derive(Default)]
struct CurrencyCatalogState {
    status: SymbolCatalogStatus,
    codes: Vec<String>,
}

static CURRENCY_CATALOG: OnceLock<Mutex<CurrencyCatalogState>> = OnceLock::new();

const MAX_CURRENCY_CATALOG_CACHE_BYTES: usize = 64 * 1024;

fn currency_catalog_cache_path() -> std::path::PathBuf {
    catalog_cache_path("currency-catalog.json")
}

#[must_use]
pub fn currency_catalog_snapshot() -> (SymbolCatalogStatus, Vec<String>) {
    let lock = CURRENCY_CATALOG.get_or_init(|| Mutex::new(CurrencyCatalogState::default()));
    let guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    (guard.status, guard.codes.clone())
}

fn record_currency_catalog_from_rates(rates: &EcbRates) {
    let Some(latest_date) = rates.values().flat_map(BTreeMap::keys).max() else {
        return;
    };
    // Keep only currencies published on the latest ECB reference date (excludes retired series).
    let mut codes: BTreeSet<String> = rates
        .iter()
        .filter(|(_, series)| series.keys().max().is_some_and(|d| d == latest_date))
        .map(|(code, _)| code.clone())
        .collect();
    if codes.is_empty() {
        return;
    }
    codes.insert("EUR".to_owned());
    let codes: Vec<String> = codes.into_iter().collect();
    let lock = CURRENCY_CATALOG.get_or_init(|| Mutex::new(CurrencyCatalogState::default()));
    {
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.codes.clone_from(&codes);
        guard.status = SymbolCatalogStatus::Ready;
    }
    store_catalog(&currency_catalog_cache_path(), &codes);
}

/// Starts a one-shot background HTTPS fetch of active ECB reference currencies.
pub fn ensure_currency_catalog_loaded() {
    let lock = CURRENCY_CATALOG.get_or_init(|| Mutex::new(CurrencyCatalogState::default()));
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
        if let Some(codes) = load_fresh_catalog::<Vec<String>>(
            &currency_catalog_cache_path(),
            MAX_CURRENCY_CATALOG_CACHE_BYTES,
        ) && !codes.is_empty()
        {
            guard.codes = codes;
            guard.status = SymbolCatalogStatus::Ready;
            return;
        }
        guard.status = SymbolCatalogStatus::Loading;
    }
    spawn_currency_catalog_worker(lock);
}

pub fn reload_currency_catalog() {
    let lock = CURRENCY_CATALOG.get_or_init(|| Mutex::new(CurrencyCatalogState::default()));
    {
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.status == SymbolCatalogStatus::Loading {
            return;
        }
        guard.status = SymbolCatalogStatus::Loading;
    }
    spawn_currency_catalog_worker(lock);
}

enum CurrencyCatalogFetch {
    OpenErCodes(Vec<String>),
    // ECB rates were already recorded (which locks and sets Ready itself).
    RecordedFromEcb,
}

fn spawn_currency_catalog_worker(lock: &'static Mutex<CurrencyCatalogState>) {
    ensure_catalog_worker(
        lock,
        "otb-currency-catalog",
        || {
            if let Ok(fx) = fetch_open_er_snapshot() {
                let codes: Vec<String> = fx.rates.keys().cloned().collect();
                if !codes.is_empty() {
                    return Some(CurrencyCatalogFetch::OpenErCodes(codes));
                }
            }
            let parsed =
                winhttp_get_catalog(ECB_HOST, ecb_catalog_path(), &[("Accept", "text/csv")])
                    .filter(|(status, _)| *status == 200)
                    .and_then(|(_, body)| parse_ecb_rates_csv(&body).ok());
            match parsed {
                Some(rates) if !rates.is_empty() => {
                    record_currency_catalog_from_rates(&rates);
                    Some(CurrencyCatalogFetch::RecordedFromEcb)
                }
                _ => None,
            }
        },
        |lock, fetched| match fetched {
            CurrencyCatalogFetch::OpenErCodes(codes) => {
                {
                    let mut guard = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.codes.clone_from(&codes);
                    guard.status = SymbolCatalogStatus::Ready;
                }
                store_catalog(&currency_catalog_cache_path(), &codes);
                true
            }
            CurrencyCatalogFetch::RecordedFromEcb => true,
        },
    );
}

impl CatalogStatusState for CurrencyCatalogState {
    fn catalog_status_mut(&mut self) -> &mut SymbolCatalogStatus {
        &mut self.status
    }
}

pub(super) fn parse_ecb_rates_csv(body: &str) -> Result<EcbRates, String> {
    if body.len() > MAX_ECB_RESPONSE_BYTES {
        return Err("ECB response exceeds the supported size".to_owned());
    }
    let mut lines = body.lines();
    let header = lines
        .next()
        .ok_or_else(|| "ECB response is empty".to_owned())?;
    let expected_header = [
        "KEY",
        "FREQ",
        "CURRENCY",
        "CURRENCY_DENOM",
        "EXR_TYPE",
        "EXR_SUFFIX",
        "TIME_PERIOD",
        "OBS_VALUE",
    ];
    if header.split(',').collect::<Vec<_>>() != expected_header {
        return Err("ECB response schema is unsupported".to_owned());
    }

    let mut rates = EcbRates::new();
    let mut row_count = 0usize;
    for line in lines.filter(|line| !line.is_empty()) {
        row_count += 1;
        if row_count > MAX_ECB_ROWS {
            return Err("ECB response has too many observations".to_owned());
        }
        let fields = line.split(',').collect::<Vec<_>>();
        if fields.len() != expected_header.len() {
            return Err("ECB observation row is malformed".to_owned());
        }
        let code = fields[2];
        if fields[1] != "D"
            || !valid_currency_code(code)
            || code == "EUR"
            || fields[3] != "EUR"
            || fields[4] != "SP00"
            || fields[5] != "A"
            || fields[0] != format!("EXR.D.{code}.EUR.SP00.A")
            || !valid_iso_date(fields[6])
        {
            return Err("ECB observation has unexpected dimensions".to_owned());
        }
        let value = fields[7]
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite() && *value > 0.0)
            .ok_or_else(|| "ECB observation value is invalid".to_owned())?;
        if rates
            .entry(code.to_owned())
            .or_default()
            .insert(fields[6].to_owned(), value)
            .is_some()
        {
            return Err("ECB response contains duplicate observations".to_owned());
        }
    }
    Ok(rates)
}

fn valid_currency_code(code: &str) -> bool {
    code.len() == 3 && code.bytes().all(|byte| byte.is_ascii_uppercase())
}

fn valid_iso_date(value: &str) -> bool {
    let Some((year, month, day)) = parse_iso_date(value) else {
        return false;
    };
    year > 0 && day <= days_in_month(year, month)
}

fn parse_iso_date(value: &str) -> Option<(u32, u32, u32)> {
    let bytes = value.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes[..4].iter().all(u8::is_ascii_digit)
        || !bytes[5..7].iter().all(u8::is_ascii_digit)
        || !bytes[8..].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let year = value[..4].parse().ok()?;
    let month = value[5..7].parse().ok()?;
    let day = value[8..].parse().ok()?;
    (year > 0 && (1..=12).contains(&month)).then_some((year, month, day))
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400) => {
            29
        }
        2 => 28,
        _ => 0,
    }
}

pub(super) fn build_currency_snapshot(
    rates: &EcbRates,
    base: &str,
    quote: &str,
) -> Option<CurrencyQuoteSnapshot> {
    let (base, quote) = normalize_currency_pair(base, quote)?;
    let base_rates = rates.get(&base);
    let quote_rates = rates.get(&quote);
    let dates: BTreeSet<&str> = base_rates
        .into_iter()
        .flat_map(|series| series.keys().map(String::as_str))
        .chain(
            quote_rates
                .into_iter()
                .flat_map(|series| series.keys().map(String::as_str)),
        )
        .collect();
    let mut history = dates
        .into_iter()
        .map(|date| CurrencyRatePoint {
            date: date.to_owned(),
            value: rate_on_date(base_rates, &base, date)
                .zip(rate_on_date(quote_rates, &quote, date))
                .and_then(|(base_rate, quote_rate)| checked_exchange_rate(quote_rate, base_rate)),
        })
        .collect::<Vec<_>>();
    if history.len() > HISTORY_POINTS {
        history.drain(..history.len() - HISTORY_POINTS);
    }
    let current = history
        .iter()
        .rev()
        .find_map(|point| point.value.map(|rate| (point.date.as_str(), rate)))?;
    let latest_reference_date = rates.values().flat_map(BTreeMap::keys).max()?.clone();
    let previous = history.iter().rev().filter_map(|point| point.value).nth(1);
    let change_percent = previous
        .map(|previous| (current.1 / previous - 1.0) * 100.0)
        .filter(|change| change.is_finite());
    let quote_rate = rate_on_date(quote_rates, &quote, current.0);
    let gbp_rate = rate_on_date(rates.get("GBP"), "GBP", current.0);
    Some(CurrencyQuoteSnapshot {
        base,
        quote,
        published_on: current.0.to_owned(),
        latest_reference_date,
        retrieved_at_unix_ms: unix_now_millis(),
        rate: current.1,
        change_percent,
        history,
        eur_to_quote: quote_rate,
        gbp_to_quote: quote_rate
            .zip(gbp_rate)
            .and_then(|(quote_rate, gbp_rate)| checked_exchange_rate(quote_rate, gbp_rate)),
    })
}

fn checked_exchange_rate(numerator: f64, denominator: f64) -> Option<f64> {
    let rate = numerator / denominator;
    (rate.is_finite() && rate > 0.0).then_some(rate)
}

fn rate_on_date(series: Option<&BTreeMap<String, f64>>, code: &str, date: &str) -> Option<f64> {
    if code == "EUR" {
        Some(1.0)
    } else {
        series?.get(date).copied()
    }
}

#[cfg(test)]
mod open_er_tests {
    use super::{build_open_er_snapshot, parse_open_er_json};

    #[test]
    fn open_er_parses_and_resolves_non_ecb_pairs() {
        let body = r#"{
            "result": "success",
            "time_last_update_unix": 1797120152,
            "base_code": "EUR",
            "rates": {
                "EUR": 1,
                "GBP": 0.834849,
                "RUB": 89.618617,
                "TRY": 55.319774,
                "AZN": 1.844634,
                "BAD": -1.0
            }
        }"#;
        let fx = parse_open_er_json(body).expect("valid open.er-api payload");
        assert_eq!(fx.date, "2026-12-13");
        assert!(!fx.rates.contains_key("BAD"));

        let rub_try = build_open_er_snapshot(&fx, "RUB", "TRY").expect("RUB/TRY cross rate");
        assert!((rub_try.rate - (55.319_774 / 89.618_617)).abs() < 1e-9);
        assert_eq!(rub_try.published_on, "2026-12-13");
        assert_eq!(rub_try.history.len(), 1);

        let eur_azn = build_open_er_snapshot(&fx, "EUR", "AZN").expect("EUR/AZN direct rate");
        assert!((eur_azn.rate - 1.844_634).abs() < 1e-9);
    }

    #[test]
    fn open_er_rejects_error_payloads() {
        assert!(parse_open_er_json(r#"{"result":"error"}"#).is_err());
    }

    #[test]
    fn yahoo_fx_builds_multi_day_cross_history_and_change() {
        use super::{EcbRates, build_yahoo_fx_snapshot, parse_yahoo_fx_chart_json};
        let rub_json = r#"{
            "chart": {"result": [{
                "timestamp": [1796947200, 1797033600, 1797120000],
                "indicators": {"quote": [{"close": [82.0, 82.5, 83.0]}]}
            }]}
        }"#;
        let try_json = r#"{
            "chart": {"result": [{
                "timestamp": [1796947200, 1797033600, 1797120000],
                "indicators": {"quote": [{"close": [50.0, 51.0, 51.5]}]}
            }]}
        }"#;
        let mut map = EcbRates::new();
        map.insert(
            "RUB".to_owned(),
            parse_yahoo_fx_chart_json(rub_json).unwrap(),
        );
        map.insert(
            "TRY".to_owned(),
            parse_yahoo_fx_chart_json(try_json).unwrap(),
        );
        let snap = build_yahoo_fx_snapshot(&map, "RUB", "TRY").expect("RUB/TRY history");
        assert_eq!(snap.history.len(), 3);
        assert!((snap.rate - (51.5 / 83.0)).abs() < 1e-9);
        assert!(snap.change_percent.is_some());
    }

    #[test]
    fn fetched_open_er_bodies_are_shared_until_the_window_expires() {
        use super::{OPEN_ER_SHARE_WINDOW, cached_open_er_body, publish_open_er_body};
        use std::time::Instant;
        let now = Instant::now();
        assert!(cached_open_er_body("EUR", now).is_none());
        let body = publish_open_er_body("EUR", now, r#"{"result":"success"}"#);
        assert!(std::sync::Arc::ptr_eq(
            &cached_open_er_body("EUR", now + OPEN_ER_SHARE_WINDOW / 2).unwrap(),
            &body
        ));
        assert!(cached_open_er_body("EUR", now + OPEN_ER_SHARE_WINDOW).is_none());
        // A different base currency never reuses another base's rate map.
        assert!(cached_open_er_body("USD", now).is_none());
    }

    #[test]
    fn worker_hydration_fills_empty_caches_only_for_the_claimed_generation() {
        use super::{
            CurrencyCache, CurrencyStatus, EcbRates, hydrate_currency_caches,
            invalidate_currency_cache,
        };
        use std::collections::BTreeMap;
        use std::sync::{Arc, Mutex};

        let mut rates = EcbRates::new();
        rates.insert(
            "EUR".to_owned(),
            BTreeMap::from([("2026-12-12".to_owned(), 1.0)]),
        );
        rates.insert(
            "TRY".to_owned(),
            BTreeMap::from([("2026-12-12".to_owned(), 40.0)]),
        );

        let cache = Arc::new(Mutex::new(CurrencyCache::default()));
        let generation = cache.lock().unwrap().generation;
        let entries = vec![(
            "EUR".to_owned(),
            "TRY".to_owned(),
            generation,
            Arc::clone(&cache),
        )];
        hydrate_currency_caches(&entries, Some(&rates), None);
        {
            let guard = cache.lock().unwrap();
            let snapshot = guard.snapshot.as_ref().expect("hydrated snapshot");
            assert_eq!(snapshot.rate, 40.0);
            assert_eq!(guard.status, CurrencyStatus::Available);
        }

        // A cache whose generation moved on is left untouched.
        let stale = Arc::new(Mutex::new(CurrencyCache::default()));
        let old_generation = stale.lock().unwrap().generation;
        invalidate_currency_cache(&mut stale.lock().unwrap());
        let entries = vec![(
            "EUR".to_owned(),
            "TRY".to_owned(),
            old_generation,
            Arc::clone(&stale),
        )];
        hydrate_currency_caches(&entries, Some(&rates), None);
        assert!(stale.lock().unwrap().snapshot.is_none());
    }
}
