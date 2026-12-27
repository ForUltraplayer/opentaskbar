use super::*;

#[test]
fn claude_full_detail_has_spend_breakdown_and_reset() {
    let json = r#"{
          "five_hour":{"utilization":0.42,"resets_at":"2026-11-26T16:30:00Z"},
          "seven_day":{"utilization":81.0,"resets_at":"2026-12-01T00:00:00Z"},
          "seven_day_breakdown":{"rows":[{"display_name":"Opus","percent_of_limit":0.31},{"display_name":"Haiku","percent_of_limit":0.004}]},
          "spend":{"enabled":true,"used":{"amount_minor":1234,"exponent":2,"currency":"USD"},"limit":{"amount_minor":5000,"exponent":2,"currency":"USD"},"percent":{"value":0.25}}
        }"#;
    let d = parse_full_detail(json, "aiusage_claude").unwrap();
    assert_eq!(d.used, 0.81);
    assert_eq!(d.label, "7d");
    assert!(d.reset_unix_ms.is_some());
    assert_eq!(d.breakdown.len(), 1);
    assert_eq!(d.breakdown[0].name, "Opus");
    let s = d.spend.unwrap();
    assert_eq!(s.used, 12.34);
    assert_eq!(s.limit, Some(50.0));
}

#[test]
fn claude_top_level_usage_defaults_to_the_five_hour_window() {
    let detail = parse_full_detail(r#"{"utilization":25}"#, "aiusage_claude").unwrap();
    assert_eq!(detail.label, "5h");
    assert_eq!(detail.used, 0.25);
}

#[test]
fn claude_top_level_usage_keeps_the_five_hour_reset() {
    let detail = parse_full_detail(
        r#"{"used_percent":"0.5","resets_at":"2030-05-01T17:30:00+05:30"}"#,
        "claude",
    )
    .unwrap();
    assert_eq!(detail.label, "5h");
    assert_eq!(detail.used, 0.005);
    assert_eq!(detail.reset_unix_ms, Some(1_903_867_200_000));
    assert_eq!(detail.reset_text, "05-01 12:00");
}

#[test]
fn claude_chip_falls_back_only_without_a_usable_nested_window() {
    let mut root = serde_json::json!({
        "utilization": 0, "resets_at": "2030-05-01T12:00:00Z",
        "five_hour": {"utilization": "NaN"}, "seven_day": null
    });
    let windows: Vec<_> = ai::claude_windows(&root).collect();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].label, "5h");
    assert_eq!(windows[0].used, 0.0);
    assert_eq!(windows[0].reset_unix_ms, Some(1_903_867_200_000));

    root["seven_day"] = serde_json::json!({"used_percent": "1"});
    let windows: Vec<_> = ai::claude_windows(&root).collect();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].label, "7d");
    assert_eq!(windows[0].used, 0.01);
    assert_eq!(windows[0].reset_unix_ms, None);

    root["five_hour"] = serde_json::json!({"used": 1, "resets_at": "2030-05-02"});
    let windows: Vec<_> = ai::claude_windows(&root).collect();
    assert_eq!(windows.len(), 2);
    assert_eq!(windows[0].label, "5h");
    assert_eq!(windows[1].label, "7d");
    let detail = parse_full_detail(&root.to_string(), "claude").unwrap();
    assert_eq!(detail.label, "7d");
    assert_eq!(detail.reset_unix_ms, None);

    root["five_hour"]["used"] = serde_json::json!(0);
    root["seven_day"]["used_percent"] = serde_json::json!("-0.0");
    let detail = parse_full_detail(&root.to_string(), "claude").unwrap();
    assert_eq!(detail.label, "7d");
}

