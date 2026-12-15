use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{DockSettings, currency_instance_id, parse_currency_instance_id};
use std::sync::{Arc, Mutex};

use super::telemetry::{self, CurrencyCache, CurrencyQuoteSnapshot, CurrencyStatus};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CurrencyDisplay {
    pub pair: String,
    pub base: String,
    pub quote: String,
    pub rate: Option<String>,
    pub rate_value: Option<f64>,
    pub change: Option<String>,
    pub change_positive: bool,
    pub stale: bool,
    pub status_key: &'static str,
    pub published_on: Option<String>,
    pub high_30d: Option<String>,
    pub low_30d: Option<String>,
    pub history: Vec<Option<f32>>,
}

/// Action IDs for the interactive Currency flyout converter.
pub const CURRENCY_ACTION_REFRESH: u32 = 1;
pub const CURRENCY_INPUT_AMOUNT: u32 = 20;
pub const CURRENCY_ACTION_SWAP: u32 = 21;

/// Formats the live bidirectional conversion result (`amount` in `base -> quote`,
/// or `quote -> base` when `swapped` is true). Returns `"—"` if the rate or input
/// is missing, zero, negative, or non-finite.
#[must_use]
pub fn format_converted_currency(
    amount_text: &str,
    rate_value: Option<f64>,
    swapped: bool,
    base: &str,
    quote: &str,
) -> String {
    let Some(rate) = rate_value.filter(|r| r.is_finite() && *r > 0.0) else {
        return "—".to_owned();
    };
    let normalized = amount_text.trim().replace(',', ".");
    let Ok(amount) = normalized.parse::<f64>() else {
        return "—".to_owned();
    };
    if !amount.is_finite() || amount < 0.0 {
        return "—".to_owned();
    }
    let converted = if swapped {
        amount / rate
    } else {
        amount * rate
    };
    if !converted.is_finite() {
        return "—".to_owned();
    }
    let target = if swapped { base } else { quote };
    let decimals = if converted >= 1.0 { 2 } else { 4 };
    let num = format_decimal(converted, decimals, 2);
    if target.is_empty() {
        num
    } else {
        format!("{num} {target}")
    }
}

pub fn currency_display(cache: &CurrencyCache, settings: &DockSettings) -> CurrencyDisplay {
    build_currency_display(cache, settings, None)
}

impl super::WidgetRuntime {
    /// Cache behind the currency dock chip `id`: the original cache for the primary
    /// `currency` chip, an independent per-pair cache for `currency:<BASE>-<QUOTE>`.
    pub fn currency_cache_for(&self, id: &str) -> Arc<Mutex<CurrencyCache>> {
        if parse_currency_instance_id(id).is_none() {
            return Arc::clone(&self.currency);
        }
        self.currency_pairs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .cache_for(id)
    }

    /// Chip/tooltip display of the currency chip `id`. Before the first refresh the pair
    /// label comes from the settings (primary) or the instance ID (additional pairs).
    pub fn currency_widget_display(&self, id: &str, settings: &DockSettings) -> CurrencyDisplay {
        let cache = self.currency_cache_for(id);
        let guard = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        build_currency_display(&guard, settings, settings.currency_pair_for_widget(id))
    }

    /// Hover tooltip of the currency chip `id`.
    pub fn currency_tooltip(&self, id: &str, settings: &DockSettings) -> String {
        let display = self.currency_widget_display(id, settings);
        let freshness = if display.stale {
            format!(" · {}", loc::t(display.status_key))
        } else {
            String::new()
        };
        match (display.rate, display.change) {
            (Some(rate), Some(change)) => {
                format!("{} · {rate} · {change}{freshness}", display.pair)
            }
            (Some(rate), None) => format!("{} · {rate}{freshness}", display.pair),
            (None, _) => format!("{} · {}", display.pair, loc::t(display.status_key)),
        }
    }

    /// Refreshes every configured pair in one batched ECB request while hydrating empty caches
    /// immediately from the last verified on-disk snapshot. Caches of removed pairs are dropped.
    pub fn refresh_currency_pairs(&self, settings: &DockSettings, force: bool) {
        let refresh_minutes = settings.currency_refresh_minutes();
        let extra = settings.currency_extra_pairs();
        let ids: Vec<String> = extra
            .iter()
            .map(|(base, quote)| currency_instance_id(base, quote))
            .collect();
        let mut pairs = self
            .currency_pairs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pairs.retain_ids(&ids);
        let mut batch = Vec::with_capacity(1 + extra.len());
        batch.push((
            settings.currency_base(),
            settings.currency_quote(),
            Arc::clone(&self.currency),
        ));
        for ((base, quote), id) in extra.iter().zip(&ids) {
            batch.push((base.clone(), quote.clone(), pairs.cache_for(id)));
        }
        drop(pairs);
        telemetry::refresh_currency_batch(&batch, refresh_minutes, force);
    }
}

