use super::*;
use opentaskbar_core::settings::{ClockDateFormat, ClockDateStyle, TemperatureUnit};

fn clock() -> LocalClockInfo {
    LocalClockInfo {
        time_hm: "09:05".to_owned(),
        hour: 9,
        minute: 5,
        second: 7,
        short_date: "26 Nov".to_owned(),
        weekday_short: "Thu".to_owned(),
        full_date: "Thursday, 26 November".to_owned(),
        tz_label: "UTC+3".to_owned(),
        tz_name: "Turkey Standard Time".to_owned(),
        first_day_of_week: 1,
        year: 2026,
        month: 11,
        day: 26,
    }
}

#[test]
fn clock_formats_every_date_style_and_layout() {
    let mut settings = DockSettings {
        clock_24_hour: true,
        clock_show_seconds: true,
        date_style: ClockDateStyle::NumericDate,
        ..Default::default()
    };
    for (format, expected) in [
        (ClockDateFormat::DdMmYyyy, "26/11/2026"),
        (ClockDateFormat::DdMmYy, "26/11/26"),
        (ClockDateFormat::MmDdYyyy, "11/26/2026"),
        (ClockDateFormat::YyyyMmDd, "2026-11-26"),
        (ClockDateFormat::DdMmYyyyDots, "26.11.2026"),
    ] {
        settings.date_format = format;
        let (time, date) = format_clock(&clock(), &settings);
        assert_eq!(time, "09:05:07");
        assert_eq!(date, expected);
    }
    settings.clock_24_hour = false;
    settings.clock_show_seconds = false;
    assert_eq!(format_clock(&clock(), &settings).0, "9:05 AM");
    settings.date_style = ClockDateStyle::Hidden;
    assert_eq!(format_clock(&clock(), &settings).1, "");
    // Issue #406 compact form: month/day + short weekday, no year.
    settings.date_style = ClockDateStyle::MonthDayWeekday;
    assert_eq!(format_clock(&clock(), &settings).1, "11/26 Thu");
}

#[test]
fn chinese_calendar_dates_follow_year_month_day_weekday_order() {
    for (culture, short_weekday) in [("zh-CN", "周五"), ("zh-TW", "週五")] {
        assert_eq!(
            format_full_date(culture, 2026, 12, 11, "星期五"),
            "2026年12月11日 星期五"
        );
        assert_eq!(format_long_date(culture, 2026, 12, 11), "2026年12月11日");
        assert_eq!(format_month_year(culture, 2026, 12), "2026年12月");
        assert_eq!(format_month_day(culture, 12, 11, false), "12月11日");
        let short_date = format_month_day(culture, 12, 11, true);
        assert_eq!(
            format_short_date_with_weekday(culture, &short_date, "五"),
            format!("12月11日 {short_weekday}")
        );
    }

    assert_eq!(
        format_full_date("en-US", 2026, 12, 11, "Friday"),
        "Friday, 11 December 2026"
    );
    assert_eq!(format_month_year("en-US", 2026, 12), "December 2026");
    let short_date = format_month_day("en-US", 12, 11, true);
    assert_eq!(
        format_short_date_with_weekday("en-US", &short_date, "Fri"),
        "Fri 11 Dec"
    );
}

#[test]
fn chinese_month_day_weekday_spells_the_weekday_out() {
    // zh-TW keeps the 星期 prefix around the bare numeral ("五"); zh-CN omits it.
    for (culture, friday, sunday_expected) in [
        ("zh-CN", "12/11 五", "1/3 日"),
        ("zh-TW", "12/11 星期五", "1/3 星期日"),
    ] {
        let short = opentaskbar_core::i18n::weekday_short(culture, 5);
        assert_eq!(short, "五");
        assert_eq!(format_month_day_weekday(culture, 12, 11, &short), friday);
        let sunday = opentaskbar_core::i18n::weekday_short(culture, 0);
        assert_eq!(
            format_month_day_weekday(culture, 1, 3, &sunday),
            sunday_expected
        );
    }
    assert_eq!(
        format_month_day_weekday("en-US", 12, 11, "Fri"),
        "12/11 Fri"
    );
    assert_eq!(format_month_day_weekday("ja-JP", 12, 11, "金"), "12/11 金");
}

