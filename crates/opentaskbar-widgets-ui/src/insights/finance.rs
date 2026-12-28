//! Candle chart and price alerts of the finance flyouts.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{
    AlertDirection, AlertMarket, DockSettings, PriceAlert, WidgetInsight, stock_market_instance_id,
};
use opentaskbar_ui::flyout::FlyoutBlock;
use opentaskbar_widgets::insights::finance::{
    AlertDisplayState, MAX_CANDLE_BARS, PriceAlertTracker, aggregate_candles,
    normalize_alert_symbol,
};

use crate::insights::{PollContext, heading};
use crate::local_store::{self, JsonDocument, JsonFile};
use crate::{WidgetRuntime, telemetry};

const FILE_NAME: &str = "finance-alert-state.json";

#[derive(Default)]
struct StoredAlertState(PriceAlertTracker);

impl JsonDocument for StoredAlertState {
    fn to_json(&self) -> String {
        self.0.to_json()
    }

    fn from_json(text: &str) -> Option<Self> {
        PriceAlertTracker::from_json(text).map(Self)
    }
}

const MAX_PENDING_TOASTS: usize = 32;
const MAX_TOAST_RETRY_ATTEMPTS: u8 = 3;

#[derive(Default)]
pub struct State {
    file: Mutex<Option<JsonFile<StoredAlertState>>>,
    pending_toasts: Mutex<std::collections::VecDeque<(String, u8)>>,
}

impl State {
    #[cfg(test)]
    fn with_path(path: std::path::PathBuf) -> Self {
        Self {
            file: Mutex::new(Some(JsonFile::new(path))),
            pending_toasts: Mutex::new(std::collections::VecDeque::new()),
        }
    }
}

fn collect_crypto_quotes(rt: &WidgetRuntime) -> HashMap<String, f64> {
    let mut quotes = HashMap::new();
    let Ok(cache) = rt.crypto.lock() else {
        return quotes;
    };
    if cache.status != telemetry::CryptoStatus::Available {
        return quotes;
    }
    let Some(snapshot) = &cache.snapshot else {
        return quotes;
    };
    for asset in &snapshot.assets {
        if asset.status != telemetry::CryptoAssetStatus::Available {
            continue;
        }
        let Some(price) = asset.close_price.filter(|p| p.is_finite() && *p > 0.0) else {
            continue;
        };
        let symbol_key = normalize_alert_symbol(&asset.symbol);
        if !symbol_key.is_empty() {
            quotes.insert(symbol_key, price);
        }
        let pair_key = normalize_alert_symbol(&asset.pair);
        if !pair_key.is_empty() {
            quotes.insert(pair_key, price);
        }
    }
    quotes
}

fn collect_stock_quotes(rt: &WidgetRuntime, settings: &DockSettings) -> HashMap<String, f64> {
    let mut quotes = HashMap::new();
    let mut read_cache = |cache: &telemetry::StockMarketCache| {
        if cache.status != telemetry::StockMarketStatus::Available {
            return;
        }
        let Some(snapshot) = &cache.snapshot else {
            return;
        };
        if snapshot.smart_mid.is_finite() && snapshot.smart_mid > 0.0 {
            let key = normalize_alert_symbol(&snapshot.symbol);
            if !key.is_empty() {
                quotes.insert(key, snapshot.smart_mid);
            }
        }
        for item in &snapshot.list {
            if item.price.is_finite() && item.price > 0.0 {
                let key = normalize_alert_symbol(&item.symbol);
                if !key.is_empty() {
                    quotes.entry(key).or_insert(item.price);
                }
            }
        }
    };

    if let Ok(primary) = rt.stock_market.lock() {
        read_cache(&primary);
    }

    for extra_symbol in settings.stock_market_extra_symbols() {
        let id = stock_market_instance_id(&extra_symbol);
        let cache = rt.stock_market_cache_for(&id);
        if let Ok(guard) = cache.lock() {
            read_cache(&guard);
        }
    }
    quotes
}

