//! Opt-in developer analytics widgets: Plausible, DataFast, and Dub.
//!
//! All API keys live exclusively in Windows DPAPI (`read_dpapi_secret` / `save_dpapi_secret`)
//! and are never written to `settings.json` or diagnostic logs. No outbound request is sent
//! until the corresponding widget is enabled AND configured.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::DockSettings;
use serde_json::Value;

use super::{
    has_dpapi_secret, http::winhttp_auth_json as winhttp_json, read_dpapi_secret, secret_file_path,
    spawn_named,
};

/// Automatic background poll cadence for configured analytics widgets (5 minutes).
pub const ANALYTICS_POLL_INTERVAL: Duration = Duration::from_mins(5);
/// Default backoff when an API returns HTTP 429 without a valid `Retry-After` header.
pub const ANALYTICS_DEFAULT_RATE_LIMIT_SECS: u32 = 120;
const ANALYTICS_MIN_RATE_LIMIT_SECS: u32 = 30;
const ANALYTICS_MAX_RATE_LIMIT_SECS: u32 = 3600;
const ANALYTICS_ERROR_RETRY_SECS: u64 = 120;
const ANALYTICS_UNAUTHORIZED_RETRY_SECS: u64 = 15 * 60;

/// DPAPI secret key names (stored as `<key>.bin` under `%LOCALAPPDATA%\OpenTaskbar\secrets\`).
pub const ANALYTICS_PLAUSIBLE_SECRET_KEY: &str = "analytics_plausible_api_key";
pub const ANALYTICS_DATAFAST_SECRET_KEY: &str = "analytics_datafast_api_key";
pub const ANALYTICS_DUB_SECRET_KEY: &str = "analytics_dub_api_key";

/// Static metadata for one built-in analytics widget provider.
#[derive(Clone, Copy, Debug)]
pub struct AnalyticsProviderMeta {
    pub id: &'static str,
    pub name: &'static str,
    pub short: &'static str,
    pub secret_key: &'static str,
    pub period_short: &'static str,
    pub period_key: &'static str,
    pub primary_metric_key: &'static str,
    pub dashboard_url: &'static str,
    pub requires_site_id: bool,
}

pub const ANALYTICS_PROVIDERS: &[AnalyticsProviderMeta] = &[
    AnalyticsProviderMeta {
        id: "dev_plausible",
        name: "Plausible",
        short: "Plausible",
        secret_key: ANALYTICS_PLAUSIBLE_SECRET_KEY,
        period_short: "7d",
        period_key: "AnalyticsPeriod7d",
        primary_metric_key: "AnalyticsVisitors",
        dashboard_url: "https://plausible.io",
        requires_site_id: true,
    },
    AnalyticsProviderMeta {
        id: "dev_datafast",
        name: "DataFast",
        short: "DataFast",
        secret_key: ANALYTICS_DATAFAST_SECRET_KEY,
        period_short: "14d",
        period_key: "AnalyticsPeriod14d",
        primary_metric_key: "AnalyticsVisitors",
        dashboard_url: "https://datafa.st",
        requires_site_id: false,
    },
    AnalyticsProviderMeta {
        id: "dev_dub",
        name: "Dub",
        short: "Dub",
        secret_key: ANALYTICS_DUB_SECRET_KEY,
        period_short: "7d",
        period_key: "AnalyticsPeriod7d",
        primary_metric_key: "AnalyticsClicks",
        dashboard_url: "https://app.dub.co",
        requires_site_id: false,
    },
];

/// Resolves canonical analytics provider metadata for built-in IDs and aliases.
pub fn analytics_provider_meta(id: &str) -> Option<&'static AnalyticsProviderMeta> {
    let canonical = canonical_analytics_provider_id(id)?;
    ANALYTICS_PROVIDERS.iter().find(|meta| meta.id == canonical)
}

/// Maps snake_case, PascalCase, or short analytics widget aliases to canonical IDs.
pub fn canonical_analytics_provider_id(id: &str) -> Option<&'static str> {
    match id.trim().to_ascii_lowercase().as_str() {
        "dev_plausible" | "devplausible" | "plausible" => Some("dev_plausible"),
        "dev_datafast" | "devdatafast" | "datafast" => Some("dev_datafast"),
        "dev_dub" | "devdub" | "dub" => Some("dev_dub"),
        _ => None,
    }
}

/// Returns the DPAPI secret key for an analytics provider ID.
pub fn analytics_secret_key_for_provider(id: &str) -> Option<&'static str> {
    analytics_provider_meta(id).map(|meta| meta.secret_key)
}

/// Returns `true` when the provider has a non-empty DPAPI-encrypted API key saved on disk.
pub fn analytics_has_api_key(id: &str) -> bool {
    analytics_secret_key_for_provider(id).is_some_and(has_dpapi_secret)
}

/// Returns the normalized Plausible site domain (`site_id`) from settings.
pub fn plausible_site_id(settings: &DockSettings) -> String {
    DockSettings::normalize_plausible_site_id(&settings.plausible_site_id)
}

/// Returns `true` when the provider has all required configuration (API key, plus site domain
/// for Plausible) so outbound polling may run.
pub fn analytics_is_configured(id: &str, settings: &DockSettings) -> bool {
    let Some(meta) = analytics_provider_meta(id) else {
        return false;
    };
    if !has_dpapi_secret(meta.secret_key) {
        return false;
    }
    if meta.requires_site_id {
        !plausible_site_id(settings).is_empty()
    } else {
        true
    }
}

