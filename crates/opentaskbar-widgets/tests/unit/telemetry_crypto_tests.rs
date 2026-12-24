use super::crypto::{
    CryptoAssetSnapshot, CryptoAssetStatus, CryptoCache, CryptoFetchOutcome, CryptoMarketSnapshot,
    CryptoRefreshRequest, CryptoStatus, parse_kraken_ohlc, refresh_crypto_with,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

fn request<'a>(watchlist: &'a [String], quote: &'a str, force: bool) -> CryptoRefreshRequest<'a> {
    CryptoRefreshRequest {
        watchlist,
        quote,
        refresh_minutes: 5,
        period_hours: 24,
        force,
    }
}

fn ohlc_response(now: u64, interval_seconds: u64, closed_count: usize) -> String {
    let mut rows = Vec::with_capacity(closed_count + 2);
    for index in 0..closed_count {
        let opened_at = now.saturating_sub((closed_count - index) as u64 * interval_seconds);
        let close = 100.0 + index as f64;
        rows.push(serde_json::json!([
            opened_at,
            "100.0",
            "101.0",
            "99.0",
            format!("{close:.2}"),
            "100.0",
            "1.0",
            10
        ]));
    }
    rows.push(serde_json::json!([
        now, "9000.0", "9001.0", "8999.0", "9000.0", "9000.0", "1.0", 0
    ]));
    serde_json::json!({
        "error": [],
        "result": {"BTC/USD": rows, "last": now}
    })
    .to_string()
}

fn snapshot(closed_at: u64) -> CryptoMarketSnapshot {
    CryptoMarketSnapshot {
        watchlist: vec!["BTC".to_owned(), "ETH".to_owned()],
        quote: "USD".to_owned(),
        period_hours: 24,
        retrieved_at_unix_ms: 1,
        assets: ["BTC", "ETH"]
            .map(|symbol| CryptoAssetSnapshot {
                symbol: symbol.to_owned(),
                pair: format!("{symbol}/USD"),
                status: CryptoAssetStatus::Available,
                close_price: Some(100.0),
                high_price: Some(102.0),
                low_price: Some(98.0),
                change_percent: Some(-1.24),
                day_change_percent: Some(-1.24),
                history: vec![99.0, 100.0],
                last_closed_at_unix: Some(closed_at),
            })
            .to_vec(),
    }
}

#[test]
fn kraken_ohlc_uses_the_last_completed_candle_and_requested_period() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time should follow the Unix epoch")
        .as_secs();
    let body = ohlc_response(now, 60 * 60, 25);
    let (asset, candles) = parse_kraken_ohlc(&body, "BTC", "USD", 60, 24)
        .expect("valid Kraken OHLC response should parse");

    assert_eq!(asset.status, CryptoAssetStatus::Available);
    assert_eq!(asset.close_price, Some(124.0));
    assert!((asset.change_percent.expect("a 24-hour comparison exists") - 24.0).abs() < 0.001);
    assert_eq!(asset.change_percent, asset.day_change_percent);
    assert_eq!(asset.history.len(), 24);
    assert_eq!(asset.history.first(), Some(&101.0));
    assert_eq!(asset.history.last(), Some(&124.0));
    assert_eq!(candles.last().map(|candle| candle.close), Some(124.0));
    assert_eq!(asset.last_closed_at_unix, Some(now));
}

#[test]
fn rolling_day_is_independent_of_the_selected_week() {
    let body = ohlc_response(1_800_000_000, 4 * 3600, 43);
    let (asset, _) = parse_kraken_ohlc(&body, "BTC", "USD", 240, 42).expect("valid weekly history");
    let day = asset.day_change_percent.expect("six four-hour intervals");
    assert!((day - (142.0 / 136.0 - 1.0) * 100.0).abs() < 0.001);
    assert_ne!(asset.day_change_percent, asset.change_percent);
}

#[test]
fn kraken_ohlc_rejects_bad_schema_rows_prices_and_api_errors() {
    let valid = ohlc_response(1_800_000_000, 60, 3);
    assert!(parse_kraken_ohlc("{}", "BTC", "USD", 1, 60).is_err());
    assert!(parse_kraken_ohlc(&" ".repeat(1_048_577), "BTC", "USD", 1, 60).is_err());

    let invalid_price = valid.replace("102.00", "0");
    assert!(parse_kraken_ohlc(&invalid_price, "BTC", "USD", 1, 60).is_err());

    let api_error = serde_json::json!({
        "error": ["EGeneral:Rate limit exceeded"],
        "result": {}
    })
    .to_string();
    assert!(parse_kraken_ohlc(&api_error, "BTC", "USD", 1, 60).is_err());

    let unknown_pair = serde_json::json!({
        "error": ["EQuery:Unknown asset pair"],
        "result": {}
    })
    .to_string();
    assert_eq!(
        parse_kraken_ohlc(&unknown_pair, "BTC", "USD", 1, 60)
            .expect("unknown spot pair is an unavailable state")
            .0
            .status,
        CryptoAssetStatus::Unavailable
    );
}

