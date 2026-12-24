//! Price alert evaluation and candle aggregation.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashSet};

use opentaskbar_core::settings::{AlertDirection, AlertMarket, DockSettings, PriceAlert};
use serde_json::{Value, json};

use crate::telemetry::CryptoCandle;

/// Maximum bars rendered in a candlestick chart.
pub const MAX_CANDLE_BARS: usize = 60;
/// Upper bound on raw input candles processed in one call.
const MAX_INPUT_CANDLES: usize = 1024;
/// Relative distance past the threshold required before a triggered alert re-arms (0.5%).
pub const REARM_HYSTERESIS: f64 = 0.005;

const FORMAT_VERSION: u64 = 1;
const MAX_JSON_BYTES: usize = 16 * 1024;
const MAX_SYMBOL_LEN: usize = 20;

const fn market_as_str(market: AlertMarket) -> &'static str {
    match market {
        AlertMarket::Crypto => "crypto",
        AlertMarket::Stock => "stock",
    }
}

fn parse_market(raw: &str) -> Option<AlertMarket> {
    match raw {
        "crypto" => Some(AlertMarket::Crypto),
        "stock" => Some(AlertMarket::Stock),
        _ => None,
    }
}

const fn direction_as_str(direction: AlertDirection) -> &'static str {
    match direction {
        AlertDirection::Above => "above",
        AlertDirection::Below => "below",
    }
}

fn parse_direction(raw: &str) -> Option<AlertDirection> {
    match raw {
        "above" => Some(AlertDirection::Above),
        "below" => Some(AlertDirection::Below),
        _ => None,
    }
}

/// Normalizes a market symbol to uppercase without whitespace or `/`.
#[must_use]
pub fn normalize_alert_symbol(raw: &str) -> String {
    raw.chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '/')
        .collect::<String>()
        .to_ascii_uppercase()
}

fn valid_candle(candle: CryptoCandle) -> bool {
    candle.open.is_finite()
        && candle.high.is_finite()
        && candle.low.is_finite()
        && candle.close.is_finite()
        && candle.open > 0.0
        && candle.high > 0.0
        && candle.low > 0.0
        && candle.close > 0.0
        && candle.high >= candle.low
        && (candle.open as f32).is_finite()
        && (candle.high as f32).is_finite()
        && (candle.low as f32).is_finite()
        && (candle.close as f32).is_finite()
}

/// Filters invalid candles (non-finite, non-positive, or `high < low`) and aggregates
/// them to at most `max_bars` OHLC tuples `(open, high, low, close)`.
#[must_use]
pub fn aggregate_candles(raw: &[CryptoCandle], max_bars: usize) -> Vec<(f32, f32, f32, f32)> {
    let max_bars = max_bars.min(MAX_CANDLE_BARS);
    if max_bars == 0 || raw.is_empty() {
        return Vec::new();
    }

    let bounded = if raw.len() > MAX_INPUT_CANDLES {
        &raw[raw.len() - MAX_INPUT_CANDLES..]
    } else {
        raw
    };
    let valid: Vec<CryptoCandle> = bounded
        .iter()
        .copied()
        .filter(|candle| valid_candle(*candle))
        .collect();
    if valid.is_empty() {
        return Vec::new();
    }

    if valid.len() <= max_bars {
        return valid
            .into_iter()
            .map(|c| (c.open as f32, c.high as f32, c.low as f32, c.close as f32))
            .collect();
    }

    let n = valid.len();
    let mut bars = Vec::with_capacity(max_bars);
    for bucket in 0..max_bars {
        let start = bucket * n / max_bars;
        let end = ((bucket + 1) * n / max_bars).max(start + 1).min(n);
        let slice = &valid[start..end];
        let open = slice[0].open;
        let close = slice[slice.len() - 1].close;
        let mut high = slice[0].high;
        let mut low = slice[0].low;
        for candle in &slice[1..] {
            high = high.max(candle.high);
            low = low.min(candle.low);
        }
        bars.push((open as f32, high as f32, low as f32, close as f32));
    }
    bars
}