/// Dashboard URL for `id`, deep-linking into the configured Plausible site when available.
pub fn analytics_dashboard_url(id: &str, settings: &DockSettings) -> String {
    let Some(meta) = analytics_provider_meta(id) else {
        return String::new();
    };
    if meta.id == "dev_plausible" {
        let site = plausible_site_id(settings);
        if !site.is_empty() {
            return format!(
                "{}/{}",
                meta.dashboard_url,
                percent_encode_query_value(&site)
            );
        }
    }
    meta.dashboard_url.to_owned()
}

/// One daily data point for flyout charts and breakdowns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnalyticsDailyPoint {
    pub date: String,
    pub count: u64,
}

/// Explicit failure mode for analytics API calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalyticsError {
    Unauthorized,
    RateLimited { retry_after_secs: u32 },
    Network,
    InvalidResponse,
}

impl AnalyticsError {
    /// Localized status key shown in tooltips, island details, and flyout notes.
    pub const fn status_key(self) -> &'static str {
        match self {
            Self::Unauthorized => "AnalyticsStatusUnauthorized",
            Self::RateLimited { .. } => "AnalyticsStatusRateLimited",
            Self::Network | Self::InvalidResponse => "AnalyticsStatusUnavailable",
        }
    }
}

/// Pure parsed payload returned by the provider JSON parsers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnalyticsParsed {
    pub primary_count: u64,
    pub secondary_count: Option<u64>,
    pub trend_pct: Option<f64>,
    pub secondary_trend_pct: Option<f64>,
    pub daily: Vec<AnalyticsDailyPoint>,
}

/// Cached runtime state for one analytics widget.
#[derive(Clone, Debug, Default)]
pub struct AnalyticsSnapshot {
    pub primary_count: Option<u64>,
    pub secondary_count: Option<u64>,
    pub trend_pct: Option<f64>,
    pub secondary_trend_pct: Option<f64>,
    pub daily: Vec<AnalyticsDailyPoint>,
    /// Top traffic sources for the selected flyout period, largest first.
    pub sources: Vec<(String, u64)>,
    pub loading: bool,
    pub error: Option<AnalyticsError>,
    pub last_fetched: Option<Instant>,
    pub next_retry_at: Option<Instant>,
    pub config_fingerprint: String,
    /// Generation captured when the fetch that fills this entry started.
    /// Bumped on every release/config change, so a slow worker from an older
    /// generation can neither write its result nor clear the newer entry's
    /// `loading` flag (the ABA case a plain fingerprint string cannot tell
    /// apart after a disable->enable cycle).
    pub generation: u64,
}

/// Shared cache across all 3 analytics widgets, guarded by a single mutex.
#[derive(Default)]
pub struct AnalyticsCache {
    pub providers: HashMap<&'static str, AnalyticsSnapshot>,
    /// Provider -> generation of the fetch holding the single-flight slot.
    /// Keyed by generation so a stale worker's completion only ever releases
    /// its own claim, never a newer worker's.
    pub in_flight: HashMap<&'static str, u64>,
    /// Current generation per provider. Kept across `release()` (which bumps
    /// every known generation) so a disable->enable cycle can never reuse the
    /// generation an already-finished-but-not-yet-landed worker captured.
    pub generations: HashMap<&'static str, u64>,
    /// Period-scoped snapshots for the open flyout, kept apart from the chip's snapshot.
    pub periods: HashMap<(&'static str, AnalyticsPeriod), AnalyticsSnapshot>,
}

/// Range selectable in the analytics flyout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AnalyticsPeriod {
    Day,
    #[default]
    Week,
    Month,
}

impl AnalyticsPeriod {
    pub const ALL: [Self; 3] = [Self::Day, Self::Week, Self::Month];

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Day => "AnalyticsRange24h",
            Self::Week => "AnalyticsRange7d",
            Self::Month => "AnalyticsRange30d",
        }
    }
}

impl AnalyticsCache {
    pub fn snapshot(&self, id: &str) -> AnalyticsSnapshot {
        canonical_analytics_provider_id(id)
            .and_then(|canonical| self.providers.get(canonical).cloned())
            .unwrap_or_default()
    }

    /// Current generation for a provider (0 before its first fetch/release).
    pub fn generation(&self, id: &'static str) -> u64 {
        self.generations.get(id).copied().unwrap_or(0)
    }

    fn bump_generation(&mut self, id: &'static str) {
        let next = self.generation(id).wrapping_add(1);
        self.generations.insert(id, next);
    }