#[test]
fn crypto_refresh_publishes_one_snapshot_and_keeps_old_data_stale_after_failure() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time should follow the Unix epoch")
        .as_secs();
    let cache = Arc::new(Mutex::new(CryptoCache::default()));
    let watchlist = vec!["btc".to_owned(), "eth".to_owned()];
    let normalized_watchlist = vec!["BTC".to_owned(), "ETH".to_owned()];
    refresh_crypto_with(
        &cache,
        request(&watchlist, "usd", false),
        move |symbols, quote, period| {
            assert_eq!(symbols, ["BTC", "ETH"]);
            assert_eq!(quote, "USD");
            assert_eq!(period, 24);
            Ok(CryptoFetchOutcome::Available(snapshot(now)))
        },
        |_, work| {
            work();
            Ok(())
        },
    );
    assert_eq!(
        cache
            .lock()
            .expect("crypto cache lock should succeed")
            .status,
        CryptoStatus::Available
    );

    let old_snapshot = snapshot(now.saturating_sub(3 * 60 * 60));
    let failed_requests = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&failed_requests);
    refresh_crypto_with(
        &cache,
        request(&normalized_watchlist, "USD", true),
        move |_, _, _| {
            count.fetch_add(1, Ordering::Relaxed);
            Ok(CryptoFetchOutcome::Available(old_snapshot))
        },
        |_, work| {
            work();
            Ok(())
        },
    );
    assert_eq!(
        cache
            .lock()
            .expect("crypto cache lock should succeed")
            .status,
        CryptoStatus::Stale
    );

    let count = Arc::clone(&failed_requests);
    refresh_crypto_with(
        &cache,
        request(&normalized_watchlist, "USD", true),
        move |_, _, _| {
            count.fetch_add(1, Ordering::Relaxed);
            Err("Kraken request failed".to_owned())
        },
        |_, work| {
            work();
            Ok(())
        },
    );
    assert_eq!(
        cache
            .lock()
            .expect("crypto cache lock should succeed")
            .status,
        CryptoStatus::Stale
    );
    assert_eq!(failed_requests.load(Ordering::Relaxed), 2);
}

#[test]
fn invalid_crypto_settings_clear_the_cache_without_starting_a_request() {
    let cache = Arc::new(Mutex::new(CryptoCache::default()));
    let watchlist = vec!["NOT-A-COIN".to_owned()];
    let requests = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&requests);
    refresh_crypto_with(
        &cache,
        request(&watchlist, "USD", false),
        move |_, _, _| {
            count.fetch_add(1, Ordering::Relaxed);
            Err("invalid settings should not fetch".to_owned())
        },
        |_, work| {
            work();
            Ok(())
        },
    );
    assert_eq!(requests.load(Ordering::Relaxed), 0);
    assert_eq!(
        cache
            .lock()
            .expect("crypto cache lock should succeed")
            .status,
        CryptoStatus::Unavailable
    );
}

#[test]
fn failure_without_any_usable_snapshot_stays_failed() {
    let cache = Arc::new(Mutex::new(CryptoCache::default()));
    let watchlist = vec!["BTC".to_owned(), "ETH".to_owned()];
    let unavailable = CryptoMarketSnapshot {
        watchlist: watchlist.clone(),
        quote: "USD".to_owned(),
        period_hours: 24,
        retrieved_at_unix_ms: 1,
        assets: ["BTC", "ETH"]
            .map(|symbol| CryptoAssetSnapshot {
                symbol: symbol.to_owned(),
                pair: format!("{symbol}/USD"),
                status: CryptoAssetStatus::Unavailable,
                close_price: None,
                high_price: None,
                low_price: None,
                change_percent: None,
                day_change_percent: None,
                history: Vec::new(),
                last_closed_at_unix: None,
            })
            .to_vec(),
    };
    refresh_crypto_with(
        &cache,
        request(&watchlist, "USD", true),
        move |_, _, _| Ok(CryptoFetchOutcome::Available(unavailable)),
        |_, work| {
            work();
            Ok(())
        },
    );
    assert_eq!(
        cache
            .lock()
            .expect("crypto cache lock should succeed")
            .status,
        CryptoStatus::Unavailable
    );

    refresh_crypto_with(
        &cache,
        request(&watchlist, "USD", true),
        |_, _, _| Err("Kraken request failed".to_owned()),
        |_, work| {
            work();
            Ok(())
        },
    );
    assert_eq!(
        cache
            .lock()
            .expect("crypto cache lock should succeed")
            .status,
        CryptoStatus::Failed
    );
}
