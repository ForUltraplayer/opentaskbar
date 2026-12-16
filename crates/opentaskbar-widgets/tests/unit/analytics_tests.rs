use super::*;

#[test]
fn plausible_aggregate_fixture_parses_visitors_pageviews_and_trends() {
    let fixture = r#"{
        "results": {
            "visitors": { "value": 8240, "change": 16 },
            "pageviews": { "value": 19420, "change": -4 }
        }
    }"#;
    let parsed = parse_plausible_aggregate(fixture).expect("valid plausible fixture");
    assert_eq!(parsed.primary_count, 8240);
    assert_eq!(parsed.secondary_count, Some(19420));
    assert_eq!(parsed.trend_pct, Some(16.0));
    assert_eq!(parsed.secondary_trend_pct, Some(-4.0));
    assert_eq!(parsed.daily, Vec::new());
}

#[test]
fn plausible_aggregate_handles_null_change_valid_zero_and_malformed_json() {
    let zero_fixture = r#"{
        "results": {
            "visitors": { "value": 0, "change": null },
            "pageviews": { "value": 0, "change": null }
        }
    }"#;
    let parsed = parse_plausible_aggregate(zero_fixture).expect("valid zero fixture");
    assert_eq!(parsed.primary_count, 0);
    assert_eq!(parsed.secondary_count, Some(0));
    assert_eq!(parsed.trend_pct, None);
    assert_eq!(parsed.secondary_trend_pct, None);

    assert_eq!(
        parse_plausible_aggregate("{not json"),
        Err(AnalyticsError::InvalidResponse)
    );
    assert_eq!(
        parse_plausible_aggregate(r#"{"results": {}}"#),
        Err(AnalyticsError::InvalidResponse)
    );
}

#[test]
fn datafast_overview_parses_standard_and_flexible_fields() {
    let fixture = r#"{
        "visitors": 4012,
        "change_pct": 32.4,
        "daily": [
            { "date": "2026-12-01", "visitors": 280 },
            { "date": "2026-12-02", "visitors": 310 },
            { "date": "2026-12-03", "visitors": 395 }
        ]
    }"#;
    let parsed = parse_datafast_overview(fixture).expect("valid datafast fixture");
    assert_eq!(parsed.primary_count, 4012);
    assert_eq!(parsed.trend_pct, Some(32.4));
    assert_eq!(parsed.daily.len(), 3);
    assert_eq!(
        parsed.daily[0],
        AnalyticsDailyPoint {
            date: "12-01".to_owned(),
            count: 280
        }
    );

    // Wrapped payload with `trend_pct` alias and derived visitor sum from daily series.
    let wrapped = r#"{
        "data": {
            "trend_pct": -12.5,
            "timeseries": [
                { "day": "2026-11-28T00:00:00Z", "count": 100 },
                { "day": "2026-11-29T00:00:00Z", "count": 80 }
            ]
        }
    }"#;
    let parsed_wrapped = parse_datafast_overview(wrapped).expect("wrapped datafast fixture");
    assert_eq!(parsed_wrapped.primary_count, 180);
    assert_eq!(parsed_wrapped.trend_pct, Some(-12.5));
    assert_eq!(parsed_wrapped.daily.len(), 2);

    // Missing explicit trend falls back to comparing recent half vs earlier half of daily series.
    let derived = r#"{
        "totalVisitors": 300,
        "daily": [
            { "date": "2026-12-01", "visitors": 50 },
            { "date": "2026-12-02", "visitors": 50 },
            { "date": "2026-12-03", "visitors": 100 },
            { "date": "2026-12-04", "visitors": 100 }
        ]
    }"#;
    let parsed_derived = parse_datafast_overview(derived).expect("derived trend fixture");
    assert_eq!(parsed_derived.primary_count, 300);
    assert_eq!(parsed_derived.trend_pct, Some(100.0));

    assert_eq!(
        parse_datafast_overview(r#"{"unrelated": true}"#),
        Err(AnalyticsError::InvalidResponse)
    );
}

