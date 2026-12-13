use crate::telemetry::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock};

const ECB_HOST: &str = "data-api.ecb.europa.eu";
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
/// Refreshes all configured currency pairs in a single batched ECB request and hydrates
/// empty caches immediately from the last verified on-disk ECB snapshot when available.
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
    // Instant startup hydration from the last verified on-disk ECB CSV (stale-while-revalidate).
    let disk_rates = entries
        .iter()
        .any(|(_, _, cache)| cache.lock().is_ok_and(|g| g.snapshot.is_none()))
        .then(load_disk_ecb_rates)
        .flatten();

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
        if guard.snapshot.is_none()
            && let Some(rates) = disk_rates.as_ref()
            && let Some(snapshot) = build_currency_snapshot(rates, &base, &quote)
        {
            guard.status = if snapshot.published_on < snapshot.latest_reference_date {
                CurrencyStatus::Stale
            } else {
                CurrencyStatus::Available
            };
            guard.snapshot = Some(snapshot);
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
    let spawned = std::thread::Builder::new()
        .name("opentaskbar-currency".to_owned())
        .spawn(move || {
            let fetched = winhttp_get_catalog(ECB_HOST, &path, &[("Accept", "text/csv")])
                .ok_or_else(|| "ECB request failed".to_owned())
                .and_then(|(status, body)| {
                    if status != 200 {
                        return Err(format!("ECB returned HTTP {status}"));
                    }
                    let rates = parse_ecb_rates_csv(&body)?;
                    save_disk_ecb_csv(&body);
                    Ok(rates)
                });
            let done_at = Instant::now();
            match fetched {
                Ok(rates) => {
                    for (base, quote, generation, cache) in worker_claimed {
                        let outcome = build_currency_snapshot(&rates, &base, &quote).map_or(
                            CurrencyFetchOutcome::Unavailable,
                            CurrencyFetchOutcome::Available,
                        );
                        complete_currency_fetch(
                            &cache,
                            generation,
                            &base,
                            &quote,
                            Ok(outcome),
                            done_at,
                        );
                    }
                }
                Err(error) => {
                    for (base, quote, generation, cache) in worker_claimed {
                        complete_currency_fetch(
                            &cache,
                            generation,
                            &base,
                            &quote,
                            Err(error.clone()),
                            done_at,
                        );
                    }
                }
            }
        })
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

/// Requests ECB rates off the dock thread and publishes only if the configured pair is still
/// current when the response arrives.
pub fn refresh_currency(
    cache: &std::sync::Arc<std::sync::Mutex<CurrencyCache>>,
    base: &str,
    quote: &str,
    refresh_minutes: u32,
    force: bool,
) {
    refresh_currency_with(
        cache,
        base,
        quote,
        refresh_minutes,
        force,
        fetch_ecb_currency_snapshot,
        |name, work| {
            std::thread::Builder::new()
                .name(name)
                .spawn(work)
                .map(|_| ())
        },
    );
}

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

fn fetch_ecb_currency_snapshot(base: &str, quote: &str) -> Result<CurrencyFetchOutcome, String> {
    let path = ecb_pair_path(base, quote);
    let (status, body) = winhttp_get_catalog(ECB_HOST, &path, &[("Accept", "text/csv")])
        .ok_or_else(|| "ECB request failed".to_owned())?;
    if status != 200 {
        return Err(format!("ECB returned HTTP {status}"));
    }
    let rates = parse_ecb_rates_csv(&body)?;
    Ok(build_currency_snapshot(&rates, base, quote).map_or(
        CurrencyFetchOutcome::Unavailable,
        CurrencyFetchOutcome::Available,
    ))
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

fn ecb_pair_path(base: &str, quote: &str) -> String {
    let mut series = BTreeSet::new();
    for code in [base, quote] {
        let code = code.trim().to_ascii_uppercase();
        if code != "EUR" && valid_currency_code(&code) {
            series.insert(code);
        }
    }
    ecb_batch_path(&series)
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
    let lock = CURRENCY_CATALOG.get_or_init(|| Mutex::new(CurrencyCatalogState::default()));
    let mut guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.codes = codes.into_iter().collect();
    guard.status = SymbolCatalogStatus::Ready;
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

fn spawn_currency_catalog_worker(lock: &'static Mutex<CurrencyCatalogState>) {
    let _ = std::thread::Builder::new()
        .name("otb-currency-catalog".to_owned())
        .spawn(move || {
            let parsed =
                winhttp_get_catalog(ECB_HOST, ecb_catalog_path(), &[("Accept", "text/csv")])
                    .filter(|(status, _)| *status == 200)
                    .and_then(|(_, body)| parse_ecb_rates_csv(&body).ok());
            if let Some(rates) = parsed
                && !rates.is_empty()
            {
                record_currency_catalog_from_rates(&rates);
                return;
            }
            let mut guard = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.status = SymbolCatalogStatus::Failed;
        });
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
        retrieved_at_unix_ms: current_unix_millis(),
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

fn current_unix_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| {
            duration.as_millis().min(u128::from(u64::MAX)) as u64
        })
}