    /// Drops every cached snapshot and invalidates in-flight fetches by
    /// bumping their generations. `in_flight` claims are deliberately kept:
    /// the running worker owns releasing its own claim on completion, so a
    /// re-enable can never spawn a second concurrent fetch whose `loading`
    /// the stale worker would then clear (the finance invalidate pattern).
    pub fn release(&mut self) {
        let mut ids: Vec<&'static str> = self.generations.keys().copied().collect();
        for id in self
            .providers
            .keys()
            .copied()
            .chain(self.in_flight.keys().copied())
        {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        for id in ids {
            self.bump_generation(id);
        }
        self.providers.clear();
        self.providers.shrink_to_fit();
        self.periods.clear();
        self.periods.shrink_to_fit();
    }
}

/// Formats a count compactly for dock and Dynamic Island chips (e.g. `842`, `8.2K`, `1.5M`).
pub fn format_compact_count(count: u64) -> String {
    if count < 1_000 {
        count.to_string()
    } else if count < 100_000 {
        let tenths = (count + 50) / 100;
        if tenths >= 1_000 {
            format!("{}K", tenths / 10)
        } else {
            format!("{}.{}K", tenths / 10, tenths % 10)
        }
    } else if count < 1_000_000 {
        let thousands = (count + 500) / 1_000;
        if thousands >= 1_000 {
            "1.0M".to_owned()
        } else {
            format!("{thousands}K")
        }
    } else if count < 100_000_000 {
        let tenths = (count + 50_000) / 100_000;
        if tenths >= 1_000 {
            format!("{}M", tenths / 10)
        } else {
            format!("{}.{}M", tenths / 10, tenths % 10)
        }
    } else {
        format!("{}M", count.saturating_add(500_000) / 1_000_000)
    }
}

/// Formats an integer count with thousands grouping for detail flyouts (e.g. `8,240`).
pub fn format_exact_count(count: u64) -> String {
    let digits = count.to_string();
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

/// Formats a percentage delta for chips and flyouts (e.g. `+16%`, `-8%`, `0%`).
/// Returns `None` for non-finite inputs.
pub fn format_trend_pct(pct: f64) -> Option<String> {
    if !pct.is_finite() {
        return None;
    }
    let rounded = pct.round() as i64;
    match rounded.cmp(&0) {
        std::cmp::Ordering::Greater => {
            Some(loc::t(loc::Key::Percent.args(&[&format!("+{rounded}")])))
        }
        std::cmp::Ordering::Less => Some(loc::t(loc::Key::Percent.args(&[&rounded.to_string()]))),
        std::cmp::Ordering::Equal => Some(loc::t(loc::Key::Percent.args(&["0"]))),
    }
}

/// Computes `(trend_positive)` semantic indicator for chip/flyout coloring:
/// `Some(true)` for positive, `Some(false)` for negative, `None` for neutral/zero/unavailable.
pub fn trend_is_positive(pct: Option<f64>) -> Option<bool> {
    let rounded = pct.filter(|v| v.is_finite())?.round() as i64;
    match rounded.cmp(&0) {
        std::cmp::Ordering::Greater => Some(true),
        std::cmp::Ordering::Less => Some(false),
        std::cmp::Ordering::Equal => None,
    }
}

/// Whether a cached snapshot carries recent visitor/click activity.
///
/// Drives the lit versus calm analytics header wash, so it must stay a pure read of
/// already-cached data: no extra request, worker or timer.
pub fn analytics_snapshot_is_active(snap: &AnalyticsSnapshot) -> bool {
    snap.primary_count.is_some_and(|count| count > 0)
        || snap.daily.iter().any(|point| point.count > 0)
}

/// RFC 3986 percent-encoding for URL query parameter values (such as Plausible `site_id`).
pub fn percent_encode_query_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Normalizes an ISO timestamp or date string into a compact `MM-DD` label for flyout rows.
pub fn compact_date_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let date_part = trimmed.split(['T', ' ']).next().unwrap_or(trimmed);
    let mut parts = date_part.split('-');
    if let (Some(year), Some(month), Some(day), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
        && year.len() == 4
        && month.len() == 2
        && day.len() == 2
        && year.bytes().all(|b| b.is_ascii_digit())
        && month.bytes().all(|b| b.is_ascii_digit())
        && day.bytes().all(|b| b.is_ascii_digit())
    {
        return format!("{month}-{day}");
    }
    date_part.chars().take(16).collect()
}

fn value_as_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|n| (n >= 0).then_some(n as u64)))
        .or_else(|| {
            value
                .as_f64()
                .filter(|f| f.is_finite() && *f >= 0.0)
                .map(|f| f.round() as u64)
        })
}

fn value_as_f64(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_i64().map(|n| n as f64))
        .or_else(|| value.as_u64().map(|n| n as f64))
        .filter(|f| f.is_finite())
}

fn metric_value_and_change(value: &Value) -> (Option<u64>, Option<f64>) {
    if let Some(n) = value_as_u64(value) {
        return (Some(n), None);
    }
    if let Some(obj) = value.as_object() {
        let count = obj.get("value").and_then(value_as_u64);
        let change = obj
            .get("change")
            .or_else(|| obj.get("change_pct"))
            .or_else(|| obj.get("trend_pct"))
            .and_then(value_as_f64);
        return (count, change);
    }
    (None, None)
}

/// Computes period-over-period trend percentage from a daily series by comparing the recent
/// half against the equal-length preceding half.
pub fn compute_series_trend_pct(daily: &[AnalyticsDailyPoint]) -> Option<f64> {
    let half = daily.len() / 2;
    if half == 0 {
        return None;
    }
    let prev_sum: u64 = daily[..half].iter().map(|p| p.count).sum();
    let recent_sum: u64 = daily[daily.len() - half..].iter().map(|p| p.count).sum();
    if prev_sum == 0 {
        return None;
    }
    Some(((recent_sum as f64 - prev_sum as f64) / prev_sum as f64) * 100.0)
}

fn parse_daily_array(items: &[Value], count_keys: &[&str]) -> Vec<AnalyticsDailyPoint> {
    items
        .iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let date_raw = obj
                .get("date")
                .or_else(|| obj.get("day"))
                .or_else(|| obj.get("start"))
                .or_else(|| obj.get("timestamp"))
                .or_else(|| obj.get("label"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let count = count_keys
                .iter()
                .find_map(|key| obj.get(*key).and_then(value_as_u64))?;
            Some(AnalyticsDailyPoint {
                date: compact_date_label(date_raw),
                count,
            })
        })
        .collect()
}