#[test]
fn dub_timeseries_parses_array_wrapped_and_empty_responses() {
    let fixture = r#"[
        { "start": "2026-11-30T00:00:00.000Z", "clicks": 500 },
        { "start": "2026-12-01T00:00:00.000Z", "clicks": 500 },
        { "start": "2026-12-02T00:00:00.000Z", "clicks": 500 },
        { "start": "2026-12-03T00:00:00.000Z", "clicks": 520 },
        { "start": "2026-12-04T00:00:00.000Z", "clicks": 540 },
        { "start": "2026-12-05T00:00:00.000Z", "clicks": 600 },
        { "start": "2026-12-06T00:00:00.000Z", "clicks": 740 }
    ]"#;
    let parsed = parse_dub_timeseries(fixture).expect("valid dub timeseries");
    assert_eq!(parsed.primary_count, 3900);
    assert_eq!(parsed.daily.len(), 7);
    assert_eq!(parsed.daily[0].date, "11-30");
    assert_eq!(parsed.daily[6].date, "12-06");
    // Earlier 3 days sum = 1500, recent 3 days sum = 1880 -> +25.33%
    let trend = parsed.trend_pct.expect("computed series trend");
    assert!((trend - 25.333_333_333_333_336).abs() < 0.01);

    // Empty array represents valid zero clicks.
    let empty = parse_dub_timeseries("[]").expect("empty dub array");
    assert_eq!(empty.primary_count, 0);
    assert_eq!(empty.daily, Vec::new());
    assert_eq!(empty.trend_pct, None);

    // Wrapped response with explicit trend percentage.
    let wrapped = r#"{
        "change_pct": 9.2,
        "data": [
            { "start": "2026-12-05T00:00:00Z", "clicks": 1900 },
            { "start": "2026-12-06T00:00:00Z", "clicks": 2000 }
        ]
    }"#;
    let parsed_wrapped = parse_dub_timeseries(wrapped).expect("wrapped dub response");
    assert_eq!(parsed_wrapped.primary_count, 3900);
    assert_eq!(parsed_wrapped.trend_pct, Some(9.2));

    // Malformed non-empty array with missing click fields is rejected.
    assert_eq!(
        parse_dub_timeseries(r#"[{"start": "2026-12-06"}]"#),
        Err(AnalyticsError::InvalidResponse)
    );
}

#[test]
fn formatting_helpers_cover_counts_and_trend_percentages() {
    assert_eq!(format_compact_count(0), "0");
    assert_eq!(format_compact_count(842), "842");
    assert_eq!(format_compact_count(3_910), "3.9K");
    assert_eq!(format_compact_count(4_000), "4.0K");
    assert_eq!(format_compact_count(8_240), "8.2K");
    assert_eq!(format_compact_count(125_400), "125K");
    assert_eq!(format_compact_count(1_450_000), "1.5M");
    assert_eq!(format_compact_count(120_000_000), "120M");

    assert_eq!(format_exact_count(0), "0");
    assert_eq!(format_exact_count(999), "999");
    assert_eq!(format_exact_count(8_240), "8,240");
    assert_eq!(format_exact_count(1_234_567), "1,234,567");

    assert_eq!(format_trend_pct(16.0).as_deref(), Some("+16%"));
    assert_eq!(format_trend_pct(9.4).as_deref(), Some("+9%"));
    assert_eq!(format_trend_pct(-8.6).as_deref(), Some("-9%"));
    assert_eq!(format_trend_pct(0.0).as_deref(), Some("0%"));
    assert_eq!(format_trend_pct(-0.2).as_deref(), Some("0%"));
    assert_eq!(format_trend_pct(f64::NAN), None);
    assert_eq!(format_trend_pct(f64::INFINITY), None);

    assert_eq!(trend_is_positive(Some(16.0)), Some(true));
    assert_eq!(trend_is_positive(Some(-5.0)), Some(false));
    assert_eq!(trend_is_positive(Some(0.0)), None);
    assert_eq!(trend_is_positive(Some(f64::NAN)), None);
    assert_eq!(trend_is_positive(None), None);
}