#[test]
fn weather_forecast_labels_tomorrow_and_formats_fahrenheit() {
    let root = serde_json::json!({
        "daily": {
            "time": ["2026-11-26","2026-11-27","2026-11-28","2026-11-29"],
            "temperature_2m_max": [10.0,11.0,12.0,13.0],
            "temperature_2m_min": [4.0,5.0,6.0,7.0],
            "weather_code": [0,0,3,0]
        }
    });
    let days = parse_weather_forecast(&root);
    assert_eq!(days[0].0, loc::t(loc::Key::WeatherTomorrow));
    assert_eq!(
        format_temperature(10.0, TemperatureUnit::Fahrenheit),
        "50°F"
    );
    let cache = WeatherCache {
        wind_kmh_val: Some(10.0),
        ..Default::default()
    };
    assert!(
        cache
            .formatted_wind(TemperatureUnit::Fahrenheit)
            .contains("mph")
    );
    assert!(
        cache
            .formatted_wind(TemperatureUnit::Celsius)
            .contains("km/h")
    );
}

#[test]
fn storage_uses_972_8_gib_tb_cutoff() {
    let drive = DriveSpace {
        letter: 'C',
        free_gb: 500.0,
        total_gb: 972.7,
    };
    assert!(drive.format_capacity_pair().contains("GB"));
    let drive = DriveSpace {
        letter: 'D',
        free_gb: 500.0,
        total_gb: 972.8,
    };
    assert!(drive.format_capacity_pair().contains("TB"));
}

#[test]
fn night_light_round_trip_preserves_explicit_usable() {
    let base = encode_night_light_toggle(&[], true).unwrap();
    let state = decode_night_light_state(&base).unwrap();
    assert!(state.on && state.usable);
    let modified = state.modified;
    let next = encode_night_light_toggle(&base, false).unwrap();
    let next_state = decode_night_light_state(&next).unwrap();
    assert!(!next_state.on);
    assert!(
        next_state.modified > modified,
        "timestamp must advance monotonically"
    );
    // An unrecognized blob is never treated as Night Light state.
    assert_eq!(decode_night_light_on(b"not a CloudStore blob"), None);
}

#[test]
fn ai_reset_countdown_handles_epoch_seconds() {
    assert_eq!(
        countdown_from_unix(0, 100),
        Some(loc::t(loc::Key::Expired).to_owned())
    );
    assert_eq!(countdown_from_unix(3700, 100).as_deref(), Some("1h 0m"));
}

#[test]
fn claude_oauth_token_expiry_includes_a_one_minute_margin() {
    let now = 1_800_000_000_000;
    let auth = |expires: i64| serde_json::json!({ "expiresAt": expires });
    assert!(claude_oauth_expired(&auth(now - 1), now));
    assert!(claude_oauth_expired(&auth(now + 30_000), now));
    assert!(!claude_oauth_expired(&auth(now + 3_600_000), now));
    // No deadline recorded: trust the token until the server rejects it.
    assert!(!claude_oauth_expired(&serde_json::json!({}), now));
}

#[test]
fn claude_cli_access_tokens_are_read_only() {
    let home = std::env::temp_dir().join(format!("opentaskbar-claude-test-{}", std::process::id()));
    let claude_dir = home.join(".claude");
    std::fs::create_dir_all(&claude_dir).unwrap();
    let path = claude_dir.join(".credentials.json");
    let now = 1_800_000_000_000;

    for (credentials, expected) in [
        (
            r#"{"claudeAiOauth":{"accessToken":"expired","refreshToken":"private","expiresAt":1799999999999}}"#,
            None,
        ),
        (r#"{"refresh_token":"private"}"#, None),
        (
            r#"{"access_token":"current","subscriptionType":"pro"}"#,
            Some(("current".to_owned(), Some("pro".to_owned()))),
        ),
    ] {
        std::fs::write(&path, credentials).unwrap();
        assert_eq!(read_claude_cli_token(&home, now), expected);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), credentials);
        assert_eq!(std::fs::read_dir(&claude_dir).unwrap().count(), 1);
    }

    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(claude_dir).unwrap();
    std::fs::remove_dir(home).unwrap();
}