fn build_currency_display(
    cache: &CurrencyCache,
    settings: &DockSettings,
    fallback_pair: Option<(String, String)>,
) -> CurrencyDisplay {
    let snapshot = cache.snapshot.as_ref();
    let (base, quote) = match (snapshot, fallback_pair.as_ref()) {
        (Some(value), _) => (value.base.as_str(), value.quote.as_str()),
        (None, Some((base, quote))) if cache.base.is_empty() => (base.as_str(), quote.as_str()),
        (None, _) => (cache.base.as_str(), cache.quote.as_str()),
    };
    let pair = if valid_pair(base, quote) {
        format!("{base}/{quote}")
    } else {
        loc::t("CurrencyPairInvalid")
    };
    let status_key = status_key(cache.status);
    let mut display = CurrencyDisplay {
        pair,
        base: base.to_owned(),
        quote: quote.to_owned(),
        status_key,
        stale: cache.status == CurrencyStatus::Stale,
        ..CurrencyDisplay::default()
    };
    if let Some(snapshot) = snapshot {
        apply_snapshot(&mut display, snapshot, settings);
    }
    display
}

fn apply_snapshot(
    display: &mut CurrencyDisplay,
    snapshot: &CurrencyQuoteSnapshot,
    settings: &DockSettings,
) {
    display.rate = Some(format_rate(snapshot.rate));
    display.rate_value =
        (snapshot.rate.is_finite() && snapshot.rate > 0.0).then_some(snapshot.rate);
    if settings.currency_show_change() {
        display.change = snapshot.change_percent.map(format_percent);
        display.change_positive = snapshot.change_percent.is_some_and(|value| value >= 0.0);
    }
    display.published_on = format_published_date(&snapshot.published_on, settings);
    display.history = snapshot
        .history
        .iter()
        .map(|point| {
            point.value.and_then(|v| {
                let f = v as f32;
                (f.is_finite() && f > 0.0).then_some(f)
            })
        })
        .collect();
    let valid_rates = snapshot.history.iter().filter_map(|p| p.value);
    display.high_30d = valid_rates.clone().reduce(f64::max).map(format_rate);
    display.low_30d = valid_rates.reduce(f64::min).map(format_rate);
}

fn status_key(status: CurrencyStatus) -> &'static str {
    match status {
        CurrencyStatus::Idle | CurrencyStatus::Loading => "CurrencyLoading",
        CurrencyStatus::Available => "CurrencyAvailable",
        CurrencyStatus::Unavailable => "CurrencyUnavailable",
        CurrencyStatus::Failed => "CurrencyFailed",
        CurrencyStatus::Stale => "CurrencyStale",
    }
}

fn valid_pair(base: &str, quote: &str) -> bool {
    !base.is_empty() && !quote.is_empty() && base != quote
}

fn format_published_date(value: &str, settings: &DockSettings) -> Option<String> {
    let mut parts = value.split('-');
    let year = parts.next()?.parse::<i32>().ok()?;
    let month = parts.next()?.parse::<u32>().ok()?;
    let day = parts.next()?.parse::<u32>().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(super::telemetry::format_date_parts(
        year,
        month,
        day,
        settings.date_format,
    ))
}

fn format_rate(value: f64) -> String {
    format_decimal(value, 4, 2)
}

fn format_percent(value: f64) -> String {
    let sign = if value >= 0.0 { "+" } else { "−" };
    loc::t_fmt(
        "Percent",
        &[&format!("{sign}{}", format_decimal(value.abs(), 2, 2))],
    )
}

pub(super) fn format_decimal(value: f64, max_decimals: usize, min_decimals: usize) -> String {
    if !value.is_finite() {
        return "—".to_owned();
    }
    let raw = format!("{value:.max_decimals$}");
    let (integer, decimals) = raw.split_once('.').unwrap_or((&raw, ""));
    let decimals = decimals.trim_end_matches('0');
    let decimals = if decimals.len() < min_decimals {
        let mut padded = decimals.to_owned();
        padded.extend(std::iter::repeat_n('0', min_decimals - decimals.len()));
        padded
    } else {
        decimals.to_owned()
    };
    if decimals.is_empty() {
        integer.to_owned()
    } else {
        format!("{integer}{}{}", decimal_separator(), decimals)
    }
}

fn decimal_separator() -> char {
    let language = loc::language().to_ascii_lowercase();
    if ["de", "es", "fr", "it", "nl", "pl", "pt", "ru", "tr", "uk"]
        .iter()
        .any(|prefix| language.starts_with(prefix))
    {
        ','
    } else {
        '.'
    }
}