#[test]
fn http_classification_handles_401_403_429_and_retry_after_bounds() {
    assert_eq!(
        classify_http_response(401, None, "", parse_plausible_aggregate),
        Err(AnalyticsError::Unauthorized)
    );
    assert_eq!(
        classify_http_response(403, None, "", parse_datafast_overview),
        Err(AnalyticsError::Unauthorized)
    );
    assert_eq!(
        classify_http_response(429, Some(90), "", parse_dub_timeseries),
        Err(AnalyticsError::RateLimited {
            retry_after_secs: 90
        })
    );
    // Missing Retry-After uses default backoff; very small/large values are clamped.
    assert_eq!(
        classify_http_response(429, None, "", parse_dub_timeseries),
        Err(AnalyticsError::RateLimited {
            retry_after_secs: ANALYTICS_DEFAULT_RATE_LIMIT_SECS
        })
    );
    assert_eq!(
        classify_http_response(429, Some(5), "", parse_dub_timeseries),
        Err(AnalyticsError::RateLimited {
            retry_after_secs: 30
        })
    );
    assert_eq!(
        classify_http_response(429, Some(99_999), "", parse_dub_timeseries),
        Err(AnalyticsError::RateLimited {
            retry_after_secs: 3600
        })
    );
    assert_eq!(
        classify_http_response(503, None, "", parse_plausible_aggregate),
        Err(AnalyticsError::Network)
    );
    assert_eq!(
        analytics_retry_delay(AnalyticsError::RateLimited {
            retry_after_secs: 180
        }),
        Duration::from_mins(3)
    );
    assert_eq!(
        AnalyticsError::Unauthorized.status_key(),
        "AnalyticsStatusUnauthorized"
    );
    assert_eq!(
        AnalyticsError::RateLimited {
            retry_after_secs: 60
        }
        .status_key(),
        "AnalyticsStatusRateLimited"
    );
}

#[test]
fn endpoints_secret_keys_and_aliases_match_contract() {
    assert_eq!(
        analytics_secret_key_for_provider("dev_plausible"),
        Some("analytics_plausible_api_key")
    );
    assert_eq!(
        analytics_secret_key_for_provider("DevDataFast"),
        Some("analytics_datafast_api_key")
    );
    assert_eq!(
        analytics_secret_key_for_provider("dub"),
        Some("analytics_dub_api_key")
    );
    assert_eq!(analytics_secret_key_for_provider("unknown"), None);

    // Plausible requires a valid site_id.
    assert!(analytics_endpoint("dev_plausible", "").is_none());
    let (host, path, _) =
        analytics_endpoint("dev_plausible", "https://Example.COM/").expect("plausible endpoint");
    assert_eq!(host, "plausible.io");
    assert_eq!(
        path,
        "/api/v1/stats/aggregate?site_id=example.com&period=7d&compare=previous_period&metrics=visitors,pageviews"
    );

    let (df_host, df_path, _) = analytics_endpoint("dev_datafast", "").expect("datafast endpoint");
    assert_eq!(df_host, "datafa.st");
    assert_eq!(df_path, "/api/v1/analytics/overview?period=14d");

    let (dub_host, dub_path, _) = analytics_endpoint("dev_dub", "").expect("dub endpoint");
    assert_eq!(dub_host, "api.dub.co");
    assert_eq!(dub_path, "/analytics?interval=7d&groupBy=timeseries");
}

#[test]
fn snapshot_activity_distinguishes_live_idle_and_empty_caches() {
    // Nothing fetched yet: no data means the calm (idle) header.
    assert!(!analytics_snapshot_is_active(&AnalyticsSnapshot::default()));

    // Valid zero readings stay idle instead of being mistaken for missing data.
    assert_eq!(
        parse_traffic_sources(
            r#"{"results":[{"source":"Direct","visitors":48},{"source":"","visitors":3},{"visitors":2}]}"#
        ),
        vec![("Direct".to_owned(), 48)]
    );
    assert_eq!(
        parse_period_timeseries(r#"{"results":[{"date":"2026-12-09","visitors":296}]}"#),
        vec![AnalyticsDailyPoint {
            date: "12-09".to_owned(),
            count: 296
        }]
    );
    assert_eq!(parse_traffic_sources("not json"), Vec::new());
    let zero = AnalyticsSnapshot {
        primary_count: Some(0),
        daily: vec![AnalyticsDailyPoint {
            date: "12-05".to_owned(),
            count: 0,
        }],
        ..Default::default()
    };
    assert!(!analytics_snapshot_is_active(&zero));

    // Any cached visits or clicks light the header.
    assert!(analytics_snapshot_is_active(&AnalyticsSnapshot {
        primary_count: Some(1),
        ..Default::default()
    }));
    assert!(analytics_snapshot_is_active(&AnalyticsSnapshot {
        primary_count: Some(0),
        daily: vec![AnalyticsDailyPoint {
            date: "12-06".to_owned(),
            count: 7,
        }],
        ..Default::default()
    }));

    // A failed refresh keeps the lit state of the last good snapshot.
    assert!(analytics_snapshot_is_active(&AnalyticsSnapshot {
        primary_count: Some(42),
        error: Some(AnalyticsError::Network),
        ..Default::default()
    }));
}