/// Display status of one configured price alert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertDisplayState {
    Waiting,
    Triggered,
    NoQuote,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct AlertKey {
    market: AlertMarket,
    symbol: String,
    direction: AlertDirection,
    price_bits: u64,
}

impl AlertKey {
    fn from_alert(alert: &PriceAlert) -> Self {
        Self {
            market: alert.market,
            symbol: normalize_alert_symbol(&alert.symbol),
            direction: alert.direction,
            price_bits: alert.price.to_bits(),
        }
    }

    fn sort_key(&self) -> (&'static str, &str, &'static str, u64) {
        (
            market_as_str(self.market),
            self.symbol.as_str(),
            direction_as_str(self.direction),
            self.price_bits,
        )
    }
}

impl Ord for AlertKey {
    fn cmp(&self, other: &Self) -> Ordering {
        self.sort_key().cmp(&other.sort_key())
    }
}

impl PartialOrd for AlertKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Pure hysteresis state machine for price alerts.
#[derive(Clone, Debug, Default)]
pub struct PriceAlertTracker {
    triggered: BTreeSet<AlertKey>,
    changed: bool,
}

impl PriceAlertTracker {
    pub fn clear(&mut self) {
        if !self.triggered.is_empty() {
            self.triggered.clear();
            self.changed = true;
        }
    }

    /// Returns whether the set of triggered alerts changed since the last call
    /// and resets the flag.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Serializes the triggered alert set to versioned JSON.
    #[must_use]
    pub fn to_json(&self) -> String {
        let triggered: Vec<Value> = self
            .triggered
            .iter()
            .map(|key| {
                let price = f64::from_bits(key.price_bits);
                json!({
                    "market": market_as_str(key.market),
                    "symbol": key.symbol,
                    "direction": direction_as_str(key.direction),
                    "price": price.to_string(),
                })
            })
            .collect();
        json!({
            "version": FORMAT_VERSION,
            "triggered": triggered,
        })
        .to_string()
    }

    /// Parses a versioned JSON snapshot of triggered alerts.
    /// Rejects corrupt, oversized, out-of-range or unknown entries without panicking.
    #[must_use]
    pub fn from_json(text: &str) -> Option<Self> {
        if text.len() > MAX_JSON_BYTES {
            return None;
        }
        let value: Value = serde_json::from_str(text).ok()?;
        let obj = value.as_object()?;
        if obj.get("version")?.as_u64()? != FORMAT_VERSION {
            return None;
        }
        let items = obj.get("triggered")?.as_array()?;
        if items.len() > DockSettings::PRICE_ALERTS_MAX {
            return None;
        }
        let mut triggered = BTreeSet::new();
        for item in items {
            let entry = item.as_object()?;
            let market = parse_market(entry.get("market")?.as_str()?)?;
            let symbol = normalize_alert_symbol(entry.get("symbol")?.as_str()?);
            if symbol.is_empty() || symbol.len() > MAX_SYMBOL_LEN {
                return None;
            }
            let direction = parse_direction(entry.get("direction")?.as_str()?)?;
            let price = entry.get("price")?.as_str()?.parse::<f64>().ok()?;
            if !price.is_finite() || price <= 0.0 {
                return None;
            }
            triggered.insert(AlertKey {
                market,
                symbol,
                direction,
                price_bits: price.to_bits(),
            });
        }
        Some(Self {
            triggered,
            changed: false,
        })
    }