#[test]
fn prayer_countdown_switches_between_minutes_and_hours() {
    let mut settings = DockSettings::default();
    assert_eq!(
        prayer_remaining_text(&settings, 251),
        loc::t(loc::Key::PrayerRemaining.args(&["251"]))
    );
    settings.extra.insert(
        PRAYER_COUNTDOWN_HOURS_SETTING.to_owned(),
        serde_json::json!(true),
    );
    assert_eq!(
        prayer_remaining_text(&settings, 251),
        loc::t(loc::Key::PrayerRemainingHoursLeft.args(&["4", "11"]))
    );
    assert_eq!(
        prayer_remaining_text(&settings, 60),
        loc::t(loc::Key::PrayerRemainingHoursLeft.args(&["1", "0"]))
    );
    assert_eq!(
        prayer_remaining_text(&settings, 59),
        loc::t(loc::Key::PrayerRemainingMinutesLeft.args(&["59"]))
    );
}

#[test]
fn ai_reset_watch_fires_once_per_passed_future_reset() {
    let now = 1_800_000_000_000;
    let mut watch = AiResetWatch::default();
    // A reset already in the past when first seen (stale cache, startup) never fires.
    assert!(!watch.observe(Some(now - 1), now));
    assert!(!watch.observe(None, now));
    // A future reset fires exactly once after it passes, even with no new data.
    assert!(!watch.observe(Some(now + 60_000), now));
    assert!(!watch.observe(Some(now + 60_000), now + 59_999));
    assert!(watch.observe(Some(now + 60_000), now + 60_000));
    assert!(!watch.observe(Some(now + 60_000), now + 120_000));
    assert!(!watch.observe(None, now + 180_000));
    // The next window arms it again; a fetch that lands after the reset still fires.
    assert!(!watch.observe(Some(now + 300_000), now + 200_000));
    assert!(watch.observe(Some(now + 18_300_000), now + 301_000));
    assert!(!watch.observe(Some(now + 18_300_000), now + 302_000));
}

#[test]
fn ai_window_countdown_follows_the_clock_between_fetches() {
    let window = AiWindowData {
        label: "5h".to_owned(),
        used: 0.5,
        reset_text: "fetched".to_owned(),
        reset_unix_ms: Some(3_700_000),
    };
    assert_eq!(window.live_reset_text(100), "1h 0m");
    assert_eq!(window.live_reset_text(3_100), "10m");
    let undated = AiWindowData {
        reset_unix_ms: None,
        ..window
    };
    assert_eq!(undated.live_reset_text(3_100), "fetched");
}