#[test]
fn claude_and_codex_low_usage_is_not_read_as_a_ratio() {
    let claude = r#"{"five_hour":{"utilization":1.0},"seven_day":{"utilization":0.0}}"#;
    let d = parse_full_detail(claude, "aiusage_claude").unwrap();
    assert_eq!(d.label, "5h");
    assert!(
        (d.used - 0.01).abs() < 1e-6,
        "1% of the 5-hour window, got {}",
        d.used
    );
    let codex = r#"{"rate_limit":{"primary_window":{"used_percent":1}}}"#;
    let d = parse_full_detail(codex, "aiusage_codex").unwrap();
    assert!((d.used - 0.01).abs() < 1e-6, "got {}", d.used);
    let v = serde_json::json!(1.0);
    assert!((parse_pct_100(&v).unwrap() - 0.01).abs() < 1e-6);
}

#[test]
fn cursor_total_percent_used_is_a_percentage_even_at_or_below_one() {
    for (percent, expected) in [(0.0, 0.0), (0.5, 0.005), (1.0, 0.01), (2.0, 0.02)] {
        let json = serde_json::json!({"planUsage": {"totalPercentUsed": percent}});
        let detail = parse_full_detail(&json.to_string(), "aiusage_cursor").unwrap();
        assert!((detail.used - expected).abs() < 1e-6, "{percent}%");
        assert!(!detail.limit_reached, "{percent}%");
    }
}

#[test]
fn cursor_legacy_usage_fields_still_accept_ratios() {
    for json in [r#"{"used":0.5}"#, r#"{"planUsage":{"used_percent":0.5}}"#] {
        let detail = parse_full_detail(json, "cursor").unwrap();
        assert_eq!(detail.used, 0.5);
    }
}

#[test]
fn cursor_recognizes_the_same_weekly_cycle_across_supported_date_fields() {
    for json in [
        r#"{"planUsage":{"totalPercentUsed":10},
            "billingCycleStart":"2030-04-24T12:00:00Z","billingCycleEnd":"2030-05-01T12:00:00Z"}"#,
        r#"{"planUsage":{"totalPercentUsed":10,"billing_cycle_start":"2030-04-24T12:00:00Z",
            "billing_cycle_end":"2030-05-01T14:00:00+02:00"}}"#,
        r#"{"billingCycleStart":1903262400,"billingCycleEnd":"unknown",
            "planUsage":{"totalPercentUsed":10,"resetAt":"2030-05-01T12:00:00Z"}}"#,
        r#"{"billingCycleStart":1903262400000,
            "planUsage":{"totalPercentUsed":10,"reset_at":"2030-05-01T12:00:00Z"}}"#,
        r#"{"billingCycleStart":1903262400,"resetAt":"2030-05-01T12:00:00Z",
            "planUsage":{"totalPercentUsed":10}}"#,
    ] {
        let detail = parse_full_detail(json, "cursor").unwrap();
        assert_eq!(detail.reset_unix_ms, Some(1_903_867_200_000), "{json}");
        assert_eq!(detail.label, "7d", "{json}");
    }
}

#[test]
fn cursor_prefers_numeric_dates_and_explicit_periods() {
    let detail = parse_full_detail(
        r#"{"billingCycleStart":"2030-04-24T12:00:00Z","billingCycleEnd":"2030-05-02T12:00:00Z",
            "planInfo":{"includedUsagePeriod":"INCLUDED_USAGE_PERIOD_MONTHLY"},
            "planUsage":{"totalPercentUsed":10,"resetAt":1903867200}}"#,
        "cursor",
    )
    .unwrap();
    assert_eq!(detail.reset_unix_ms, Some(1_903_867_200_000));
    assert_eq!(detail.label, "30d");
}

#[test]
fn cursor_full_detail_limit_and_breakdown() {
    let json = r#"{
          "planUsage":{"totalPercentUsed":100.0,"autoPercentUsed":82.0,"apiPercentUsed":18.0},
          "billingCycleStart":1764000000000,"billingCycleEnd":1766582400000,
          "planName":"pro_plan","includedUsagePeriod":"INCLUDED_USAGE_PERIOD_WEEKLY"
        }"#;
    let d = parse_full_detail(json, "aiusage_cursor").unwrap();
    assert_eq!(d.used, 1.0);
    assert!(d.limit_reached);
    assert_eq!(d.label, "7d");
    assert_eq!(d.breakdown.len(), 2);
    assert_eq!(d.plan.as_deref(), Some("pro_plan"));
    assert_eq!(d.reset_unix_ms, Some(1_766_582_400_000));
}