/// Parses Plausible `GET /api/v1/stats/aggregate?...&compare=previous_period&metrics=visitors,pageviews`.
pub fn parse_plausible_aggregate(body: &str) -> Result<AnalyticsParsed, AnalyticsError> {
    let root: Value = serde_json::from_str(body).map_err(|_| AnalyticsError::InvalidResponse)?;
    let results = root
        .get("results")
        .and_then(Value::as_object)
        .ok_or(AnalyticsError::InvalidResponse)?;
    let (visitors, visitors_change) = results
        .get("visitors")
        .map_or((None, None), metric_value_and_change);
    let primary_count = visitors.ok_or(AnalyticsError::InvalidResponse)?;
    let (secondary_count, secondary_trend_pct) = results
        .get("pageviews")
        .map_or((None, None), metric_value_and_change);
    let daily = root
        .get("timeseries")
        .or_else(|| root.get("daily"))
        .and_then(Value::as_array)
        .map(|items| parse_daily_array(items, &["visitors", "value", "count"]))
        .unwrap_or_default();
    Ok(AnalyticsParsed {
        primary_count,
        secondary_count,
        trend_pct: visitors_change,
        secondary_trend_pct,
        daily,
    })
}

/// Parses DataFast `GET /api/v1/analytics/overview?period=14d` with flexible field matching.
pub fn parse_datafast_overview(body: &str) -> Result<AnalyticsParsed, AnalyticsError> {
    let root: Value = serde_json::from_str(body).map_err(|_| AnalyticsError::InvalidResponse)?;
    let obj = root
        .get("data")
        .and_then(Value::as_object)
        .or_else(|| root.get("overview").and_then(Value::as_object))
        .or_else(|| root.as_object())
        .ok_or(AnalyticsError::InvalidResponse)?;

    let daily = obj
        .get("daily")
        .or_else(|| obj.get("timeseries"))
        .or_else(|| obj.get("series"))
        .or_else(|| obj.get("days"))
        .or_else(|| root.get("daily"))
        .and_then(Value::as_array)
        .map(|items| parse_daily_array(items, &["visitors", "value", "count", "total"]))
        .unwrap_or_default();

    let (direct_visitors, nested_change) = [
        "visitors",
        "total_visitors",
        "totalVisitors",
        "unique_visitors",
        "uniqueVisitors",
    ]
    .iter()
    .find_map(|key| obj.get(*key))
    .map_or((None, None), metric_value_and_change);

    let primary_count = match direct_visitors {
        Some(v) => v,
        None if !daily.is_empty() => daily.iter().map(|p| p.count).sum(),
        None => return Err(AnalyticsError::InvalidResponse),
    };

    let explicit_trend = [
        "change_pct",
        "trend_pct",
        "visitors_change_pct",
        "visitorsChangePct",
        "change",
        "growth_pct",
        "delta_pct",
    ]
    .iter()
    .find_map(|key| obj.get(*key).and_then(value_as_f64))
    .or(nested_change);

    let prev_visitors = obj
        .get("previous_visitors")
        .or_else(|| obj.get("previousVisitors"))
        .and_then(value_as_u64);

    let trend_pct = explicit_trend
        .or_else(|| {
            prev_visitors
                .filter(|&prev| prev > 0)
                .map(|prev| ((primary_count as f64 - prev as f64) / prev as f64) * 100.0)
        })
        .or_else(|| compute_series_trend_pct(&daily));

    let secondary_count = obj
        .get("pageviews")
        .or_else(|| obj.get("total_pageviews"))
        .or_else(|| obj.get("totalPageviews"))
        .and_then(value_as_u64);

    Ok(AnalyticsParsed {
        primary_count,
        secondary_count,
        trend_pct,
        secondary_trend_pct: None,
        daily,
    })
}

/// Parses Dub `GET /analytics?interval=7d&groupBy=timeseries`.
pub fn parse_dub_timeseries(body: &str) -> Result<AnalyticsParsed, AnalyticsError> {
    let root: Value = serde_json::from_str(body).map_err(|_| AnalyticsError::InvalidResponse)?;

    let (items_opt, obj_opt) = if let Some(arr) = root.as_array() {
        (Some(arr), None)
    } else if let Some(obj) = root.as_object() {
        let arr = obj
            .get("data")
            .or_else(|| obj.get("timeseries"))
            .or_else(|| obj.get("series"))
            .or_else(|| obj.get("daily"))
            .and_then(Value::as_array);
        (arr, Some(obj))
    } else {
        return Err(AnalyticsError::InvalidResponse);
    };

    let daily = items_opt
        .map(|items| parse_daily_array(items, &["clicks", "value", "count"]))
        .unwrap_or_default();

    // If a non-empty array had zero parseable entries, the payload is malformed.
    if items_opt.is_some_and(|items| !items.is_empty()) && daily.is_empty() {
        return Err(AnalyticsError::InvalidResponse);
    }

    let primary_count = if !daily.is_empty() {
        daily.iter().map(|p| p.count).sum()
    } else if let Some(obj) = obj_opt {
        obj.get("clicks")
            .or_else(|| obj.get("total_clicks"))
            .or_else(|| obj.get("totalClicks"))
            .and_then(value_as_u64)
            .ok_or(AnalyticsError::InvalidResponse)?
    } else {
        // Empty timeseries array `[]` represents valid zero clicks.
        0
    };

    let explicit_trend = obj_opt.and_then(|obj| {
        ["change_pct", "trend_pct", "change", "clicks_change_pct"]
            .iter()
            .find_map(|key| obj.get(*key).and_then(value_as_f64))
    });

    let trend_pct = explicit_trend.or_else(|| compute_series_trend_pct(&daily));

    Ok(AnalyticsParsed {
        primary_count,
        secondary_count: None,
        trend_pct,
        secondary_trend_pct: None,
        daily,
    })
}