    /// Evaluates `alerts` against live quotes returned by `quote_for`.
    /// Removed or edited alerts lose their prior state. Returns the alerts
    /// that transitioned from armed to triggered on this step.
    pub fn evaluate<'a, F>(
        &mut self,
        alerts: &'a [PriceAlert],
        mut quote_for: F,
    ) -> Vec<&'a PriceAlert>
    where
        F: FnMut(AlertMarket, &str) -> Option<f64>,
    {
        let active_keys: HashSet<AlertKey> = alerts.iter().map(AlertKey::from_alert).collect();
        let before_len = self.triggered.len();
        self.triggered.retain(|key| active_keys.contains(key));
        if self.triggered.len() != before_len {
            self.changed = true;
        }

        let mut fired = Vec::new();
        for alert in alerts {
            if !alert.price.is_finite() || alert.price <= 0.0 {
                continue;
            }
            let key = AlertKey::from_alert(alert);
            let Some(price) =
                quote_for(alert.market, &key.symbol).filter(|p| p.is_finite() && *p > 0.0)
            else {
                continue;
            };

            if self.triggered.contains(&key) {
                let rearmed = match alert.direction {
                    AlertDirection::Above => price <= alert.price * (1.0 - REARM_HYSTERESIS),
                    AlertDirection::Below => price >= alert.price * (1.0 + REARM_HYSTERESIS),
                };
                if rearmed {
                    self.triggered.remove(&key);
                    self.changed = true;
                }
            } else {
                let crossed = match alert.direction {
                    AlertDirection::Above => price >= alert.price,
                    AlertDirection::Below => price <= alert.price,
                };
                if crossed {
                    self.triggered.insert(key);
                    self.changed = true;
                    fired.push(alert);
                }
            }
        }
        fired
    }

    #[must_use]
    pub fn display_state(&self, alert: &PriceAlert, has_quote: bool) -> AlertDisplayState {
        if !has_quote {
            return AlertDisplayState::NoQuote;
        }
        if self.triggered.contains(&AlertKey::from_alert(alert)) {
            AlertDisplayState::Triggered
        } else {
            AlertDisplayState::Waiting
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candle(open: f64, high: f64, low: f64, close: f64) -> CryptoCandle {
        CryptoCandle {
            open,
            high,
            low,
            close,
        }
    }

    #[test]
    fn aggregate_candles_rejects_bad_values_and_merges_to_max_bars() {
        let bad = [
            candle(f64::NAN, 10.0, 9.0, 9.5),
            candle(10.0, f64::INFINITY, 9.0, 9.5),
            candle(10.0, 8.0, 9.0, 9.5), // high < low
            candle(0.0, 10.0, 9.0, 9.5),
            candle(10.0, 12.0, 9.0, 11.0),
        ];
        let cleaned = aggregate_candles(&bad, MAX_CANDLE_BARS);
        assert_eq!(cleaned, vec![(10.0, 12.0, 9.0, 11.0)]);

        // 120 candles -> 60 bars, each merging 2 consecutive candles.
        let mut many = Vec::with_capacity(120);
        for i in 0..120 {
            let base = 100.0 + f64::from(i);
            many.push(candle(base, base + 5.0, base - 2.0, base + 1.0));
        }
        let bars = aggregate_candles(&many, MAX_CANDLE_BARS);
        assert_eq!(bars.len(), MAX_CANDLE_BARS);
        // First bucket merges candle 0 and candle 1: open=100, high=106, low=98, close=102.
        assert_eq!(bars[0], (100.0, 106.0, 98.0, 102.0));
        // Last bucket merges candle 118 and candle 119: open=218, high=224, low=216, close=220.
        assert_eq!(bars[59], (218.0, 224.0, 216.0, 220.0));
    }

    #[test]
    fn alert_fires_once_respects_hysteresis_and_rearms() {
        let alert = PriceAlert {
            market: AlertMarket::Crypto,
            symbol: "BTCUSD".to_owned(),
            direction: AlertDirection::Above,
            price: 100_000.0,
        };
        let alerts = [alert.clone()];
        let mut tracker = PriceAlertTracker::default();

        // First quote at or above limit fires immediately.
        let fired = tracker.evaluate(&alerts, |_, _| Some(100_000.0));
        assert_eq!(fired.len(), 1);
        assert_eq!(
            tracker.display_state(&alert, true),
            AlertDisplayState::Triggered
        );

        // Staying above does not fire again.
        assert_eq!(
            tracker.evaluate(&alerts, |_, _| Some(101_000.0)),
            Vec::<&PriceAlert>::new()
        );

        // Dipping by less than 0.5% (99,600 > 99,500) does not re-arm.
        assert_eq!(
            tracker.evaluate(&alerts, |_, _| Some(99_600.0)),
            Vec::<&PriceAlert>::new()
        );
        assert_eq!(
            tracker.display_state(&alert, true),
            AlertDisplayState::Triggered
        );
        assert_eq!(
            tracker.evaluate(&alerts, |_, _| Some(100_500.0)),
            Vec::<&PriceAlert>::new()
        );

        // Dropping past 0.5% below limit (<= 99,500) re-arms without firing.
        assert_eq!(
            tracker.evaluate(&alerts, |_, _| Some(99_500.0)),
            Vec::<&PriceAlert>::new()
        );
        assert_eq!(
            tracker.display_state(&alert, true),
            AlertDisplayState::Waiting
        );

        // Crossing again now fires once more.
        let fired_again = tracker.evaluate(&alerts, |_, _| Some(100_100.0));
        assert_eq!(fired_again.len(), 1);
    }

    #[test]
    fn below_alert_hysteresis_missing_quote_and_edited_alert() {
        let alert = PriceAlert {
            market: AlertMarket::Stock,
            symbol: "AAPL".to_owned(),
            direction: AlertDirection::Below,
            price: 200.0,
        };
        let mut tracker = PriceAlertTracker::default();

        // Missing quote does not fire and reports NoQuote.
        assert_eq!(
            tracker.evaluate(std::slice::from_ref(&alert), |_, _| None),
            Vec::<&PriceAlert>::new()
        );
        assert_eq!(
            tracker.display_state(&alert, false),
            AlertDisplayState::NoQuote
        );

        // Trigger below 200.
        assert_eq!(
            tracker
                .evaluate(std::slice::from_ref(&alert), |_, _| Some(199.0))
                .len(),
            1
        );
        // 200.5 is within 0.5% (re-arm threshold is 201.0) -> stays triggered.
        assert_eq!(
            tracker.evaluate(std::slice::from_ref(&alert), |_, _| Some(200.5)),
            Vec::<&PriceAlert>::new()
        );
        assert_eq!(
            tracker.display_state(&alert, true),
            AlertDisplayState::Triggered
        );
        // 201.0 re-arms.
        assert_eq!(
            tracker.evaluate(std::slice::from_ref(&alert), |_, _| Some(201.0)),
            Vec::<&PriceAlert>::new()
        );
        assert_eq!(
            tracker.display_state(&alert, true),
            AlertDisplayState::Waiting
        );

        // Trigger again, then edit the alert price -> edited alert starts armed and can fire.
        assert_eq!(
            tracker
                .evaluate(std::slice::from_ref(&alert), |_, _| Some(198.0))
                .len(),
            1
        );
        let edited = PriceAlert {
            price: 199.0,
            ..alert
        };
        assert_eq!(tracker.evaluate(&[edited], |_, _| Some(198.0)).len(), 1);
    }

    #[test]
    fn json_round_trip_preserves_exact_price_bits_and_deterministic_order() {
        let a_stock = PriceAlert {
            market: AlertMarket::Stock,
            symbol: "AAPL".to_owned(),
            direction: AlertDirection::Below,
            price: 0.1,
        };
        let a_crypto = PriceAlert {
            market: AlertMarket::Crypto,
            symbol: "BTC/USDT".to_owned(),
            direction: AlertDirection::Above,
            price: 64321.37,
        };

        let mut tracker = PriceAlertTracker::default();
        assert_eq!(
            tracker
                .evaluate(
                    &[a_stock.clone(), a_crypto.clone()],
                    |market, _| match market {
                        AlertMarket::Crypto => Some(65_000.0),
                        AlertMarket::Stock => Some(0.05),
                    }
                )
                .len(),
            2
        );
        assert!(tracker.take_changed());

        let json = tracker.to_json();
        let value: Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(
            value,
            json!({"version": 1, "triggered": [
                {"market": "crypto", "symbol": "BTCUSDT", "direction": "above", "price": "64321.37"},
                {"market": "stock", "symbol": "AAPL", "direction": "below", "price": "0.1"},
            ]})
        );

        let mut restored = PriceAlertTracker::from_json(&json).expect("valid snapshot");
        assert!(!restored.take_changed());
        assert_eq!(restored.to_json(), json);

        let bits: Vec<u64> = restored
            .triggered
            .iter()
            .map(|key| key.price_bits)
            .collect();
        assert_eq!(bits, [64321.37_f64.to_bits(), 0.1_f64.to_bits()]);
    }

    #[test]
    fn restored_triggered_alert_suppresses_repeat_and_rearms_by_hysteresis() {
        let alert = PriceAlert {
            market: AlertMarket::Crypto,
            symbol: "BTC".to_owned(),
            direction: AlertDirection::Above,
            price: 100_000.0,
        };
        let alerts = [alert.clone()];

        let mut before = PriceAlertTracker::default();
        assert_eq!(before.evaluate(&alerts, |_, _| Some(100_500.0)).len(), 1);
        let raw = before.to_json();

        // After restart: same breach does not fire again.
        let mut after = PriceAlertTracker::from_json(&raw).expect("valid snapshot");
        assert_eq!(
            after.evaluate(&alerts, |_, _| Some(100_500.0)),
            Vec::<&PriceAlert>::new()
        );
        assert!(!after.take_changed());
        assert_eq!(
            after.display_state(&alert, true),
            AlertDisplayState::Triggered
        );

        // Dip within 0.5% does not re-arm.
        assert_eq!(
            after.evaluate(&alerts, |_, _| Some(99_600.0)),
            Vec::<&PriceAlert>::new()
        );
        assert!(!after.take_changed());

        // Past 0.5% re-arms silently and marks changed.
        assert_eq!(
            after.evaluate(&alerts, |_, _| Some(99_500.0)),
            Vec::<&PriceAlert>::new()
        );
        assert!(after.take_changed());
        assert_eq!(
            after.display_state(&alert, true),
            AlertDisplayState::Waiting
        );

        // Next crossing fires once.
        assert_eq!(after.evaluate(&alerts, |_, _| Some(100_000.0)).len(), 1);
        assert!(after.take_changed());

        // First quote after restart already past re-arm distance re-arms silently.
        let mut immediate_rearm = PriceAlertTracker::from_json(&raw).expect("valid snapshot");
        assert_eq!(
            immediate_rearm.evaluate(&alerts, |_, _| Some(99_000.0)),
            Vec::<&PriceAlert>::new()
        );
        assert!(immediate_rearm.take_changed());
        assert_eq!(
            immediate_rearm
                .evaluate(&alerts, |_, _| Some(100_000.0))
                .len(),
            1
        );
    }

    #[test]
    fn missing_quote_after_restore_preserves_triggered_state() {
        let alert = PriceAlert {
            market: AlertMarket::Stock,
            symbol: "MSFT".to_owned(),
            direction: AlertDirection::Above,
            price: 400.0,
        };
        let alerts = [alert.clone()];

        let mut before = PriceAlertTracker::default();
        assert_eq!(before.evaluate(&alerts, |_, _| Some(410.0)).len(), 1);

        let mut after = PriceAlertTracker::from_json(&before.to_json()).expect("valid snapshot");
        assert_eq!(
            after.evaluate(&alerts, |_, _| None),
            Vec::<&PriceAlert>::new()
        );
        assert!(!after.take_changed());
        assert_eq!(
            after.display_state(&alert, false),
            AlertDisplayState::NoQuote
        );
        assert_eq!(
            after.display_state(&alert, true),
            AlertDisplayState::Triggered
        );

        // When the breaching quote returns, it still does not fire twice.
        assert_eq!(
            after.evaluate(&alerts, |_, _| Some(405.0)),
            Vec::<&PriceAlert>::new()
        );
        assert!(!after.take_changed());
    }

    #[test]
    fn edited_or_removed_restored_rule_loses_triggered_state() {
        let base = PriceAlert {
            market: AlertMarket::Crypto,
            symbol: "ETH".to_owned(),
            direction: AlertDirection::Above,
            price: 3_000.0,
        };
        let mut before = PriceAlertTracker::default();
        assert_eq!(
            before
                .evaluate(std::slice::from_ref(&base), |_, _| Some(3_100.0))
                .len(),
            1
        );
        let raw = before.to_json();

        // Edited price -> fires as new rule.
        let mut t_price = PriceAlertTracker::from_json(&raw).expect("valid snapshot");
        let edited_price = PriceAlert {
            price: 3_050.0,
            ..base.clone()
        };
        assert_eq!(
            t_price
                .evaluate(&[edited_price], |_, _| Some(3_100.0))
                .len(),
            1
        );
        assert!(t_price.take_changed());

        // Edited direction -> fires as new rule.
        let mut t_dir = PriceAlertTracker::from_json(&raw).expect("valid snapshot");
        let edited_dir = PriceAlert {
            direction: AlertDirection::Below,
            ..base.clone()
        };
        assert_eq!(t_dir.evaluate(&[edited_dir], |_, _| Some(2_900.0)).len(), 1);
        assert!(t_dir.take_changed());

        // Edited symbol -> fires as new rule.
        let mut t_sym = PriceAlertTracker::from_json(&raw).expect("valid snapshot");
        let edited_sym = PriceAlert {
            symbol: "SOL".to_owned(),
            ..base.clone()
        };
        assert_eq!(t_sym.evaluate(&[edited_sym], |_, _| Some(3_100.0)).len(), 1);
        assert!(t_sym.take_changed());

        // Removed then re-added -> loses state on removal and fires when added back.
        let mut t_remove = PriceAlertTracker::from_json(&raw).expect("valid snapshot");
        assert_eq!(
            t_remove.evaluate(&[], |_, _| Some(3_100.0)),
            Vec::<&PriceAlert>::new()
        );
        assert!(t_remove.take_changed());
        assert_eq!(t_remove.evaluate(&[base], |_, _| Some(3_100.0)).len(), 1);
        assert!(t_remove.take_changed());
    }

    #[test]
    fn take_changed_tracks_only_triggered_set_transitions() {
        let alert = PriceAlert {
            market: AlertMarket::Crypto,
            symbol: "BTC".to_owned(),
            direction: AlertDirection::Above,
            price: 100.0,
        };
        let alerts = [alert.clone()];
        let mut tracker = PriceAlertTracker::default();
        assert!(!tracker.take_changed());

        // Clearing an already empty tracker is not a change.
        tracker.clear();
        assert!(!tracker.take_changed());

        // Ordinary non-crossing quote is not a change.
        assert_eq!(
            tracker.evaluate(&alerts, |_, _| Some(90.0)),
            Vec::<&PriceAlert>::new()
        );
        assert!(!tracker.take_changed());

        // Firing is a change.
        assert_eq!(tracker.evaluate(&alerts, |_, _| Some(100.0)).len(), 1);
        assert!(tracker.take_changed());
        assert!(!tracker.take_changed());

        // Staying breached is not a change.
        assert_eq!(
            tracker.evaluate(&alerts, |_, _| Some(105.0)),
            Vec::<&PriceAlert>::new()
        );
        assert!(!tracker.take_changed());

        // Clearing a non-empty tracker is a change.
        tracker.clear();
        assert!(tracker.take_changed());
        assert!(!tracker.take_changed());

        // Clearing again is not a change.
        tracker.clear();
        assert!(!tracker.take_changed());
    }

    #[test]
    fn from_json_normalizes_symbol_and_enforces_entry_limit() {
        let raw = r#"{"version":1,"triggered":[{"market":"crypto","symbol":" btc / usdt ","direction":"above","price":"50000"}]}"#;
        let mut tracker = PriceAlertTracker::from_json(raw).expect("normalized symbol accepted");
        assert!(!tracker.take_changed());
        let alert = PriceAlert {
            market: AlertMarket::Crypto,
            symbol: "BTCUSDT".to_owned(),
            direction: AlertDirection::Above,
            price: 50_000.0,
        };
        assert_eq!(
            tracker.evaluate(&[alert], |_, _| Some(51_000.0)),
            Vec::<&PriceAlert>::new()
        );

        // Exactly PRICE_ALERTS_MAX entries is accepted.
        let make_entries = |count: usize| -> String {
            let items: Vec<Value> = (1..=count)
                .map(|i| {
                    json!({
                        "market": "stock",
                        "symbol": format!("S{i}"),
                        "direction": "above",
                        "price": format!("{i}"),
                    })
                })
                .collect();
            json!({"version": 1, "triggered": items}).to_string()
        };
        let at_limit = make_entries(DockSettings::PRICE_ALERTS_MAX);
        assert!(PriceAlertTracker::from_json(&at_limit).is_some());

        // One over PRICE_ALERTS_MAX is rejected.
        let over_limit = make_entries(DockSettings::PRICE_ALERTS_MAX + 1);
        assert!(PriceAlertTracker::from_json(&over_limit).is_none());
    }

    #[test]
    fn from_json_rejects_invalid_and_oversized_inputs() {
        let overlong_symbol = format!(
            r#"{{"version":1,"triggered":[{{"market":"crypto","symbol":"{}","direction":"above","price":"100"}}]}}"#,
            "A".repeat(MAX_SYMBOL_LEN + 1)
        );
        let bad_inputs = [
            "",
            "not json",
            "{}",
            r#"{"version":2,"triggered":[]}"#,
            r#"{"version":"1","triggered":[]}"#,
            r#"{"version":1,"triggered":"nope"}"#,
            r#"{"version":1,"triggered":[{"market":"forex","symbol":"EUR","direction":"above","price":"1.1"}]}"#,
            r#"{"version":1,"triggered":[{"market":"crypto","symbol":"BTC","direction":"equal","price":"100"}]}"#,
            r#"{"version":1,"triggered":[{"market":"crypto","symbol":"","direction":"above","price":"100"}]}"#,
            r#"{"version":1,"triggered":[{"market":"crypto","symbol":" / ","direction":"above","price":"100"}]}"#,
            r#"{"version":1,"triggered":[{"market":"crypto","symbol":"BTC","direction":"above","price":100}]}"#,
            r#"{"version":1,"triggered":[{"market":"crypto","symbol":"BTC","direction":"above","price":"NaN"}]}"#,
            r#"{"version":1,"triggered":[{"market":"crypto","symbol":"BTC","direction":"above","price":"inf"}]}"#,
            r#"{"version":1,"triggered":[{"market":"crypto","symbol":"BTC","direction":"above","price":"-inf"}]}"#,
            r#"{"version":1,"triggered":[{"market":"crypto","symbol":"BTC","direction":"above","price":"0"}]}"#,
            r#"{"version":1,"triggered":[{"market":"crypto","symbol":"BTC","direction":"above","price":"-0.0"}]}"#,
            r#"{"version":1,"triggered":[{"market":"crypto","symbol":"BTC","direction":"above","price":"-5"}]}"#,
            r#"{"version":1,"triggered":[{"market":"crypto","symbol":"BTC","direction":"above","price":"abc"}]}"#,
            r#"{"version":1,"triggered":[{"market":"crypto","symbol":"BTC","direction":"above"}]}"#,
            overlong_symbol.as_str(),
        ];
        for bad in bad_inputs {
            assert!(PriceAlertTracker::from_json(bad).is_none(), "{bad}");
        }

        let huge = " ".repeat(MAX_JSON_BYTES + 1);
        assert!(PriceAlertTracker::from_json(&huge).is_none());
    }
}