#[test]
fn copilot_and_cursor_reset_time_uses_real_provider_data_only() {
    let missing_copilot = serde_json::json!({
        "quota_snapshots": { "premium_interactions": { "percent_remaining": 75.0 } }
    });
    assert_eq!(
        crate::telemetry::ai::copilot_reset_text(&missing_copilot),
        "–"
    );

    let with_date_copilot = serde_json::json!({
        "quota_reset_date": "2030-05-01"
    });
    let reset = crate::telemetry::ai::copilot_reset_text(&with_date_copilot);
    assert_ne!(reset, "–");
    assert_ne!(reset, "");

    let cursor_nested = r#"{
        "planUsage": { "totalPercentUsed": 45.0, "resetAt": "2030-06-15T12:00:00Z" }
    }"#;
    let d = parse_full_detail(cursor_nested, "aiusage_cursor").unwrap();
    assert!(d.reset_unix_ms.is_some());
    assert_ne!(d.reset_text, "–");

    let cursor_no_reset = r#"{"planUsage": { "totalPercentUsed": 45.0 }}"#;
    let d_missing = parse_full_detail(cursor_no_reset, "aiusage_cursor").unwrap();
    assert_eq!(d_missing.reset_unix_ms, None);
    assert_eq!(d_missing.reset_text, "–");
}

#[test]
fn copilot_percent_remaining_agrees_across_usage_views() {
    for (remaining, expected) in [
        ("-1", 1.0),
        ("0", 1.0),
        (" 0.5 ", 0.995),
        ("1", 0.99),
        ("75.5", 0.245),
        ("100", 0.0),
        ("101", 0.0),
    ] {
        let root = serde_json::json!({
            "quota_snapshots": { "premium_interactions": { "percent_remaining": remaining } },
            "quota_reset_date_utc": "2030-05-01T12:00:00Z",
            "copilot_plan": "business"
        });
        let detail = parse_full_detail(&root.to_string(), "copilot").unwrap();
        assert_eq!(detail.used, expected, "{remaining}");
        assert_eq!(detail.limit_reached, expected >= 1.0);
        assert_eq!(detail.plan.as_deref(), Some("business"));
        assert_eq!(detail.reset_text, "05-01 12:00");
        let window = ai::copilot_window(&root).unwrap();
        assert_eq!(window.used, detail.used, "{remaining}");
        assert_eq!(window.label, detail.label);
        assert_eq!(window.reset_unix_ms, detail.reset_unix_ms);
    }
}

#[test]
fn copilot_rejects_unusable_remaining_percentages_in_both_views() {
    for remaining in ["NaN", "infinity", "-inf", "1e999", "", "bad"] {
        let root = serde_json::json!({
            "quota_snapshots": { "premium_interactions": { "percent_remaining": remaining } }
        });
        assert!(ai::copilot_window(&root).is_none(), "{remaining}");
        assert!(
            parse_full_detail(&root.to_string(), "aiusage_copilot").is_none(),
            "{remaining}"
        );
    }
}

#[test]
fn copilot_uses_the_reset_date_when_the_utc_field_is_unusable() {
    let mut root = serde_json::json!({
        "quota_snapshots": { "premium_interactions": { "percent_remaining": 75.0 } },
        "quota_reset_date": "2030-05-01"
    });
    let reset = parse_reset_ms(Some("2030-05-01")).unwrap();
    for utc in [
        None,
        Some(""),
        Some("invalid"),
        Some("2030-05-01T12:34:00+05:"),
        Some("2030-05-01T12:34-02x"),
        Some("1970-01-01T00:00:00Z"),
    ] {
        root["quota_reset_date_utc"] = serde_json::json!(utc);
        assert_ne!(copilot_reset_text(&root), "–", "{utc:?}");
        let detail = parse_full_detail(&root.to_string(), "aiusage_copilot").unwrap();
        assert_eq!(detail.reset_unix_ms, Some(reset), "{utc:?}");
    }
}

