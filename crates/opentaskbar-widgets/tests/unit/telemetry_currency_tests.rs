use super::currency::{
    CurrencyCache, CurrencyFetchOutcome, CurrencyPairCaches, CurrencyStatus, EcbRatesMemo,
    build_currency_snapshot, normalize_currency_pair, parse_ecb_rates_csv, refresh_currency_with,
    shared_currency_snapshot,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const ECB_CSV: &str = concat!(
    "KEY,FREQ,CURRENCY,CURRENCY_DENOM,EXR_TYPE,EXR_SUFFIX,TIME_PERIOD,OBS_VALUE\n",
    "EXR.D.USD.EUR.SP00.A,D,USD,EUR,SP00,A,2026-06-01,1.1\n",
    "EXR.D.USD.EUR.SP00.A,D,USD,EUR,SP00,A,2026-06-03,1.2\n",
    "EXR.D.TRY.EUR.SP00.A,D,TRY,EUR,SP00,A,2026-06-01,44\n",
    "EXR.D.TRY.EUR.SP00.A,D,TRY,EUR,SP00,A,2026-06-02,45\n",
    "EXR.D.TRY.EUR.SP00.A,D,TRY,EUR,SP00,A,2026-06-03,51.6\n",
    "EXR.D.GBP.EUR.SP00.A,D,GBP,EUR,SP00,A,2026-06-01,1.4\n",
    "EXR.D.GBP.EUR.SP00.A,D,GBP,EUR,SP00,A,2026-06-03,1.5\n",
);

#[test]
fn ecb_csv_builds_cross_rates_from_the_same_published_date_and_keeps_gaps() {
    let rates = parse_ecb_rates_csv(ECB_CSV).expect("valid ECB CSV should parse");
    let quote = build_currency_snapshot(&rates, "USD", "TRY")
        .expect("USD/TRY should have common observations");

    assert_eq!(quote.published_on, "2026-06-03");
    assert_eq!(quote.latest_reference_date, "2026-06-03");
    assert!((quote.rate - 43.0).abs() < 0.000_001);
    assert!((quote.change_percent.expect("a previous common date exists") - 7.5).abs() < 0.000_001);
    assert_eq!(
        quote
            .history
            .iter()
            .map(|point| point.value.is_some())
            .collect::<Vec<_>>(),
        [true, false, true]
    );
    assert_eq!(
        quote.history[1].date, "2026-06-02",
        "a missing base observation remains a visible gap"
    );
    assert!((quote.eur_to_quote.expect("TRY/EUR exists") - 51.6).abs() < 0.000_001);
    assert!((quote.gbp_to_quote.expect("GBP/TRY shares the quote date") - 34.4).abs() < 0.000_001);
}

#[test]
fn ecb_snapshot_supports_euro_as_the_unit_base_and_quote() {
    let rates = parse_ecb_rates_csv(ECB_CSV).expect("valid ECB CSV should parse");
    let euro_to_try = build_currency_snapshot(&rates, "EUR", "TRY")
        .expect("EUR/TRY should use the ECB TRY series");
    let try_to_euro = build_currency_snapshot(&rates, "TRY", "EUR")
        .expect("TRY/EUR should invert the ECB TRY series");

    assert!((euro_to_try.rate - 51.6).abs() < 0.000_001);
    assert!((try_to_euro.rate - (1.0 / 51.6)).abs() < 0.000_001);
}

#[test]
fn ecb_parser_rejects_invalid_rows_and_currency_pairs() {
    assert!(parse_ecb_rates_csv(&ECB_CSV.replace("2026-06-03", "2026-99-03")).is_err());
    assert!(parse_ecb_rates_csv(&ECB_CSV.replace("1.2", "1e999")).is_err());
    assert!(
        parse_ecb_rates_csv(&format!(
            "{ECB_CSV}{}",
            "EXR.D.USD.EUR.SP00.A,D,USD,EUR,SP00,A,2026-06-03,1.2\n"
        ))
        .is_err()
    );
    assert_eq!(
        normalize_currency_pair(" usd ", "try"),
        Some(("USD".to_owned(), "TRY".to_owned()))
    );
    assert_eq!(normalize_currency_pair("USD", "USD"), None);
    assert_eq!(normalize_currency_pair("US", "TRY"), None);
    assert_eq!(normalize_currency_pair("123", "TRY"), None);
}

#[test]
fn ecb_snapshot_rejects_non_finite_derived_exchange_rates() {
    for (base_rate, quote_rate) in [("1e-308", "1e308"), ("1e308", "1e-308")] {
        let csv = format!(
            "KEY,FREQ,CURRENCY,CURRENCY_DENOM,EXR_TYPE,EXR_SUFFIX,TIME_PERIOD,OBS_VALUE\n\
             EXR.D.USD.EUR.SP00.A,D,USD,EUR,SP00,A,2026-06-03,{base_rate}\n\
             EXR.D.TRY.EUR.SP00.A,D,TRY,EUR,SP00,A,2026-06-03,{quote_rate}\n"
        );
        let rates = parse_ecb_rates_csv(&csv).expect("finite ECB inputs should parse");
        assert_eq!(build_currency_snapshot(&rates, "USD", "TRY"), None);
    }
}

#[test]
fn successful_but_missing_rate_data_is_unavailable() {
    let cache = Arc::new(Mutex::new(CurrencyCache::default()));
    refresh_currency_with(
        &cache,
        "USD",
        "TRY",
        30,
        false,
        |_, _| Ok(CurrencyFetchOutcome::Unavailable),
        |_, work| {
            work();
            Ok(())
        },
    );

    let guard = cache.lock().expect("currency cache lock should succeed");
    assert_eq!(guard.status, CurrencyStatus::Unavailable);
    assert!(guard.snapshot.is_none());
    assert!(!guard.loading);
    drop(guard);
}

#[test]
fn failed_requests_keep_old_data_stale_and_apply_retry_backoff() {
    let rates = parse_ecb_rates_csv(ECB_CSV).expect("valid ECB CSV should parse");
    let mut snapshot = build_currency_snapshot(&rates, "USD", "TRY")
        .expect("USD/TRY should have common observations");
    snapshot.latest_reference_date = "2026-06-04".to_owned();
    let cache = Arc::new(Mutex::new(CurrencyCache::default()));
    refresh_currency_with(
        &cache,
        "USD",
        "TRY",
        30,
        false,
        move |_, _| Ok(CurrencyFetchOutcome::Available(snapshot)),
        |_, work| {
            work();
            Ok(())
        },
    );
    assert_eq!(
        cache
            .lock()
            .expect("currency cache lock should succeed")
            .status,
        CurrencyStatus::Stale
    );

    let requests = Arc::new(AtomicUsize::new(0));
    let first_requests = Arc::clone(&requests);
    refresh_currency_with(
        &cache,
        "USD",
        "TRY",
        30,
        true,
        move |_, _| {
            first_requests.fetch_add(1, Ordering::Relaxed);
            Err("request failed".to_owned())
        },
        |_, work| {
            work();
            Ok(())
        },
    );
    let guard = cache.lock().expect("currency cache lock should succeed");
    assert_eq!(guard.status, CurrencyStatus::Stale);
    assert!(guard.snapshot.is_some());
    drop(guard);

    let second_requests = Arc::clone(&requests);
    refresh_currency_with(
        &cache,
        "USD",
        "TRY",
        30,
        false,
        move |_, _| {
            second_requests.fetch_add(1, Ordering::Relaxed);
            Err("retry should be delayed".to_owned())
        },
        |_, work| {
            work();
            Ok(())
        },
    );
    assert_eq!(requests.load(Ordering::Relaxed), 1);
}

#[test]
fn several_pairs_share_one_ecb_download_within_the_window() {
    let memo = EcbRatesMemo::new();
    let downloads = AtomicUsize::new(0);
    let fetch = || {
        downloads.fetch_add(1, Ordering::Relaxed);
        parse_ecb_rates_csv(ECB_CSV)
    };
    let now = std::time::Instant::now();
    let usd_try = shared_currency_snapshot(&memo, now, "USD", "TRY", fetch)
        .expect("USD/TRY from the shared rates");
    let eur_try = shared_currency_snapshot(
        &memo,
        now + std::time::Duration::from_secs(5),
        "EUR",
        "TRY",
        || {
            downloads.fetch_add(1, Ordering::Relaxed);
            parse_ecb_rates_csv(ECB_CSV)
        },
    )
    .expect("EUR/TRY from the shared rates");
    assert_eq!(
        downloads.load(Ordering::Relaxed),
        1,
        "one request for two pairs"
    );
    let rate = |outcome: CurrencyFetchOutcome| match outcome {
        CurrencyFetchOutcome::Available(snapshot) => (snapshot.base, snapshot.quote, snapshot.rate),
        CurrencyFetchOutcome::Unavailable => panic!("pair should be available"),
    };
    let (base, quote, usd_rate) = rate(usd_try);
    assert_eq!((base.as_str(), quote.as_str()), ("USD", "TRY"));
    assert!((usd_rate - 43.0).abs() < 0.000_001);
    let (base, quote, eur_rate) = rate(eur_try);
    assert_eq!((base.as_str(), quote.as_str()), ("EUR", "TRY"));
    assert!((eur_rate - 51.6).abs() < 0.000_001);

    // After the window a new download happens; failures are not memoized.
    let later = now + std::time::Duration::from_secs(120);
    assert!(
        shared_currency_snapshot(&memo, later, "USD", "TRY", || Err("offline".to_owned())).is_err()
    );
    shared_currency_snapshot(&memo, later, "USD", "TRY", || {
        downloads.fetch_add(1, Ordering::Relaxed);
        parse_ecb_rates_csv(ECB_CSV)
    })
    .expect("retry after a failure fetches again");
    assert_eq!(downloads.load(Ordering::Relaxed), 2);
}

#[test]
fn pair_caches_keep_independent_state_per_instance() {
    let mut caches = CurrencyPairCaches::default();
    let eur = caches.cache_for("currency:EUR-TRY");
    let gbp = caches.cache_for("currency:GBP-TRY");
    assert!(Arc::ptr_eq(&eur, &caches.cache_for("CURRENCY:eur-try")));
    assert_eq!(caches.len(), 2);

    let rates = parse_ecb_rates_csv(ECB_CSV).expect("valid ECB CSV should parse");
    let eur_snapshot = build_currency_snapshot(&rates, "EUR", "TRY").expect("EUR/TRY");
    let run_now = |_: String, work: Box<dyn FnOnce() + Send>| {
        work();
        Ok(())
    };
    refresh_currency_with(
        &eur,
        "EUR",
        "TRY",
        30,
        false,
        move |_, _| Ok(CurrencyFetchOutcome::Available(eur_snapshot)),
        run_now,
    );
    refresh_currency_with(
        &gbp,
        "GBP",
        "TRY",
        30,
        false,
        |_, _| Err("request failed".to_owned()),
        run_now,
    );
    let eur_guard = eur.lock().expect("EUR cache");
    let gbp_guard = gbp.lock().expect("GBP cache");
    assert_eq!(eur_guard.status, CurrencyStatus::Available);
    assert_eq!(
        eur_guard.snapshot.as_ref().map(|s| s.quote.as_str()),
        Some("TRY")
    );
    assert_eq!(
        gbp_guard.status,
        CurrencyStatus::Failed,
        "a failing pair stays isolated"
    );
    assert!(gbp_guard.snapshot.is_none());
    drop((eur_guard, gbp_guard));

    caches.retain_ids(&["currency:GBP-TRY".to_owned()]);
    assert!(caches.get("currency:EUR-TRY").is_none());
    assert!(caches.get("currency:gbp-try").is_some());
    caches.retain_ids(&[]);
    assert!(caches.is_empty());
}