/// Classifies an HTTP status + `Retry-After` + response body into parsed metrics or typed error.
pub fn classify_http_response(
    status: u32,
    retry_after: Option<u32>,
    body: &str,
    parser: fn(&str) -> Result<AnalyticsParsed, AnalyticsError>,
) -> Result<AnalyticsParsed, AnalyticsError> {
    match status {
        200..=299 => parser(body),
        401 | 403 => Err(AnalyticsError::Unauthorized),
        429 => {
            let secs = retry_after
                .unwrap_or(ANALYTICS_DEFAULT_RATE_LIMIT_SECS)
                .clamp(ANALYTICS_MIN_RATE_LIMIT_SECS, ANALYTICS_MAX_RATE_LIMIT_SECS);
            Err(AnalyticsError::RateLimited {
                retry_after_secs: secs,
            })
        }
        _ => Err(AnalyticsError::Network),
    }
}

/// Computes the automatic retry delay after a failed analytics request.
pub const fn analytics_retry_delay(error: AnalyticsError) -> Duration {
    match error {
        AnalyticsError::RateLimited { retry_after_secs } => {
            Duration::from_secs(retry_after_secs as u64)
        }
        AnalyticsError::Unauthorized => Duration::from_secs(ANALYTICS_UNAUTHORIZED_RETRY_SECS),
        AnalyticsError::Network | AnalyticsError::InvalidResponse => {
            Duration::from_secs(ANALYTICS_ERROR_RETRY_SECS)
        }
    }
}

/// Pure JSON response parser signature for an analytics provider.
pub type AnalyticsParser = fn(&str) -> Result<AnalyticsParsed, AnalyticsError>;

/// Official `(host, path, parser)` triple for an analytics provider.
pub type AnalyticsEndpoint = (&'static str, String, AnalyticsParser);

/// Builds the official `(host, path, parser)` endpoint for an analytics provider.
pub fn analytics_endpoint(provider_id: &str, site_id: &str) -> Option<AnalyticsEndpoint> {
    match canonical_analytics_provider_id(provider_id)? {
        "dev_plausible" => {
            let normalized = DockSettings::normalize_plausible_site_id(site_id);
            if normalized.is_empty() {
                return None;
            }
            let encoded_site = percent_encode_query_value(&normalized);
            Some((
                "plausible.io",
                format!(
                    "/api/v1/stats/aggregate?site_id={encoded_site}&period=7d&compare=previous_period&metrics=visitors,pageviews"
                ),
                parse_plausible_aggregate,
            ))
        }
        "dev_datafast" => Some((
            "datafa.st",
            "/api/v1/analytics/overview?period=14d".to_owned(),
            parse_datafast_overview,
        )),
        "dev_dub" => Some((
            "api.dub.co",
            "/analytics?interval=7d&groupBy=timeseries".to_owned(),
            parse_dub_timeseries,
        )),
        _ => None,
    }
}

/// Builds the `(host, path, parser)` endpoint for one flyout period.
pub fn analytics_period_endpoint(
    provider_id: &str,
    site_id: &str,
    period: AnalyticsPeriod,
) -> Option<AnalyticsEndpoint> {
    let interval = match period {
        AnalyticsPeriod::Day => "24h",
        AnalyticsPeriod::Week => "7d",
        AnalyticsPeriod::Month => "30d",
    };
    match canonical_analytics_provider_id(provider_id)? {
        "dev_plausible" => {
            let query = site_stats_period_query(site_id, period)?;
            Some((
                "plausible.io",
                format!(
                    "/api/v1/stats/aggregate?{query}&compare=previous_period&metrics=visitors,pageviews"
                ),
                parse_plausible_aggregate,
            ))
        }
        "dev_datafast" => Some((
            "datafa.st",
            format!("/api/v1/analytics/overview?period={interval}"),
            parse_datafast_overview,
        )),
        "dev_dub" => Some((
            "api.dub.co",
            format!("/analytics?interval={interval}&groupBy=timeseries"),
            parse_dub_timeseries,
        )),
        _ => None,
    }
}

fn site_stats_period_query(site_id: &str, period: AnalyticsPeriod) -> Option<String> {
    let normalized = DockSettings::normalize_plausible_site_id(site_id);
    if normalized.is_empty() {
        return None;
    }
    let range = match period {
        AnalyticsPeriod::Day => "day",
        AnalyticsPeriod::Week => "7d",
        AnalyticsPeriod::Month => "30d",
    };
    Some(format!(
        "site_id={}&period={range}",
        percent_encode_query_value(&normalized)
    ))
}

fn plausible_results(body: &str) -> Vec<Value> {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|root| root.get("results").and_then(Value::as_array).cloned())
        .unwrap_or_default()
}

/// Parses the visitor time series behind the flyout bar chart. Malformed bodies yield no bars.
pub fn parse_period_timeseries(body: &str) -> Vec<AnalyticsDailyPoint> {
    parse_daily_array(&plausible_results(body), &["visitors"])
}

/// Parses a `visit:source` breakdown into `(source, visitors)` rows. Malformed rows are skipped.
pub fn parse_traffic_sources(body: &str) -> Vec<(String, u64)> {
    plausible_results(body)
        .iter()
        .filter_map(|item| {
            let name = item.get("source")?.as_str()?.trim();
            let count = item.get("visitors").and_then(value_as_u64)?;
            (!name.is_empty()).then(|| (name.to_owned(), count))
        })
        .collect()
}