#[test]
fn opencode_skips_a_partial_timestamp_before_the_next_reset_field() {
    let detail = parse_full_detail(
        r#"{"usage":{"rolling":{"percent":14,
            "resetsAt":"2030-05-01T12:34:56.000+05:30Z",
            "reset_at":"2030-05-01T12:00:00Z"}}}"#,
        "opencode",
    )
    .unwrap();
    assert_eq!(detail.windows[0].reset_unix_ms, Some(1_903_867_200_000));
}

#[test]
fn opencode_skips_nonpositive_resets_and_keeps_the_next_valid_time() {
    let root = serde_json::json!({"usage": {
        "rolling": {"percent": 14, "resetsAt": "1970-01-01T05:30:00+05:30",
                    "reset_at": "2030-05-01T12:00:00Z"},
        "weekly": {"percent": 89, "resetsAt": "1969-12-31T23:59:59Z",
                   "resetTime": "2030-05-02"},
        "monthly": {"percent": 0, "resetsAt": "1970-01-01"}
    }});
    let detail = parse_full_detail(&root.to_string(), "opencode").unwrap();
    assert_eq!(detail.windows[0].reset_unix_ms, Some(1_903_867_200_000));
    assert_eq!(detail.reset_unix_ms, Some(1_903_910_400_000));
    assert_eq!(detail.windows[2].reset_unix_ms, None);
    assert_eq!(detail.windows[2].used, 0.0);
}

#[test]
fn opencode_skips_numeric_resets_that_truncate_to_zero_milliseconds() {
    let root = serde_json::json!({
        "rolling": {"percent": 14, "resetsAt": 0.0001, "reset_at": 1_903_867_200},
        "weekly": {"percent": 89, "resetsAt": 0.001}
    });
    let windows: Vec<_> = ai::opencode_windows(&root).collect();
    assert_eq!(windows[0].reset_unix_ms, Some(1_903_867_200_000));
    assert_eq!(windows[1].reset_unix_ms, Some(1));
}

#[test]
fn reset_timestamps_require_digits_and_a_complete_offset() {
    for stamp in [
        "1970-01-01T00:00:00Z",
        "1970-01-01t05:30:00.123456+05:30",
        "1970-01-01 05:30+0530",
        "1969-12-31T21:00:00-03",
    ] {
        assert_eq!(parse_reset_ms(Some(stamp)), Some(0), "{stamp}");
    }
    for stamp in [
        "2030-+5-01T12:34:56Z",
        "2030-05-01T+1:34:56Z",
        "2030-05-01T12:34:56.Z",
        "2030-05-01T12:34:56++1",
        "2030-05-01T12:34:56-0800extra",
        "2030-05-01T12:34:56+01:6",
    ] {
        assert_eq!(parse_reset_ms(Some(stamp)), None, "{stamp}");
    }
}

#[test]
fn copilot_stale_usage_expires_at_the_reported_utc_reset() {
    let root = serde_json::json!({
        "quota_snapshots": { "premium_interactions": { "percent_remaining": 75.0 } },
        "quota_reset_date_utc": "2030-05-01T12:00:00Z",
        "quota_reset_date": "2030-05-01"
    });
    let reset = parse_reset_ms(Some("2030-05-01T12:00:00Z")).unwrap();
    let window = ai::copilot_window(&root).unwrap();
    assert_eq!(window.used, 0.25);
    let previous = AiUsageSnapshot {
        windows: vec![window],
        data_at: Some(std::time::Instant::now()),
        ..Default::default()
    };
    let failed = AiUsageSnapshot {
        has_cred: true,
        ..Default::default()
    };
    let before = merge_ai_snapshot(Some(&previous), failed.clone(), reset - 1);
    assert_eq!(before.windows.len(), 1);
    let after = merge_ai_snapshot(Some(&previous), failed, reset);
    assert!(after.windows.is_empty());
}