#[test]
fn ai_percent_mode_reads_legacy_switch_and_reports_left_or_used() {
    let with = |value: serde_json::Value| {
        let mut settings = DockSettings::default();
        settings
            .extra
            .insert(AI_SHOW_PERCENT_SETTING.to_owned(), value);
        AiPercentMode::from_settings(&settings)
    };
    assert_eq!(
        AiPercentMode::from_settings(&DockSettings::default()),
        AiPercentMode::Off
    );
    assert_eq!(with(serde_json::json!(true)), AiPercentMode::Remaining);
    assert_eq!(with(serde_json::json!(false)), AiPercentMode::Off);
    assert_eq!(with(serde_json::json!("Used")), AiPercentMode::Used);
    assert_eq!(
        with(serde_json::json!("remaining")),
        AiPercentMode::Remaining
    );
    assert_eq!(with(serde_json::json!("bogus")), AiPercentMode::Off);
    for mode in [
        AiPercentMode::Off,
        AiPercentMode::Remaining,
        AiPercentMode::Used,
    ] {
        assert_eq!(with(serde_json::json!(mode.setting_value())), mode);
    }
    // The bar fills by usage in Used mode and by the remaining share otherwise, so it always
    // agrees with the printed percent.
    assert_eq!(AiPercentMode::Used.bar_ratio(0.8), 0.8);
    assert_eq!(AiPercentMode::Used.bar_ratio(1.4), 1.0);
    for mode in [AiPercentMode::Off, AiPercentMode::Remaining] {
        assert_eq!(mode.bar_ratio(0.8), remaining_quota_ratio(0.8));
    }
    assert_eq!(AiPercentMode::Off.percent(0.3), None);
    assert_eq!(AiPercentMode::Used.percent(0.3), Some(30));
    assert_eq!(
        AiPercentMode::Remaining.percent(0.3),
        Some((remaining_quota_ratio(0.3) * 100.0).round() as u32)
    );
    assert_eq!(AiPercentMode::Used.percent(1.4), Some(100));

    // A per-widget override wins over the legacy global switch and only affects
    // its own provider.
    let mut scoped = DockSettings::default();
    scoped.extra.insert(
        AI_SHOW_PERCENT_SETTING.to_owned(),
        serde_json::json!("Remaining"),
    );
    scoped.extra.insert(
        provider_setting_key(AI_SHOW_PERCENT_SETTING, "aiusage_claude"),
        serde_json::json!("Used"),
    );
    assert_eq!(
        AiPercentMode::for_provider(&scoped, "aiusage_claude"),
        AiPercentMode::Used
    );
    assert_eq!(
        AiPercentMode::for_provider(&scoped, "aiusage_codex"),
        AiPercentMode::Remaining
    );
}

#[test]
fn ai_reset_switches_are_scoped_per_widget() {
    let mut settings = DockSettings::default();
    // The legacy global switch applies to every provider.
    settings
        .extra
        .insert(AI_RESET_NOTIFY_SETTING.to_owned(), serde_json::json!(true));
    assert!(ai_reset_notify_enabled(&settings, "aiusage_claude"));
    assert!(ai_reset_notify_enabled(&settings, "aiusage_codex"));
    // A per-widget override turns only Claude off.
    settings.extra.insert(
        provider_setting_key(AI_RESET_NOTIFY_SETTING, "aiusage_claude"),
        serde_json::json!(false),
    );
    assert!(!ai_reset_notify_enabled(&settings, "aiusage_claude"));
    assert!(ai_reset_notify_enabled(&settings, "aiusage_codex"));
    // Blink is independent, off by default, and accepts the legacy string form.
    assert!(!ai_reset_blink_enabled(&settings, "aiusage_codex"));
    settings.extra.insert(
        provider_setting_key(AI_RESET_BLINK_SETTING, "aiusage_codex"),
        serde_json::json!("true"),
    );
    assert!(ai_reset_blink_enabled(&settings, "aiusage_codex"));
    assert!(!ai_reset_blink_enabled(&settings, "aiusage_claude"));
}
#[test]
fn day_progress_respects_leap_year_and_first_day_of_week() {
    // 2024 is a leap year (366 days). Dec 31 noon = (365 + 0.5) / 366.
    let (day, _, year_leap, left) = day_progress_for(2024, 12, 31, 2, 12, 0, 1);
    assert!((day - 0.5).abs() < 0.001);
    assert!((year_leap - 365.5 / 366.0).abs() < 0.001);
    assert_eq!(left, 12);
    // 2025 is non-leap (365 days). Mar 1 midnight = (31 + 28) / 365.
    let (_, _, year_non_leap, _) = day_progress_for(2025, 3, 1, 6, 0, 0, 1);
    assert!((year_non_leap - 59.0 / 365.0).abs() < 0.001);
    // Sunday (0) on a Sunday-first locale is day 0 of week; on Monday-first it is day 6.
    let (_, week_sun, _, _) = day_progress_for(2026, 11, 29, 0, 0, 0, 0);
    let (_, week_mon, _, _) = day_progress_for(2026, 11, 29, 0, 0, 0, 1);
    assert!((week_sun - 0.0).abs() < 0.001);
    assert!((week_mon - 6.0 / 7.0).abs() < 0.001);
}