fn fetch_analytics_period(
    id: &'static str,
    period: AnalyticsPeriod,
    settings: &DockSettings,
) -> Result<(AnalyticsParsed, Vec<(String, u64)>), AnalyticsError> {
    let meta = analytics_provider_meta(id).ok_or(AnalyticsError::InvalidResponse)?;
    let api_key = read_dpapi_secret(meta.secret_key).ok_or(AnalyticsError::Unauthorized)?;
    let site_id = plausible_site_id(settings);
    let (host, path, parser) =
        analytics_period_endpoint(id, &site_id, period).ok_or(AnalyticsError::InvalidResponse)?;
    let bearer = format!("Bearer {api_key}");
    let headers = [
        ("Authorization", bearer.as_str()),
        ("Accept", "application/json"),
    ];
    let Some((status, body, retry_after)) = winhttp_json("GET", host, &path, &headers, None) else {
        return Err(AnalyticsError::Network);
    };
    let mut parsed = classify_http_response(status, retry_after, &body, parser)?;
    let mut sources = Vec::new();
    if id == "dev_plausible"
        && let Some(query) = site_stats_period_query(&site_id, period)
    {
        let get = |path: String| {
            winhttp_json("GET", host, &path, &headers, None)
                .filter(|(status, _, _)| *status == 200)
                .map(|(_, body, _)| body)
        };
        if let Some(body) = get(format!("/api/v1/stats/timeseries?{query}&metrics=visitors")) {
            parsed.daily = parse_period_timeseries(&body);
        }
        if let Some(body) = get(format!(
            "/api/v1/stats/breakdown?{query}&property=visit:source&metrics=visitors&limit=3"
        )) {
            sources = parse_traffic_sources(&body);
        }
    }
    Ok((parsed, sources))
}

/// Schedules a non-blocking fetch of one flyout period. Nothing is requested while the
/// cached period is fresh, already loading, backing off, or the provider is unconfigured.
pub fn refresh_analytics_period_with<F>(
    cache: &Arc<Mutex<AnalyticsCache>>,
    provider_id: &str,
    period: AnalyticsPeriod,
    settings: &DockSettings,
    force: bool,
    on_complete: F,
) -> bool
where
    F: FnOnce() + Send + 'static,
{
    let Some(meta) = analytics_provider_meta(provider_id) else {
        return false;
    };
    let id = meta.id;
    if !analytics_is_configured(id, settings) {
        return false;
    }
    let key = (id, period);
    let fingerprint = config_fingerprint(id, settings);
    let now = Instant::now();
    {
        let mut guard = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(snap) = guard.periods.get(&key)
            && snap.config_fingerprint == fingerprint
        {
            let backing_off = snap.next_retry_at.is_some_and(|at| now < at);
            let fresh = snap
                .last_fetched
                .is_some_and(|at| now.saturating_duration_since(at) < ANALYTICS_POLL_INTERVAL);
            if snap.loading || (!force && (backing_off || fresh)) {
                return false;
            }
        }
        let entry = guard.periods.entry(key).or_default();
        if entry.config_fingerprint != fingerprint {
            *entry = AnalyticsSnapshot::default();
            entry.config_fingerprint.clone_from(&fingerprint);
        }
        entry.loading = true;
        drop(guard);
    }
    let shared = Arc::clone(cache);
    let settings = settings.clone();
    let spawned = spawn_named(
        format!("otb-analytics-range-{id}"),
        Box::new(move || {
            let result = fetch_analytics_period(id, period, &settings);
            let finished = Instant::now();
            {
                let mut guard = shared
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(entry) = guard.periods.get_mut(&key)
                    && entry.config_fingerprint == fingerprint
                {
                    entry.loading = false;
                    match result {
                        Ok((parsed, sources)) => {
                            entry.primary_count = Some(parsed.primary_count);
                            entry.secondary_count = parsed.secondary_count;
                            entry.trend_pct = parsed.trend_pct;
                            entry.secondary_trend_pct = parsed.secondary_trend_pct;
                            entry.daily = parsed.daily;
                            entry.sources = sources;
                            entry.error = None;
                            entry.last_fetched = Some(finished);
                            entry.next_retry_at = None;
                        }
                        Err(err) => {
                            entry.error = Some(err);
                            entry.next_retry_at = Some(finished + analytics_retry_delay(err));
                        }
                    }
                }
            }
            on_complete();
        }),
    );
    if spawned.is_err() {
        if let Some(entry) = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .periods
            .get_mut(&key)
        {
            entry.loading = false;
        }
        return false;
    }
    true
}

/// Cheap, decrypt-free identity stamp of the stored DPAPI secret file:
/// modification time (second + sub-second) and byte length. Saving a rotated
/// token rewrites the file, so its stamp changes even though `has_key` stays
/// `true` — exactly the rotation a boolean fingerprint cannot see. Resetting
/// the file mtime would need deliberate tampering with a user-owned secret
/// file, which is outside the threat model here.
fn analytics_secret_stamp(secret_key: &str) -> String {
    let Some(metadata) = secret_file_path(secret_key).and_then(|path| std::fs::metadata(path).ok())
    else {
        return "none".to_owned();
    };
    let modified = metadata
        .modified()
        .ok()
        .and_then(|at| at.duration_since(UNIX_EPOCH).ok());
    match modified {
        Some(at) => format!("{}:{}:{}", at.as_secs(), at.subsec_nanos(), metadata.len()),
        None => format!("len:{}", metadata.len()),
    }
}

fn analytics_config_fingerprint(
    has_key: bool,
    secret_stamp: &str,
    site_id: &str,
    requires_site: bool,
) -> String {
    if requires_site {
        format!("{has_key}|{secret_stamp}|{site_id}")
    } else {
        format!("{has_key}|{secret_stamp}")
    }
}

fn config_fingerprint(id: &'static str, settings: &DockSettings) -> String {
    let meta = analytics_provider_meta(id);
    let has_key = analytics_has_api_key(id);
    let secret_stamp = meta.map_or_else(
        || "none".to_owned(),
        |meta| analytics_secret_stamp(meta.secret_key),
    );
    let requires_site = meta.is_some_and(|meta| meta.requires_site_id);
    analytics_config_fingerprint(
        has_key,
        &secret_stamp,
        &plausible_site_id(settings),
        requires_site,
    )
}