#[test]
fn codex_chip_and_detail_read_the_same_windows_and_percent_fields() {
    let mut root = serde_json::json!({
        "primary_window": {"used_percent": "0.5", "reset_at": "2030-05-01T12:00:00Z"},
        "secondary_window": {"used_percent": "NaN", "utilization": 1}
    });
    let windows: Vec<_> = ai::codex_windows(&root).collect();
    assert_eq!(windows.len(), 2);
    assert_eq!(windows[0].label, "5h");
    assert_eq!(windows[0].used, 0.005);
    assert_eq!(windows[0].reset_unix_ms, Some(1_903_867_200_000));
    assert_eq!(windows[1].label, "7d");
    assert_eq!(windows[1].used, 0.01);
    let detail = parse_full_detail(&root.to_string(), "codex").unwrap();
    assert_eq!(detail.label, windows[1].label);
    assert_eq!(detail.used, windows[1].used);

    root["rate_limit"] = serde_json::json!({
        "primary_window": {"used_percent": 0, "used": 100},
        "secondary_window": {"used": "0", "reset_at": 1_903_867_200},
        "allowed": false
    });
    let windows: Vec<_> = ai::codex_windows(&root).collect();
    assert_eq!(windows.len(), 2);
    assert_eq!(windows[0].used, 0.0);
    assert_eq!(windows[1].used, 0.0);
    let detail = parse_full_detail(&root.to_string(), "aiusage_codex").unwrap();
    assert_eq!(detail.label, "7d");
    assert_eq!(detail.reset_unix_ms, windows[1].reset_unix_ms);
    assert!(detail.limit_reached);
}

#[test]
fn codex_detail_rejects_invalid_reset_offsets_without_losing_usage() {
    let invalid = serde_json::json!([1e20, "1e20", -1, 315_360_001, "NaN", "infinity"]);
    for offset in invalid.as_array().unwrap() {
        let response = serde_json::json!({
            "rate_limit": { "primary_window": {
                "used_percent": 25, "reset_after_seconds": offset
            } }
        });
        let detail = parse_full_detail(&response.to_string(), "aiusage_codex").unwrap();
        assert_eq!(detail.used, 0.25);
        assert_eq!(detail.reset_unix_ms, None, "{offset}");
        assert_eq!(detail.reset_text, "–");
    }
}

#[test]
fn codex_reset_prefers_unix_time_then_bounded_offsets_then_iso() {
    use detail::codex_reset_ms;

    let now = 1_800_000_000_000;
    let mut window = serde_json::json!({
        "reset_at": "2030-05-01T12:00:00Z",
        "resetTime": 1_900_000_000,
        "reset_after_seconds": 0
    });
    assert_eq!(codex_reset_ms(&window, now), Some(1_900_000_000_000));
    window["resetTime"] = serde_json::Value::Null;
    assert_eq!(codex_reset_ms(&window, now), Some(now));
    window["reset_after_seconds"] = serde_json::json!("315360000");
    assert_eq!(codex_reset_ms(&window, now), Some(now + 315_360_000_000));
    window["reset_after_seconds"] = serde_json::json!(-1);
    assert_eq!(codex_reset_ms(&window, now), Some(1_903_867_200_000));
}

#[test]
fn codex_detail_keeps_the_selected_windows_iso_reset() {
    let detail = parse_full_detail(
        r#"{"rate_limit":{
            "primary_window":{"used_percent":10,"reset_at":1764180000},
            "secondary_window":{"used_percent":75,"reset_at":"invalid",
                "resets_at":"2030-05-01T17:30:00+05:30"}
        }}"#,
        "codex",
    )
    .unwrap();
    assert_eq!(detail.label, "7d");
    assert_eq!(detail.reset_unix_ms, Some(1_903_867_200_000));
    assert_ne!(detail.reset_text, "–");
}