#[test]
fn period_remaining_days_follow_calendar_boundaries() {
    let leap_day = day_progress_detail_for(2024, 2, 29, 4, 12, 0, 1);
    assert_eq!(leap_day.month_remaining_days(), 0);
    assert_eq!(leap_day.year_remaining_days(), 306);
    assert!((leap_day.month_ratio - 28.5 / 29.0).abs() < 0.001);
    let sunday = day_progress_detail_for(2023, 12, 31, 0, 23, 59, 1);
    assert_eq!(sunday.week_remaining_days(), 0);
    assert_eq!(sunday.year_remaining_days(), 0);
    let monday = day_progress_detail_for(2024, 1, 1, 1, 0, 0, 1);
    assert_eq!(monday.week_remaining_days(), 6);
    assert_eq!(monday.month_remaining_days(), 30);
    assert_eq!(monday.year_remaining_days(), 365);
}

#[test]
fn numeric_system_date_is_numeric_not_text_month() {
    let settings = DockSettings {
        date_style: ClockDateStyle::NumericDate,
        date_format: ClockDateFormat::System,
        ..Default::default()
    };
    let (_, date) = format_clock(&clock(), &settings);
    assert!(
        date.contains("2026"),
        "system numeric date must contain year: {date}"
    );
    assert!(
        !date.contains("Nov"),
        "system numeric date must not use text month: {date}"
    );
}

#[test]
fn weather_kind_classifies_five_states() {
    assert_eq!(weather_kind_from_wmo(0), WeatherKind::Clear);
    assert_eq!(weather_kind_from_wmo(2), WeatherKind::Cloudy);
    assert_eq!(weather_kind_from_wmo(61), WeatherKind::Rain);
    assert_eq!(weather_kind_from_wmo(73), WeatherKind::Snow);
    assert_eq!(weather_kind_from_wmo(95), WeatherKind::Storm);
}

#[test]
fn weather_city_change_rejects_an_in_flight_old_response() {
    let mut cache = WeatherCache {
        requested_city: "Istanbul".to_owned(),
        city: "Istanbul".to_owned(),
        temp_c: "18°".to_owned(),
        last_fetch: Some(Instant::now()),
        loading: true,
        ..WeatherCache::default()
    };

    assert!(super::weather::set_requested_city(&mut cache, "Ankara"));
    assert!(cache.loading);
    assert_eq!(cache.city, "");
    assert_eq!(cache.temp_c, "");
    assert!(cache.last_fetch.is_none());
    assert!(!super::weather::is_current_weather_request(
        &mut cache, "Istanbul"
    ));
    // The new city's own request is the one in flight now.
    assert!(cache.loading);
}

#[test]
fn weather_geocode_strips_country_and_attaches_country_code() {
    let (tr_path, tr_hint) = build_weather_geocode_path("İstanbul, Turkey", "tr");
    assert!(tr_path.contains("name=%C4%B0stanbul"));
    assert!(!tr_path.contains("Turkey"));
    assert!(tr_path.ends_with("&countryCode=TR"));
    assert_eq!(tr_hint.as_deref(), Some("Turkey"));

    let (us_path, _) = build_weather_geocode_path("Paris, Texas, United States", "en");
    assert!(us_path.contains("name=Paris"));
    assert!(us_path.ends_with("&countryCode=US"));

    let (iso_path, _) = build_weather_geocode_path("Vienna, AT", "de");
    assert!(iso_path.contains("name=Vienna"));
    assert!(iso_path.ends_with("&countryCode=AT"));

    let (other_path, other_hint) = build_weather_geocode_path("Paris, Atlantis", "en");
    assert!(other_path.contains("count=10"));
    assert!(!other_path.contains("countryCode="));
    assert_eq!(other_hint.as_deref(), Some("Atlantis"));

    let (plain_path, plain_hint) = build_weather_geocode_path("Istanbul", "tr");
    assert!(plain_path.contains("count=1"));
    assert!(!plain_path.contains("countryCode="));
    assert_eq!(plain_hint, None);
}