fn format_alert_price(value: f64) -> String {
    if !value.is_finite() || value <= 0.0 {
        return "–".to_owned();
    }
    if value >= 1.0 && value.fract().abs() < 0.005 {
        format!("{value:.0}")
    } else if value >= 1.0 {
        format!("{value:.2}")
    } else {
        let raw = format!("{value:.6}");
        raw.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn clear_state(state: &State) {
    let mut pending = state
        .pending_toasts
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    pending.clear();
    drop(pending);
    let mut guard = state.file.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(file) = guard.as_mut()
        && file.loaded().is_some()
    {
        let tracker = &mut file.get().0;
        tracker.clear();
        if tracker.take_changed() {
            file.save_background();
        }
    }
}

fn evaluate_and_persist<F>(state: &State, alerts: &[PriceAlert], quote_for: F) -> Vec<PriceAlert>
where
    F: FnMut(AlertMarket, &str) -> Option<f64>,
{
    if alerts.is_empty() {
        clear_state(state);
        return Vec::new();
    }
    let mut guard = state.file.lock().unwrap_or_else(PoisonError::into_inner);
    let file = guard.get_or_insert_with(|| JsonFile::new(local_store::data_path(FILE_NAME)));
    let tracker = &mut file.get().0;
    let fired: Vec<PriceAlert> = tracker
        .evaluate(alerts, quote_for)
        .into_iter()
        .cloned()
        .collect();
    if tracker.take_changed() {
        file.save_background();
    }
    drop(guard);
    fired
}

fn dispatch_pending_toasts<F>(state: &State, new_messages: Vec<String>, mut spawn: F)
where
    F: FnMut(String) -> bool,
{
    let batch: Vec<(String, u8)> = {
        let mut queue = state
            .pending_toasts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for message in new_messages {
            while queue.len() >= MAX_PENDING_TOASTS {
                queue.pop_front();
            }
            queue.push_back((message, 0));
        }
        queue.drain(..).collect()
    };

    let mut retry = Vec::new();
    for (message, attempts) in batch {
        if !spawn(message.clone()) {
            let next = attempts.saturating_add(1);
            if next < MAX_TOAST_RETRY_ATTEMPTS {
                retry.push((message, next));
            }
        }
    }
    if !retry.is_empty() {
        let mut queue = state
            .pending_toasts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for entry in retry {
            while queue.len() >= MAX_PENDING_TOASTS {
                queue.pop_front();
            }
            queue.push_back(entry);
        }
    }
}

pub(super) fn poll(rt: &mut WidgetRuntime, settings: &DockSettings, _context: PollContext) {
    if !rt.insights.live {
        return;
    }
    if !settings.insight_enabled(WidgetInsight::PriceAlerts) {
        clear_state(&rt.insights.finance);
        return;
    }

    let alerts = settings.price_alerts();
    if alerts.is_empty() {
        clear_state(&rt.insights.finance);
        return;
    }

    let has_crypto = alerts.iter().any(|a| a.market == AlertMarket::Crypto);
    let has_stock = alerts.iter().any(|a| a.market == AlertMarket::Stock);
    let crypto_quotes = if has_crypto {
        collect_crypto_quotes(rt)
    } else {
        HashMap::new()
    };
    let stock_quotes = if has_stock {
        collect_stock_quotes(rt, settings)
    } else {
        HashMap::new()
    };

    let fired = evaluate_and_persist(
        &rt.insights.finance,
        &alerts,
        |market, symbol| match market {
            AlertMarket::Crypto => crypto_quotes.get(symbol).copied(),
            AlertMarket::Stock => stock_quotes.get(symbol).copied(),
        },
    );

    let messages: Vec<String> = fired
        .iter()
        .map(|alert| {
            let price_text = format_alert_price(alert.price);
            match alert.direction {
                AlertDirection::Above => {
                    loc::t(loc::Key::FinancePriceAlertAbove.args(&[&alert.symbol, &price_text]))
                }
                AlertDirection::Below => {
                    loc::t(loc::Key::FinancePriceAlertBelow.args(&[&alert.symbol, &price_text]))
                }
            }
        })
        .collect();

    dispatch_pending_toasts(&rt.insights.finance, messages, |message| {
        // `show_info_toast` initializes WinRT/COM and writes HKCU on first run, so keep it
        // off the dock UI thread. Return `false` on submission failure so the alert retries.
        telemetry::spawn_named(
            "price-alert-toast".to_owned(),
            Box::new(move || {
                let _ = opentaskbar_platform::toast::show_info_toast(&message);
            }),
        )
        .is_ok()
    });
}

pub(super) fn blocks(
    rt: &WidgetRuntime,
    widget_id: &str,
    settings: &DockSettings,
    _is_dark: bool,
) -> Vec<FlyoutBlock> {
    let canonical = crate::canonical_widget_id(widget_id);
    let mut out = Vec::new();

    if canonical == "crypto" && settings.insight_enabled(WidgetInsight::CryptoCandles) {
        let watchlist = settings.crypto_watchlist();
        let quote = settings.crypto_quote();
        let period_hours = settings.crypto_period_hours();
        let symbol = settings
            .crypto_symbol_for_widget(widget_id)
            .or_else(|| settings.crypto_symbol_for_widget("crypto"))
            .or_else(|| watchlist.first().cloned())
            .unwrap_or_else(|| "BTC".to_owned());

        let candles = rt
            .crypto
            .lock()
            .ok()
            .filter(|cache| {
                cache.snapshot.as_ref().is_some_and(|snapshot| {
                    snapshot.watchlist == watchlist
                        && snapshot.quote == quote
                        && snapshot.period_hours == period_hours
                })
            })
            .map(|cache| aggregate_candles(cache.candles_for(&symbol), MAX_CANDLE_BARS))
            .unwrap_or_default();

        out.push(heading(loc::Key::CryptoCandles));
        if candles.is_empty() {
            out.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                loc::Key::CryptoCandlesUnavailable,
            ))));
        } else {
            out.push(FlyoutBlock::CandlestickChart {
                label: format!("{symbol}/{quote}"),
                candles,
            });
        }
    }

    if settings.insight_enabled(WidgetInsight::PriceAlerts)
        && let Some(market) = AlertMarket::from_widget_id(canonical)
    {
        let market_alerts: Vec<_> = settings
            .price_alerts()
            .into_iter()
            .filter(|alert| alert.market == market)
            .collect();
        if !market_alerts.is_empty() {
            let quotes = match market {
                AlertMarket::Crypto => collect_crypto_quotes(rt),
                AlertMarket::Stock => collect_stock_quotes(rt, settings),
            };
            let guard = rt
                .insights
                .finance
                .file
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let tracker = guard.as_ref().and_then(JsonFile::loaded).map(|doc| &doc.0);
            out.push(heading(loc::Key::FinancePriceAlerts));
            for alert in &market_alerts {
                let key = normalize_alert_symbol(&alert.symbol);
                let has_quote = quotes.contains_key(&key);
                let display_state = match tracker {
                    Some(tracker) => tracker.display_state(alert, has_quote),
                    None if has_quote => AlertDisplayState::Waiting,
                    None => AlertDisplayState::NoQuote,
                };
                let status_key = match display_state {
                    AlertDisplayState::Waiting => loc::Key::FinancePriceAlertWaiting,
                    AlertDisplayState::Triggered => loc::Key::FinancePriceAlertTriggered,
                    AlertDisplayState::NoQuote => loc::Key::FinancePriceAlertNoQuote,
                };
                let sign = match alert.direction {
                    AlertDirection::Above => '>',
                    AlertDirection::Below => '<',
                };
                let label = format!(
                    "{} {sign} {}",
                    alert.symbol,
                    format_alert_price(alert.price)
                );
                out.push(FlyoutBlock::StatRow {
                    label: Cow::Owned(label),
                    value: loc::t(status_key).to_owned(),
                });
            }
            drop(guard);
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "otb-finance-alert-{label}-{}-{seq}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).expect("create temp test dir");
            Self(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join(FILE_NAME)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn blocks_empty_when_finance_insights_off() {
        let rt = WidgetRuntime::default();
        let settings = DockSettings::default();
        assert_eq!(
            blocks(&rt, "crypto", &settings, true),
            Vec::<FlyoutBlock>::new()
        );
        assert_eq!(
            blocks(&rt, "stockmarket", &settings, true),
            Vec::<FlyoutBlock>::new()
        );
    }

    #[test]
    fn crypto_candles_unavailable_without_candles_and_renders_when_present() {
        let rt = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        settings.set_insight_enabled(WidgetInsight::CryptoCandles, true);

        let empty_blocks = blocks(&rt, "crypto", &settings, true);
        assert_eq!(empty_blocks.len(), 2);
        assert!(matches!(empty_blocks[1], FlyoutBlock::Note(_)));

        let watchlist = settings.crypto_watchlist();
        let quote = settings.crypto_quote();
        let period_hours = settings.crypto_period_hours();
        let primary = settings
            .crypto_symbol_for_widget("crypto")
            .unwrap_or_else(|| "BTC".to_owned());
        if let Ok(mut cache) = rt.crypto.lock() {
            cache.status = telemetry::CryptoStatus::Available;
            cache.snapshot = Some(telemetry::CryptoMarketSnapshot {
                watchlist: watchlist.clone(),
                quote: quote.clone(),
                period_hours,
                retrieved_at_unix_ms: 1,
                assets: watchlist
                    .iter()
                    .map(|sym| telemetry::CryptoAssetSnapshot {
                        symbol: sym.clone(),
                        pair: format!("{sym}/{quote}"),
                        status: telemetry::CryptoAssetStatus::Available,
                        close_price: Some(50_000.0),
                        high_price: Some(51_000.0),
                        low_price: Some(49_000.0),
                        change_percent: Some(1.0),
                        day_change_percent: Some(1.0),
                        history: vec![50_000.0],
                        last_closed_at_unix: Some(1),
                    })
                    .collect(),
            });
            cache.set_candles_for(
                primary,
                vec![telemetry::CryptoCandle {
                    open: 49_500.0,
                    high: 51_000.0,
                    low: 49_000.0,
                    close: 50_000.0,
                }],
            );
        }

        let filled = blocks(&rt, "crypto", &settings, true);
        assert_eq!(filled.len(), 2);
        assert!(matches!(filled[1], FlyoutBlock::CandlestickChart { .. }));
    }

    #[test]
    fn price_alerts_section_omitted_when_market_has_no_alerts() {
        let rt = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        settings.set_insight_enabled(WidgetInsight::PriceAlerts, true);
        settings.set_price_alerts(&[PriceAlert {
            market: AlertMarket::Stock,
            symbol: "AAPL".to_owned(),
            direction: AlertDirection::Above,
            price: 250.0,
        }]);

        // Crypto has no alerts -> no section.
        assert_eq!(
            blocks(&rt, "crypto", &settings, true),
            Vec::<FlyoutBlock>::new()
        );
        // Stock has one alert -> heading + 1 StatRow (NoQuote).
        let stock_blocks = blocks(&rt, "stockmarket", &settings, true);
        assert_eq!(stock_blocks.len(), 2);
    }

    #[test]
    fn persisted_triggered_alert_survives_restart_until_rearmed() {
        let dir = TempDir::new("restart");
        let path = dir.file();
        let alert = PriceAlert {
            market: AlertMarket::Crypto,
            symbol: "BTC".to_owned(),
            direction: AlertDirection::Above,
            price: 64321.37,
        };
        let alerts = [alert.clone()];

        {
            let state = State::with_path(path.clone());
            let fired = evaluate_and_persist(&state, &alerts, |_, _| Some(65_000.0));
            assert_eq!(fired, vec![alert.clone()]);
        }
        assert!(path.exists());

        // Simulated restart with a fresh State pointing at the same file.
        let restarted = State::with_path(path);
        // Same breach does not fire again.
        assert_eq!(
            evaluate_and_persist(&restarted, &alerts, |_, _| Some(65_000.0)),
            Vec::<PriceAlert>::new()
        );
        // Dropping past 0.5% hysteresis re-arms silently.
        assert_eq!(
            evaluate_and_persist(&restarted, &alerts, |_, _| Some(63_900.0)),
            Vec::<PriceAlert>::new()
        );
        // Crossing again fires exactly once.
        let fired_again = evaluate_and_persist(&restarted, &alerts, |_, _| Some(64_500.0));
        assert_eq!(fired_again, vec![alert]);
    }

    #[test]
    fn corrupt_alert_state_file_starts_empty_without_panic() {
        let dir = TempDir::new("corrupt");
        let path = dir.file();
        std::fs::write(&path, "{not valid json").expect("write corrupt file");

        let alert = PriceAlert {
            market: AlertMarket::Stock,
            symbol: "AAPL".to_owned(),
            direction: AlertDirection::Below,
            price: 180.0,
        };
        let state = State::with_path(path);
        let fired = evaluate_and_persist(&state, std::slice::from_ref(&alert), |_, _| Some(175.0));
        assert_eq!(fired, vec![alert]);
    }

    #[test]
    fn empty_alerts_or_disabled_insight_leaves_no_file() {
        let dir = TempDir::new("noop");
        let path = dir.file();

        {
            let state = State::with_path(path.clone());
            assert_eq!(
                evaluate_and_persist(&state, &[], |_, _| Some(100.0)),
                Vec::<PriceAlert>::new()
            );
            clear_state(&state);
        }
        assert!(!path.exists());

        // Preview runtime (`live == false`) never opens or writes the state file.
        let mut rt = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        settings.set_insight_enabled(WidgetInsight::PriceAlerts, true);
        settings.set_price_alerts(&[PriceAlert {
            market: AlertMarket::Crypto,
            symbol: "BTC".to_owned(),
            direction: AlertDirection::Above,
            price: 100_000.0,
        }]);
        poll(
            &mut rt,
            &settings,
            PollContext {
                now: std::time::Instant::now(),
                remote_allowed: true,
            },
        );
        assert!(rt.insights.finance.file.lock().unwrap().is_none());
    }

    #[test]
    fn clearing_loaded_state_persists_empty_file() {
        let dir = TempDir::new("clear");
        let path = dir.file();
        let alert = PriceAlert {
            market: AlertMarket::Crypto,
            symbol: "ETH".to_owned(),
            direction: AlertDirection::Above,
            price: 3_000.0,
        };

        {
            let state = State::with_path(path.clone());
            assert_eq!(
                evaluate_and_persist(&state, std::slice::from_ref(&alert), |_, _| Some(3_100.0))
                    .len(),
                1
            );
            // Removing all rules clears both memory and disk state.
            assert_eq!(
                evaluate_and_persist(&state, &[], |_, _| Some(3_100.0)),
                Vec::<PriceAlert>::new()
            );
        }

        // After restart, the rule starts armed again and fires on breach.
        let restarted = State::with_path(path);
        assert_eq!(
            evaluate_and_persist(&restarted, &[alert], |_, _| Some(3_100.0)).len(),
            1
        );
    }

    #[test]
    fn rejected_toast_submission_retries_up_to_cap_without_duplicates() {
        let state = State::default();
        let mut seen = Vec::new();
        dispatch_pending_toasts(&state, vec!["BTC > 100".to_owned()], |msg| {
            seen.push(msg);
            false
        });
        assert_eq!(seen.len(), 1);
        assert_eq!(state.pending_toasts.lock().unwrap().len(), 1);

        dispatch_pending_toasts(&state, Vec::new(), |msg| {
            seen.push(msg);
            true
        });
        assert_eq!(seen, vec!["BTC > 100", "BTC > 100"]);
        assert!(state.pending_toasts.lock().unwrap().is_empty());

        dispatch_pending_toasts(&state, vec!["ETH > 4k".to_owned()], |_| false);
        dispatch_pending_toasts(&state, Vec::new(), |_| false);
        dispatch_pending_toasts(&state, Vec::new(), |_| false);
        assert!(
            state.pending_toasts.lock().unwrap().is_empty(),
            "exhausted retries must not stay queued forever"
        );
    }
}