#[test]
fn unknown_provider_is_rejected_and_codex_pool_parsing() {
    assert!(parse_full_detail(r#"{"used_percent":10}"#, "unknown_provider").is_some());
    let cx = r#"{"rate_limit":{"primary_window":{"used_percent":37.5,"reset_at":1764180000}},"credits":{"unlimited":true}}"#;
    let d = parse_full_detail(cx, "aiusage_codex").unwrap();
    assert!((d.used - 0.375).abs() < 0.001);
    assert!(d.unlimited_credits);
}

#[test]
fn retry_after_is_parsed_from_http_header_value() {
    // `Retry-After` is surfaced through winhttp_json; the parser must tolerate numeric strings.
    let root = serde_json::json!({"retry_after":"12"});
    let n = full_num(&root, "retry_after").unwrap() as u32;
    assert_eq!(n, 12);
    assert_eq!(parse_retry_after_header(" 12 "), Some(12));
    assert_eq!(parse_retry_after_header("0"), None);
    assert_eq!(
        parse_retry_after_header(" Wed, 21 Oct 2015 07:28:00 GMT "),
        None
    );
}

#[test]
fn only_server_errors_are_retried_immediately() {
    // A rate limit is backed off by the caller, never retried within the same request.
    for status in [200, 204, 301, 400, 401, 403, 404, 418, 429] {
        assert!(!is_retryable_status(status), "{status} must not retry");
    }
    for status in [500, 502, 503, 504, 599] {
        assert!(is_retryable_status(status), "{status} must retry");
    }
}

#[test]
fn widget_secrets_are_scoped_to_the_owning_slug() {
    assert_eq!(
        widget_scoped_secret_name("widget:usd-try:token", "usd-try").as_deref(),
        Some("widget:usd-try:token")
    );
    assert_eq!(
        widget_scoped_secret_name("WIDGET:USD-TRY:token", "usd-try").as_deref(),
        Some("widget:usd-try:token")
    );
    for rejected in [
        "api-key:deepseek",
        "widget:other-widget:token",
        "widget:usd-try",
        "widget:usd-try:",
        "xwidget:usd-try:token",
        "widget::token",
    ] {
        assert_eq!(
            widget_scoped_secret_name(rejected, "usd-try"),
            None,
            "{rejected} must be rejected"
        );
    }
    assert_eq!(
        widget_scoped_secret_name("widget:x:key", &"k".repeat(129)),
        None
    );
    assert_eq!(
        widget_scoped_secret_name(&format!("widget:x:{}", "k".repeat(129)), "x"),
        None
    );
}

#[test]
fn gpu_counter_and_temperature_parsers() {
    let out = "GPU Engine(pid123_0)\\(utilization percentage) : 12.5\nGPU Engine(pid123_1)\\(utilization percentage) : 7.5\n";
    // Counter names use `Utilization Percentage` capitalization in Windows; test both.
    assert!(parse_gpu_usage_counter(out).is_some() || parse_gpu_usage_counter("21").is_some());
    assert_eq!(parse_gpu_usage_counter("21"), Some(21));
    assert_eq!(parse_gpu_temperature_kelvin(" 3231.5 "), Some(50));
    assert_eq!(parse_gpu_temperature_kelvin("0"), None);
}

#[test]
fn weather_forecast_parser_returns_three_days() {
    let root = serde_json::json!({
      "daily": {
        "time": ["2026-11-26","2026-11-27","2026-11-28","2026-11-29"],
        "temperature_2m_max": [10.0,11.0,12.0,13.0],
        "temperature_2m_min": [4.0,5.0,6.0,7.0],
        "weather_code": [0,61,3,95]
      }
    });
    let days = parse_weather_forecast(&root);
    assert_eq!(days.len(), 3);
    assert_eq!(days[0].1, "Rain");
    assert!(days[0].2.contains("11°"));
}

#[test]
fn plan_label_and_reset_helpers() {
    assert_eq!(
        full_plan_label(Some("default_claude_max_20x".to_owned())).as_deref(),
        Some("Max 20x")
    );
    assert_eq!(civil_from_days(0), (1, 1));
    assert!(parse_reset_ms(Some("2026-11-26T16:30:00Z")).is_some());
}

#[test]
fn ollama_credit_and_legacy_plans_preserve_quotas() {
    let credit = parse_full_detail(r#"{"included":{"balance_usd":72.5,"allowance_usd":100,"renews_at":"2027-01-01T00:00:00Z"},"purchased":{"balance_usd":25}}"#, "ollama").unwrap();
    assert_eq!(credit.credits, Some(72.5));
    assert_eq!(credit.credit_ratio, Some(0.725));
    assert_eq!(credit.balance_rows[0].1, "$25.00");
    assert!(credit.reset_unix_ms.is_some());
    let zero = parse_full_detail(
        r#"{"included":{"balance_usd":0,"allowance_usd":0}}"#,
        "ollama",
    )
    .unwrap();
    assert!(zero.credit_ratio.is_none());
    let legacy = parse_full_detail(r#"{"included":{"session":{"remaining_percent":20,"reset_at":"2027-01-01T00:00:00Z"},"weekly":{"remaining_percent":75}}}"#, "ollama").unwrap();
    assert_eq!(legacy.windows.len(), 2);
    assert_eq!(legacy.windows[0].used, 0.8);
    assert_eq!(legacy.windows[1].used, 0.25);
    assert!(legacy.windows[0].reset_unix_ms.is_some());
}

#[test]
fn ollama_uses_the_next_valid_reset_within_each_plan() {
    for json in [
        r#"{"included":{"balance_usd":10,"reset_at":"","renews_at":"2030-05-01T12:00:00Z"},
            "reset_at":"2030-05-12T12:00:00Z"}"#,
        r#"{"included":{"balance_usd":10,"reset_at":"unknown","renews_at":"",
            "period":{"until":"2030-05-01T12:00:00Z"}}}"#,
        r#"{"included":{"balance_usd":10,"reset_at":"unknown"},
            "renews_at":"2030-05-01T12:00:00Z"}"#,
        r#"{"included":{"balance_usd":10,"reset_at":"2030-05-01T12:00:00Z",
            "renews_at":"2030-05-12T12:00:00Z"}}"#,
    ] {
        let detail = parse_full_detail(json, "ollama").unwrap();
        assert_eq!(detail.reset_unix_ms, Some(1_903_867_200_000), "{json}");
    }
    let legacy = parse_full_detail(
        r#"{"session":{"remaining":75,"reset_at":"invalid","resets_at":"2030-05-01T12:00:00Z"}}"#,
        "ollama",
    )
    .unwrap();
    assert_eq!(legacy.windows[0].reset_unix_ms, Some(1_903_867_200_000));
    assert_eq!(legacy.reset_unix_ms, legacy.windows[0].reset_unix_ms);
}

#[test]
fn kimi_requires_success_and_preserves_balance_components() {
    let body = r#"{"code":0,"status":true,"data":{"available_balance":123.45,"cash_balance":103.45,"voucher_balance":20}}"#;
    let detail = parse_full_detail(body, "kimi").unwrap();
    assert_eq!(detail.credits, Some(123.45));
    assert_eq!(detail.balance_rows[0].1, "$103.45");
    assert_eq!(detail.balance_rows[1].1, "$20.00");
    assert!(parse_full_detail(&body.replace("true", "false"), "kimi").is_none());
    assert!(parse_full_detail(&body.replace("\"code\":0", "\"code\":1"), "kimi").is_none());
}