/// Synchronous HTTPS fetch for one analytics provider using its DPAPI-stored Bearer token.
pub fn fetch_analytics_provider(
    provider_id: &str,
    settings: &DockSettings,
) -> Result<AnalyticsParsed, AnalyticsError> {
    let meta = analytics_provider_meta(provider_id).ok_or(AnalyticsError::InvalidResponse)?;
    let api_key = read_dpapi_secret(meta.secret_key).ok_or(AnalyticsError::Unauthorized)?;
    let site_id = plausible_site_id(settings);
    let (host, path, parser) =
        analytics_endpoint(meta.id, &site_id).ok_or(AnalyticsError::InvalidResponse)?;
    let bearer = format!("Bearer {api_key}");
    let headers = [
        ("Authorization", bearer.as_str()),
        ("Accept", "application/json"),
    ];
    let Some((status, body, retry_after)) = winhttp_json("GET", host, &path, &headers, None) else {
        return Err(AnalyticsError::Network);
    };
    classify_http_response(status, retry_after, &body, parser)
}

/// Tests live API connectivity for Settings UI feedback (runs on a background executor).
pub fn test_analytics_connection(provider_id: &str, settings: &DockSettings) -> (bool, String) {
    let Some(meta) = analytics_provider_meta(provider_id) else {
        return (
            false,
            loc::t(loc::Key::AnalyticsStatusUnavailable).to_owned(),
        );
    };
    if meta.requires_site_id && plausible_site_id(settings).is_empty() {
        return (false, loc::t(loc::Key::AnalyticsSiteMissing).to_owned());
    }
    if !has_dpapi_secret(meta.secret_key) {
        return (false, loc::t(loc::Key::AnalyticsApiKeyMissing).to_owned());
    }
    match fetch_analytics_provider(meta.id, settings) {
        Ok(parsed) => {
            let count = format_compact_count(parsed.primary_count);
            let detail = match parsed.trend_pct.and_then(format_trend_pct) {
                Some(trend) => {
                    format!(
                        "{} · {count} ({trend})",
                        loc::t(loc::Key::AnalyticsStatusConnected)
                    )
                }
                None => format!("{} · {count}", loc::t(loc::Key::AnalyticsStatusConnected)),
            };
            (true, detail)
        }
        Err(err) => (false, loc::t(err.status_key()).to_owned()),
    }
}

/// Whether a finished fetch is still the current generation for `id` under
/// the same fingerprint it started with. Fingerprint equality alone is not
/// enough: after a disable->enable cycle the same fingerprint string is
/// reused, and only the generation tells the stale worker apart from the
/// new one.
fn analytics_completion_is_current(
    cache: &AnalyticsCache,
    id: &'static str,
    generation: u64,
    fingerprint: &str,
) -> bool {
    cache.generation(id) == generation
        && cache.providers.get(id).is_some_and(|entry| {
            entry.generation == generation && entry.config_fingerprint == fingerprint
        })
}

/// Releases the analytics single-flight claim on worker exit — including
/// panic unwind — but only when the claim still belongs to this fetch's
/// generation, so a stale worker can never clear a newer worker's claim or
/// its `loading` flag.
struct AnalyticsFlightGuard {
    cache: Arc<Mutex<AnalyticsCache>>,
    id: &'static str,
    generation: u64,
    published: bool,
}

impl Drop for AnalyticsFlightGuard {
    fn drop(&mut self) {
        let mut guard = self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.in_flight.get(self.id) == Some(&self.generation) {
            guard.in_flight.remove(self.id);
        }
        if !self.published
            && let Some(entry) = guard.providers.get_mut(self.id)
            && entry.generation == self.generation
        {
            entry.loading = false;
        }
    }
}