#[test]
fn weather_geocode_selection_prefers_matching_country_hint() {
    let payload = r#"{"results":[
            {"name":"Paris","latitude":48.85,"longitude":2.35,"country_code":"FR","country":"France"},
            {"name":"Paris","latitude":33.66,"longitude":-95.55,"country_code":"US","country":"United States","admin1":"Texas"}
        ]}"#;
    let (name, lat, lon) = select_geocode_result(payload, "Paris", Some("United States")).unwrap();
    assert_eq!(name, "Paris");
    assert!((lat - 33.66).abs() < 0.01);
    assert!((lon - (-95.55)).abs() < 0.01);

    let (fallback_name, fb_lat, _) =
        select_geocode_result(payload, "Paris", Some("Unknown")).unwrap();
    assert_eq!(fallback_name, "Paris");
    assert!((fb_lat - 48.85).abs() < 0.01);
}

#[test]
fn ai_auth_probe_covers_all_providers_with_secret_keys_and_env_hints() {
    let expected = [
        ("aiusage_claude", "api-key:claude", "ANTHROPIC_API_KEY"),
        ("aiusage_codex", "api-key:codex", "CODEX_API_KEY"),
        (
            "aiusage_opencode",
            "api-key:opencode",
            "OPENCODE_GO_API_KEY",
        ),
        ("aiusage_copilot", "api-key:copilot", "GITHUB_TOKEN"),
        ("aiusage_deepseek", "api-key:deepseek", "DEEPSEEK_API_KEY"),
        ("aiusage_ollama", "api-key:ollama", "OLLAMA_API_KEY"),
        ("aiusage_kimi", "api-key:kimi", "MOONSHOT_API_KEY"),
        (
            "aiusage_openrouter",
            "api-key:openrouter",
            "OPENROUTER_API_KEY",
        ),
        ("aiusage_cursor", "api-key:cursor", "CURSOR_API_KEY"),
    ];
    for (id, secret_key, env_hint) in expected {
        let probe = ai_auth_probe(id);
        assert_eq!(probe.secret_key, secret_key, "secret key mismatch for {id}");
        assert_eq!(probe.env_var_hint, env_hint, "env hint mismatch for {id}");
        assert_eq!(ai_secret_key_for_provider(id), Some(secret_key));
        assert_eq!(
            ai_provider_detected(id),
            probe.has_token || probe.cli_installed,
            "ai_provider_detected must delegate to ai_auth_probe for {id}"
        );
    }
    let unknown = ai_auth_probe("unknown_ai_provider");
    assert_eq!(unknown.source, AiAuthSource::None);
    assert!(!unknown.has_token);
    assert!(!unknown.cli_installed);
    assert_eq!(unknown.secret_key, "");
    assert!(ai_secret_key_for_provider("unknown_ai_provider").is_none());
}

#[test]
fn claude_reads_the_account_of_the_current_config_dir_first() {
    let home = std::path::Path::new(r"C:\Users\someone");
    let main = home.join(".claude-main");
    let spare = home.join(".claude-spare");
    // The user's current setting wins over the process's stale copy and the default.
    assert_eq!(
        claude_config_dirs(Some(main.clone()), Some(spare.clone()), home),
        [main.clone(), spare, home.join(".claude")]
    );
    // Without the variable only the default folder is read; duplicates collapse.
    assert_eq!(claude_config_dirs(None, None, home), [home.join(".claude")]);
    assert_eq!(
        claude_config_dirs(Some(main.clone()), Some(main.clone()), home),
        [main, home.join(".claude")]
    );
}