/// Schedules a non-blocking background refresh for one analytics provider.
///
/// Enforces opt-in gating: if the provider is not configured (missing API key or Plausible
/// site domain), clears any stale cached data and sends zero network traffic.
pub fn refresh_analytics_provider_with<F>(
    cache: &Arc<Mutex<AnalyticsCache>>,
    provider_id: &str,
    settings: &DockSettings,
    force: bool,
    on_complete: F,
) -> bool
where
    F: FnOnce() + Send + 'static,
{
    let Some(meta) = analytics_provider_meta(provider_id) else {
        return false;
    };
    let id = meta.id;
    let configured = analytics_is_configured(id, settings);
    let fingerprint = config_fingerprint(id, settings);
    let now = Instant::now();

    let generation = {
        // Recover from a poisoned mutex instead of wedging the provider forever.
        let mut guard = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !configured {
            if guard.providers.remove(id).is_some() {
                guard.bump_generation(id);
            }
            return false;
        }
        let config_changed = guard
            .providers
            .get(id)
            .is_some_and(|snap| snap.config_fingerprint != fingerprint);
        if config_changed {
            // Token rotation / site change: invalidate the old entry and bump
            // the generation so a fetch started under the old configuration
            // drops its result on completion instead of writing it under the
            // new credential. The in-flight claim itself is preserved below —
            // the running worker owns releasing it.
            guard.providers.remove(id);
            guard.bump_generation(id);
        }
        if guard.in_flight.contains_key(&id) {
            return false;
        }
        if let Some(snap) = guard.providers.get(id) {
            if let Some(retry_at) = snap.next_retry_at
                && now < retry_at
            {
                // Respect active HTTP 429 rate-limit backoff even on manual refresh unless config changed.
                let is_rate_limited =
                    matches!(snap.error, Some(AnalyticsError::RateLimited { .. }));
                if !force || is_rate_limited {
                    return false;
                }
            }
            if !force
                && snap
                    .last_fetched
                    .is_some_and(|at| now.saturating_duration_since(at) < ANALYTICS_POLL_INTERVAL)
            {
                return false;
            }
        }
        let generation = guard.generation(id);
        guard.in_flight.insert(id, generation);
        let entry = guard.providers.entry(id).or_default();
        entry.loading = true;
        entry.generation = generation;
        entry.config_fingerprint.clone_from(&fingerprint);
        drop(guard);
        generation
    };

    let cache_clone = Arc::clone(cache);
    let settings_clone = settings.clone();
    let spawned = spawn_named(
        format!("otb-analytics-{id}"),
        Box::new(move || {
            let mut flight = AnalyticsFlightGuard {
                cache: Arc::clone(&cache_clone),
                id,
                generation,
                published: false,
            };
            let result = fetch_analytics_provider(id, &settings_clone);
            let finished = Instant::now();
            {
                let mut guard = cache_clone
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if guard.in_flight.get(id) == Some(&generation) {
                    guard.in_flight.remove(id);
                }
                // Drop the result unless this fetch is still the current
                // generation under the fingerprint it started with: a release,
                // config change or token rotation mid-flight bumps the
                // generation, and writing then would resurrect stale data
                // (or another credential's) and clear the new worker's
                // `loading`. The flight guard above releases only this
                // fetch's own claim on exit (including panic).
                let still_current =
                    analytics_completion_is_current(&guard, id, generation, &fingerprint);
                flight.published = still_current;
                if still_current && let Some(entry) = guard.providers.get_mut(id) {
                    entry.loading = false;
                    match result {
                        Ok(parsed) => {
                            entry.primary_count = Some(parsed.primary_count);
                            entry.secondary_count = parsed.secondary_count;
                            entry.trend_pct = parsed.trend_pct;
                            entry.secondary_trend_pct = parsed.secondary_trend_pct;
                            entry.daily = parsed.daily;
                            entry.error = None;
                            entry.last_fetched = Some(finished);
                            entry.next_retry_at = None;
                        }
                        Err(err) => {
                            entry.error = Some(err);
                            entry.next_retry_at = Some(finished + analytics_retry_delay(err));
                        }
                    }
                }
                drop(guard);
            }
            on_complete();
        }),
    )
    .is_ok();

    if !spawned {
        let mut guard = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.in_flight.get(id) == Some(&generation) {
            guard.in_flight.remove(id);
        }
        if let Some(entry) = guard.providers.get_mut(id)
            && entry.generation == generation
        {
            entry.loading = false;
        }
        drop(guard);
    }
    spawned
}

#[cfg(test)]
mod generation_guard_tests {
    use super::*;

    fn cache_with_entry(generation: u64, fingerprint: &str) -> AnalyticsCache {
        let mut cache = AnalyticsCache::default();
        cache.generations.insert("dev_dub", generation);
        cache.in_flight.insert("dev_dub", generation);
        cache.providers.insert(
            "dev_dub",
            AnalyticsSnapshot {
                loading: true,
                generation,
                config_fingerprint: fingerprint.to_owned(),
                ..Default::default()
            },
        );
        cache
    }

    #[test]
    fn secret_stamp_change_rotates_the_fingerprint_even_with_a_key_present() {
        // Token rotation A->B: `has_key` stays true, so only the secret
        // stamp (mtime/len of the rewritten DPAPI file) tells them apart.
        let before = analytics_config_fingerprint(true, "100:5:64", "example.com", true);
        let after = analytics_config_fingerprint(true, "200:5:72", "example.com", true);
        assert_ne!(before, after);
        // Unchanged inputs keep a stable fingerprint (no spurious refetch).
        assert_eq!(
            before,
            analytics_config_fingerprint(true, "100:5:64", "example.com", true)
        );
        // Providers without a site id ignore it in the fingerprint.
        assert_eq!(
            analytics_config_fingerprint(true, "s", "a.example", false),
            analytics_config_fingerprint(true, "s", "b.example", false)
        );
    }

    #[test]
    fn release_bumps_generation_and_keeps_the_flight_claim() {
        let mut cache = cache_with_entry(1, "same-fingerprint");
        cache.release();
        assert!(cache.providers.is_empty());
        assert_eq!(cache.generation("dev_dub"), 2);
        // The running worker still owns its claim; a re-enable must not be
        // able to spawn a competing fetch until it lands.
        assert_eq!(cache.in_flight.get("dev_dub"), Some(&1));
    }

    #[test]
    fn aba_cycle_cannot_reuse_a_stale_completion() {
        // Disable->enable with the identical fingerprint string: only the
        // generation separates the stale worker (gen 1) from the new entry
        // (gen 2). The stale completion must be dropped and must not clear
        // the new entry's loading flag or flight claim.
        let mut cache = cache_with_entry(1, "same-fingerprint");
        cache.release();
        cache.in_flight.insert("dev_dub", 2);
        cache.providers.insert(
            "dev_dub",
            AnalyticsSnapshot {
                loading: true,
                generation: 2,
                config_fingerprint: "same-fingerprint".to_owned(),
                ..Default::default()
            },
        );

        assert!(!analytics_completion_is_current(
            &cache,
            "dev_dub",
            1,
            "same-fingerprint"
        ));
        assert!(analytics_completion_is_current(
            &cache,
            "dev_dub",
            2,
            "same-fingerprint"
        ));

        let shared = Arc::new(Mutex::new(cache));
        let guard = AnalyticsFlightGuard {
            cache: Arc::clone(&shared),
            id: "dev_dub",
            generation: 1,
            published: false,
        };
        drop(guard);
        let cache = shared.lock().unwrap();
        assert!(cache.providers["dev_dub"].loading);
        assert_eq!(cache.in_flight.get("dev_dub"), Some(&2));
        drop(cache);
    }
}
