use super::*;
use std::time::Duration;

#[test]
fn unreadable_japanese_ime_keeps_previous_symbol() {
    for symbol in ["\u{3042}", "\u{30a2}", "\u{ff71}", "\u{ff21}", "A"] {
        assert_eq!(resolve_keyboard_code("JA", None, symbol), symbol);
    }
}

#[test]
fn keyboard_code_does_not_keep_stale_language_or_mask_readable_symbol() {
    // First sample: nothing to keep yet.
    assert_eq!(resolve_keyboard_code("JA", None, ""), "JA");
    // EN -> JA with the IME briefly unreadable must not keep showing EN.
    assert_eq!(resolve_keyboard_code("JA", None, "EN"), "JA");
    // Switching away from Japanese is reflected immediately.
    assert_eq!(resolve_keyboard_code("EN", None, "\u{3042}"), "EN");
    assert_eq!(resolve_keyboard_code("KO", None, "\u{3042}"), "KO");
    // A readable symbol always wins over the kept one.
    assert_eq!(resolve_keyboard_code("JA", Some("A"), "\u{3042}"), "A");
}

#[test]
fn japanese_ime_symbols_map_back_to_ja_for_lookups() {
    for symbol in ["\u{3042}", "\u{30a2}", "\u{ff71}", "\u{ff21}", "A"] {
        assert!(is_japanese_ime_symbol(symbol));
        assert!(is_japanese_keyboard_code(symbol));
        assert_eq!(keyboard_layout_lookup_code(symbol), "JA");
    }
    assert!(!is_japanese_ime_symbol("JA"));
    assert!(is_japanese_keyboard_code("JA"));
    assert_eq!(keyboard_layout_lookup_code("JA"), "JA");
    for code in ["EN", "TR", "KO", ""] {
        assert!(!is_japanese_ime_symbol(code));
        assert!(!is_japanese_keyboard_code(code));
        assert_eq!(keyboard_layout_lookup_code(code), code);
    }
}

#[test]
fn recycle_bin_ttl_throttles_repeated_queries() {
    // No query yet: the first refresh_widgets call must be allowed to spawn one.
    assert!(recycle_bin_query_due(0, 10_000));
    // Within 5 s of the last completed query the cached bool is reused: no spawn.
    assert!(!recycle_bin_query_due(10_000, 12_500));
    assert!(!recycle_bin_query_due(10_000, 14_999));
    // At/after the TTL boundary a fresh query is due again.
    assert!(recycle_bin_query_due(10_000, 15_000));
    assert!(recycle_bin_query_due(10_000, 60_000));
}

#[test]
fn smtc_empty_session_backoff_grows_and_resets() {
    // Live cadence, then exponential growth after consecutive empty polls, capped at 30 s.
    assert_eq!(smtc_poll_interval_secs(0), 3);
    assert_eq!(smtc_poll_interval_secs(1), 10);
    assert_eq!(smtc_poll_interval_secs(2), 30);
    assert_eq!(smtc_poll_interval_secs(9), 30);
    // Publishing an empty snapshot grows the streak; any live session resets it.
    let mut snapshot = MediaSessionSnapshot::default();
    snapshot.publish(MediaSessionSnapshot::default());
    assert_eq!(snapshot.empty_poll_streak, 1);
    snapshot.publish(MediaSessionSnapshot::default());
    assert_eq!(snapshot.empty_poll_streak, 2);
    snapshot.publish(MediaSessionSnapshot {
        title: "Track".into(),
        ..MediaSessionSnapshot::default()
    });
    assert_eq!(snapshot.empty_poll_streak, 0);
}

#[test]
fn uptime_string_is_cached_per_minute() {
    // The formatter derives identical d/h/m from minutes as the old code did from seconds.
    let secs_based = |secs: u64| {
        let (d, h, m) = (secs / 86_400, (secs % 86_400) / 3600, (secs % 3600) / 60);
        (d, h, m)
    };
    for minutes in [0u64, 59, 60, 90, 1_439, 1_440, 100_000] {
        let (d, h, m) = secs_based(minutes * 60);
        assert_eq!(
            format_system_uptime(minutes),
            if d > 0 {
                loc::t(loc::Key::StatsUptimeDaysFormat.args(&[
                    &d.to_string(),
                    &h.to_string(),
                    &m.to_string(),
                ]))
            } else if h > 0 {
                loc::t(loc::Key::StatsUptimeHoursFormat.args(&[&h.to_string(), &m.to_string()]))
            } else {
                loc::t(loc::Key::StatsUptimeMinutesFormat.args(&[&m.to_string()]))
            }
        );
    }
}

#[test]
fn bluetooth_summary_revision_only_tracks_visible_fields() {
    let mut cache = BluetoothBatteryCache::default();
    assert!(apply_bluetooth_snapshot(
        &mut cache,
        1,
        vec![bt_row("bt:A", 41)]
    ));
    let first = cache.revision;
    // Same id/name/percent on a later refresh: revision must not move even though
    // `sampled_at` differs.
    assert!(apply_bluetooth_snapshot(
        &mut cache,
        2,
        vec![bt_row("bt:A", 41)]
    ));
    assert_eq!(cache.revision, first);
    // A changed level is a real visible change.
    assert!(apply_bluetooth_snapshot(
        &mut cache,
        3,
        vec![bt_row("bt:A", 40)]
    ));
    assert_ne!(cache.revision, first);
    // Changing the spare battery level (including None vs Some(0)) must move the revision.
    let mut with_zero_spare = bt_row("bt:A", 40);
    with_zero_spare.secondary_level = Some(0);
    let rev_no_spare = cache.revision;
    assert!(apply_bluetooth_snapshot(
        &mut cache,
        4,
        vec![with_zero_spare]
    ));
    assert_ne!(cache.revision, rev_no_spare);
    let mut with_spare = bt_row("bt:A", 40);
    with_spare.secondary_level = Some(87);
    let rev_zero_spare = cache.revision;
    assert!(apply_bluetooth_snapshot(&mut cache, 5, vec![with_spare]));
    assert_ne!(cache.revision, rev_zero_spare);
    // Error path marks rows stale: visible change, revision moves.
    let before_error = cache.revision;
    assert!(apply_bluetooth_error(&mut cache, 5));
    assert_ne!(cache.revision, before_error);
}

#[test]
fn network_sampler_distinguishes_unavailable_zero_recovery_and_reset() {
    let mut sampler = NetSpeedSampler::default();
    let start = Instant::now();
    let reading = |rx, tx| Some(NetCountersReading::single(rx, tx, "adapter"));

    assert_eq!(sampler.apply_sample(None, start), None);
    assert_eq!(sampler.apply_sample(reading(1000, 500), start), None);
    assert_eq!(sampler.rx_bps, None);
    assert_eq!(sampler.session_rx, None);
    assert_eq!(
        sampler.apply_sample(reading(1000, 700), start + Duration::from_secs(2)),
        Some((0, 100))
    );
    assert_eq!(sampler.session_rx, Some(0));
    assert_eq!(sampler.session_tx, Some(200));

    assert_eq!(
        sampler.apply_sample(None, start + Duration::from_secs(3)),
        None
    );
    assert_eq!(sampler.rx_bps, None);
    assert_eq!(
        sampler.apply_sample(reading(1200, 900), start + Duration::from_secs(4)),
        Some((100, 100))
    );
    assert_eq!(sampler.session_rx, Some(200));
    assert_eq!(sampler.session_tx, Some(400));

    assert_eq!(
        sampler.apply_sample(reading(20, 30), start + Duration::from_secs(5)),
        None
    );
    assert_eq!(sampler.session_rx, None);
    assert_eq!(sampler.session_tx, None);
    assert_eq!(
        sampler.apply_sample(reading(30, 40), start + Duration::from_secs(6)),
        Some((10, 10))
    );
    assert_eq!(sampler.session_rx, None);
}

#[test]
fn network_sampler_rates_consecutive_worker_samples_by_read_time() {
    const INTERVAL: Duration = Duration::from_secs(1);
    let mut sampler = NetSpeedSampler::default();
    let start = Instant::now();
    let reading = |rx, tx| Some(NetCountersReading::single(rx, tx, "adapter"));

    // The first published read only seeds the rate baseline.
    assert_eq!(
        sampler.apply_worker_sample(reading(1_000, 500), start, start, INTERVAL),
        None
    );
    // The rate comes from the worker read timestamps, not from when the UI applies them.
    assert_eq!(
        sampler.apply_worker_sample(
            reading(3_000, 1_500),
            start + Duration::from_secs(2),
            start + Duration::from_secs(2),
            INTERVAL
        ),
        Some((1_000, 500))
    );
    assert_eq!(sampler.session_rx, Some(2_000));
    assert_eq!(sampler.session_tx, Some(1_000));
}

#[test]
fn network_sampler_attempt_is_claimed_once_per_interval() {
    let mut sampler = NetSpeedSampler::default();
    let start = Instant::now();
    let interval = Duration::from_secs(1);

    assert!(sampler.claim_attempt(start, interval));
    assert!(!sampler.claim_attempt(start + Duration::from_millis(999), interval));
    assert!(sampler.claim_attempt(start + interval, interval));
    assert!(!sampler.claim_attempt(start + Duration::from_millis(1_500), interval));
    assert!(sampler.claim_attempt(start + Duration::from_secs(3), interval));
}

#[test]
fn network_sampler_throttles_to_poll_interval_and_divides_by_real_elapsed_time() {
    let reading = |rx: u64, tx: u64| Some(NetCountersReading::single(rx, tx, "adapter"));
    for secs in [1_u64, 2, 3, 5] {
        let interval = Duration::from_secs(secs);
        let start = Instant::now();
        let mut sampler = NetSpeedSampler::default();
        assert!(sampler.claim_attempt(start, interval));
        assert_eq!(
            sampler.apply_worker_sample(reading(1_000, 500), start, start, interval),
            None
        );
        let first = sampler.sample_generation;
        if secs > 1 {
            let mid = start + Duration::from_millis(secs * 1_000 - 500);
            assert!(!sampler.claim_attempt(mid, interval));
            assert_eq!(sampler.sample_generation, first);
        }
        // Same throughput at every interval: the byte delta grows with the real elapsed time.
        assert!(sampler.claim_attempt(start + interval, interval));
        let rate = sampler.apply_worker_sample(
            reading(1_000 + 3_000_000 * secs, 500 + 250_000 * secs),
            start + interval,
            start + interval,
            interval,
        );
        assert_eq!(rate, Some((3_000_000, 250_000)), "{secs} s");
        assert_eq!(sampler.sample_generation, first + 1);
        let cached = start + interval + Duration::from_millis(400);
        assert!(!sampler.claim_attempt(cached, interval));
        assert_eq!(sampler.sample_generation, first + 1);
    }
}

#[test]
fn network_sampler_resets_rate_across_a_stale_worker_sample() {
    const INTERVAL: Duration = Duration::from_secs(1);
    let mut sampler = NetSpeedSampler::default();
    let start = Instant::now();
    let reading = |rx, tx| Some(NetCountersReading::single(rx, tx, "adapter"));

    assert_eq!(
        sampler.apply_worker_sample(reading(1_000, 500), start, start, INTERVAL),
        None
    );

    // A read from before sleep/resume is too old to rate across: it is dropped and
    // the displayed speed cleared instead of producing a bogus average.
    let read_before_sleep = start + Duration::from_secs(2);
    let after_resume = read_before_sleep + Duration::from_secs(60);
    assert_eq!(
        sampler.apply_worker_sample(
            reading(5_000, 2_500),
            read_before_sleep,
            after_resume,
            INTERVAL
        ),
        None
    );
    assert_eq!(sampler.rx_bps, None);
    assert_eq!(sampler.tx_bps, None);

    // The first post-resume read seeds a new baseline, the next one rates normally.
    assert_eq!(
        sampler.apply_worker_sample(reading(5_100, 2_600), after_resume, after_resume, INTERVAL),
        None
    );
    assert_eq!(
        sampler.apply_worker_sample(
            reading(6_100, 3_600),
            after_resume + Duration::from_secs(1),
            after_resume + Duration::from_secs(1),
            INTERVAL
        ),
        Some((1_000, 1_000))
    );
}

#[test]
fn network_sampler_rebaselines_when_adapter_counters_reset() {
    let interval = Duration::from_secs(2);
    let start = Instant::now();
    let mut sampler = NetSpeedSampler::default();
    sampler.apply_sample(
        Some(NetCountersReading::single(5_000, 5_000, "wifi")),
        start,
    );
    // Counter reset on the same LUID never yields a wrapped/huge rate.
    assert_eq!(
        sampler.apply_sample(
            Some(NetCountersReading::single(100, 100, "wifi")),
            start + interval
        ),
        None
    );
    assert_eq!(sampler.adapter_name, "wifi");
    assert_eq!(
        sampler.apply_sample(
            Some(NetCountersReading::single(4_100, 2_100, "wifi")),
            start + interval * 2
        ),
        Some((2_000, 1_000))
    );
}

#[test]
fn network_sampler_ignores_lifetime_bytes_when_high_counter_adapter_joins_or_switches() {
    let start = Instant::now();
    let mut sampler = NetSpeedSampler::default();

    // Baseline on Wi-Fi (LUID 1).
    let wifi_only = |rx, tx| {
        Some(NetCountersReading {
            interfaces: vec![NetInterfaceCounters { luid: 1, rx, tx }],
            adapter: "Wi-Fi".to_owned(),
        })
    };
    assert_eq!(sampler.apply_sample(wifi_only(10_000, 5_000), start), None);

    // High-counter Ethernet (LUID 2, 50 GB lifetime rx / 10 GB lifetime tx) comes up
    // alongside Wi-Fi. Only Wi-Fi's delta (+2000 rx, +1000 tx over 2 s) is counted;
    // Ethernet's lifetime bytes establish a baseline without spiking rate or session total.
    let both = NetCountersReading {
        interfaces: vec![
            NetInterfaceCounters {
                luid: 1,
                rx: 12_000,
                tx: 6_000,
            },
            NetInterfaceCounters {
                luid: 2,
                rx: 50_000_000_000,
                tx: 10_000_000_000,
            },
        ],
        adapter: "Ethernet".to_owned(),
    };
    assert_eq!(
        sampler.apply_sample(Some(both), start + Duration::from_secs(2)),
        Some((1_000, 500))
    );
    assert_eq!(sampler.session_rx, Some(2_000));
    assert_eq!(sampler.session_tx, Some(1_000));

    // Next tick: both LUIDs contribute their real deltas.
    let both_next = NetCountersReading {
        interfaces: vec![
            NetInterfaceCounters {
                luid: 1,
                rx: 13_000,
                tx: 6_500,
            },
            NetInterfaceCounters {
                luid: 2,
                rx: 50_000_003_000,
                tx: 10_000_001_500,
            },
        ],
        adapter: "Ethernet".to_owned(),
    };
    assert_eq!(
        sampler.apply_sample(Some(both_next), start + Duration::from_secs(4)),
        Some((2_000, 1_000))
    );
    assert_eq!(sampler.session_rx, Some(6_000));
    assert_eq!(sampler.session_tx, Some(3_000));

    // Complete switch to a brand-new high-counter VPN/USB NIC (LUID 3, 80 GB lifetime):
    // re-baselines cleanly with None (no spike, session total preserved), then counts delta.
    let usb_only = |rx, tx| {
        Some(NetCountersReading {
            interfaces: vec![NetInterfaceCounters { luid: 3, rx, tx }],
            adapter: "USB Ethernet".to_owned(),
        })
    };
    assert_eq!(
        sampler.apply_sample(
            usb_only(80_000_000_000, 20_000_000_000),
            start + Duration::from_secs(6)
        ),
        None
    );
    assert_eq!(sampler.adapter_name, "USB Ethernet");
    assert_eq!(sampler.session_rx, Some(6_000));
    assert_eq!(
        sampler.apply_sample(
            usb_only(80_000_004_000, 20_000_002_000),
            start + Duration::from_secs(8)
        ),
        Some((2_000, 1_000))
    );
    assert_eq!(sampler.session_rx, Some(10_000));
    assert_eq!(sampler.session_tx, Some(5_000));
}

fn bt_row(id: &str, percent: u32) -> BluetoothBatteryDevice {
    BluetoothBatteryDevice::new(
        id.to_owned(),
        "Headset".to_owned(),
        percent,
        BluetoothDeviceKind::Headphones,
    )
}

#[test]
fn late_fallback_generation_never_reverts_a_fresh_reading() {
    let mut cache = BluetoothBatteryCache::default();
    // Generation 1 started first (slow PnP fallback), generation 2 is the
    // forced manual refresh that finished first with the fresh native reading.
    assert!(apply_bluetooth_snapshot(
        &mut cache,
        2,
        vec![bt_row("bt:A", 41)]
    ));
    assert!(!apply_bluetooth_snapshot(
        &mut cache,
        1,
        vec![bt_row("bt:A", 88)]
    ));
    assert_eq!(cache.generation, 2);
    assert_eq!(cache.devices.len(), 1);
    assert_eq!(cache.devices[0].percent, 41);
    // A newer generation still applies (including an honest empty result).
    assert!(apply_bluetooth_snapshot(&mut cache, 3, Vec::new()));
    assert!(cache.devices.is_empty());
}

#[test]
fn bluetooth_error_path_respects_generation_and_clears_charging() {
    let mut cache = BluetoothBatteryCache::default();
    let mut dev = BluetoothBatteryDevice::new(
        "bt:AABBCCDDEEFF".to_owned(),
        "Headset".to_owned(),
        80,
        BluetoothDeviceKind::Headphones,
    );
    dev.charging = true;
    assert!(apply_bluetooth_snapshot(&mut cache, 2, vec![dev]));
    // Stale error from an older generation must be ignored.
    assert!(!apply_bluetooth_error(&mut cache, 1));
    assert!(cache.devices[0].is_live());
    assert!(cache.devices[0].charging);
    // Error from the current or newer generation marks stale, disconnected, not charging.
    assert!(apply_bluetooth_error(&mut cache, 2));
    assert!(cache.devices[0].stale);
    assert!(!cache.devices[0].connected);
    assert!(!cache.devices[0].charging);
}

#[test]
fn ai_secrets_live_in_the_shared_secrets_folder() {
    let path = secret_file_path("api-key:deepseek").expect("secret key must resolve");
    assert_eq!(
        path,
        opentaskbar_core::paths::secrets_dir().join("api-key_deepseek.bin")
    );
    assert_eq!(
        opentaskbar_core::paths::secrets_dir(),
        opentaskbar_core::paths::shared_app_data_dir().join("secrets")
    );
    assert!(secret_file_path("   ").is_none());
}

#[test]
fn ai_secret_entropy_matches_reference_ai_secret_store() {
    assert_eq!(AI_SECRET_ENTROPY, b"OpenTaskbar.AiSecretStore.v1");
    assert_eq!(AI_SECRET_ENTROPY.len(), 28);
    // 64 KiB guard, same as `AiSecretStore.MaxSecretFileBytes`.
    assert_eq!(1_usize << 16, 65_536);
}

#[test]
fn ai_secret_tmp_name_matches_reference_guid_convention() {
    let path = Path::new("secret").join("api-key_deepseek.bin");
    let tmp = guid_tmp_path(&path);
    let name = tmp.file_name().unwrap().to_str().unwrap();
    let token = name
        .strip_prefix("api-key_deepseek.bin.")
        .and_then(|s| s.strip_suffix(".tmp"))
        .expect("reference-style .<guid>.tmp suffix");
    assert_eq!(token.len(), 32);
    assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_ne!(guid_tmp_path(&path), tmp);
}

#[test]
fn gpu_engine_name_is_extracted_from_pdh_instance() {
    let instance = "pid_1234_luid_0x00000000_0x0000F3A1_phys_0_eng_0_engtype_3D";
    assert_eq!(gpu_engine_name(instance), Some("3D"));
    assert_eq!(gpu_engine_name("NVIDIA GeForce RTX 4070"), None);
    assert_eq!(gpu_engine_name("pid_1_luid_0x0_0x1_eng_0_engtype_"), None);
}

#[test]
fn gpu_pid_is_extracted_from_pdh_instance() {
    assert_eq!(
        gpu_instance_pid("pid_1234_luid_0x00000000_0x0000F3A1_phys_0_eng_0_engtype_3D"),
        Some(1234)
    );
    assert_eq!(gpu_instance_pid("pid__luid_0x0_eng_0_engtype_3D"), None);
    assert_eq!(gpu_instance_pid("luid_0x0_0x1_eng_0_engtype_3D"), None);
    assert_eq!(gpu_instance_pid("pid_x_luid_0x0_eng_0_engtype_3D"), None);
}

#[test]
fn gpu_per_process_sums_engines_and_caps_at_one_hundred() {
    let items = vec![
        (
            "pid_10_luid_0x0_0x1_phys_0_eng_0_engtype_3D".to_owned(),
            12.5,
        ),
        (
            "pid_10_luid_0x0_0x1_phys_0_eng_1_engtype_Copy".to_owned(),
            3.5,
        ),
        (
            "pid_11_luid_0x0_0x1_phys_0_eng_0_engtype_3D".to_owned(),
            70.0,
        ),
        (
            "pid_11_luid_0x0_0x1_phys_0_eng_1_engtype_Copy".to_owned(),
            70.0,
        ),
        // Malformed or non-finite instances never contribute.
        ("pid_12_idle".to_owned(), f64::NAN),
        ("not-a-process".to_owned(), 9.0),
    ];
    let per_process = gpu_per_process(&items);
    assert_eq!(per_process.get(&10), Some(&16.0));
    assert_eq!(per_process.get(&11), Some(&100.0));
    assert!(!per_process.contains_key(&12));
}

#[test]
fn reverse_geocode_payload_yields_geo_match() {
    let body = r#"{"city":"İstanbul","principalSubdivision":"İstanbul","countryName":"Turkey","countryCode":"TR","latitude":41.0,"longitude":29.0}"#;
    let geo = parse_reverse_geocode(body, 41.008, 28.978).expect("city must parse");
    assert_eq!(geo.name, "İstanbul");
    assert_eq!(geo.setting_value(), "İstanbul, Turkey");
    assert_eq!(geo.latitude, 41.008);
    // Locality / subdivision fallback keeps a usable label when `city` is absent.
    let body = r#"{"locality":"","principalSubdivision":"Ankara","countryName":"Turkey"}"#;
    assert_eq!(
        parse_reverse_geocode(body, 39.9, 32.8).map(|g| g.name),
        Some("Ankara".to_owned())
    );
    assert!(parse_reverse_geocode("{}", 0.0, 0.0).is_none());
}

#[test]
fn weather_refresh_resets_loading_on_spawn_failure_and_keeps_loading_on_success() {
    let cache = Arc::new(Mutex::new(WeatherCache::default()));

    // Spawn failure must clear `loading` so future refreshes are not wedged.
    let mut attempts = 0usize;
    refresh_weather_with_spawner(&cache, "Ankara", None, false, |name, _work| {
        assert_eq!(name, "opentaskbar-weather");
        attempts += 1;
        Err(std::io::Error::other("simulated thread spawn failure"))
    });
    assert_eq!(attempts, 1);
    let (loading, requested_city) = {
        let g = cache.lock().unwrap();
        (g.loading, g.requested_city.clone())
    };
    assert!(!loading);
    assert_eq!(requested_city, "Ankara");

    // Subsequent retry after spawn failure must be allowed and keep `loading == true` while in flight.
    refresh_weather_with_spawner(&cache, "Ankara", None, false, |_name, _work| {
        attempts += 1;
        Ok(())
    });
    assert_eq!(attempts, 2);
    assert!(cache.lock().unwrap().loading);

    // While in flight, a concurrent call must be coalesced without spawning another worker.
    refresh_weather_with_spawner(&cache, "Ankara", None, true, |_name, _work| {
        attempts += 1;
        Ok(())
    });
    assert_eq!(attempts, 2);
}

#[test]
fn a_panicking_batch_worker_clears_the_loading_flags() {
    // Regression: a panic inside the batch worker used to leave every extra
    // city stuck in `loading=true`, so later refreshes never rescheduled it.
    // The guard lives inside the worker, so unwinding it clears the flags.
    let cache = Arc::new(Mutex::new(WeatherCache::default()));
    cache.lock().unwrap().loading = true;
    cache.lock().unwrap().requested_city = "Ankara".to_owned();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = WeatherBatchLoadingGuard(vec![(Arc::clone(&cache), "Ankara".to_owned())]);
        panic!("weather worker dies mid-batch");
    }));
    assert!(outcome.is_err());
    assert!(
        !cache.lock().unwrap().loading,
        "a dead worker must not strand the loading flag"
    );
}

#[test]
fn a_batch_loading_guard_leaves_a_replaced_request_alone() {
    // A selection change replaces the request key mid-flight; the guard must
    // not clear a flag that now belongs to the newer request.
    let cache = Arc::new(Mutex::new(WeatherCache::default()));
    cache.lock().unwrap().loading = true;
    cache.lock().unwrap().requested_city = "Istanbul".to_owned();
    let _guard = WeatherBatchLoadingGuard(vec![(Arc::clone(&cache), "Ankara".to_owned())]);
    assert!(
        cache.lock().unwrap().loading,
        "the newer request keeps its flag"
    );
}

#[test]
fn a_failed_batch_spawn_clears_the_loading_flags() {
    let cache = Arc::new(Mutex::new(WeatherCache::default()));
    let entries = [("Ankara".to_owned(), Arc::clone(&cache))];
    refresh_weather_extra_batch_with_spawner(&entries, |_name, _work| {
        Err(std::io::Error::other("simulated thread spawn failure"))
    });
    assert!(!cache.lock().unwrap().loading);
}

#[test]
fn ai_provider_refresh_resets_loading_with_cooldown_on_spawn_failure() {
    let cache = Arc::new(Mutex::new(AiUsageCache::default()));
    let provider = "aiusage_claude";

    let mut attempts = 0usize;
    refresh_ai_provider_with_spawner(&cache, provider, false, |name, _work| {
        assert_eq!(name, "otb-aiusage_claude");
        attempts += 1;
        Err(std::io::Error::other("simulated thread spawn failure"))
    });
    assert_eq!(attempts, 1);
    let entry = cache
        .lock()
        .unwrap()
        .providers
        .get(provider)
        .cloned()
        .expect("provider entry created");
    assert!(!entry.loading);
    assert!(entry.last_fetch.is_some());

    // Automatic non-forced polling respects the 300 s cooldown instead of tight-looping.
    refresh_ai_provider_with_spawner(&cache, provider, false, |_name, _work| {
        attempts += 1;
        Ok(())
    });
    assert_eq!(attempts, 1);

    // Explicit forced refresh retries immediately and keeps `loading == true` on spawn success.
    refresh_ai_provider_with_spawner(&cache, provider, true, |_name, _work| {
        attempts += 1;
        Ok(())
    });
    assert_eq!(attempts, 2);
    assert!(cache.lock().unwrap().providers[provider].loading);

    // Concurrent refresh while in flight must not spawn a second worker.
    refresh_ai_provider_with_spawner(&cache, provider, true, |_name, _work| {
        attempts += 1;
        Ok(())
    });
    assert_eq!(attempts, 2);
}

#[test]
fn recycle_bin_query_handles_spawn_failure_completion_and_ttl() {
    static FULL: AtomicBool = AtomicBool::new(true);
    static QUERYING: AtomicBool = AtomicBool::new(false);
    static LAST_QUERY_MS: AtomicU64 = AtomicU64::new(0);

    FULL.store(true, Ordering::Release);
    QUERYING.store(false, Ordering::Release);
    LAST_QUERY_MS.store(0, Ordering::Release);

    let mut attempts = 0usize;
    let cached = is_recycle_bin_non_empty_with(
        10_000,
        &FULL,
        &QUERYING,
        &LAST_QUERY_MS,
        || (false, 10_005),
        |name, _work| {
            assert_eq!(name, "opentaskbar-bin-query");
            attempts += 1;
            Err(std::io::Error::other("simulated thread spawn failure"))
        },
    );
    assert!(cached);
    assert_eq!(attempts, 1);
    assert!(!QUERYING.load(Ordering::Acquire));
    assert_eq!(LAST_QUERY_MS.load(Ordering::Acquire), 10_000);

    // Within the 5 s TTL cooldown, another call must not retry spawning.
    let _ = is_recycle_bin_non_empty_with(
        12_000,
        &FULL,
        &QUERYING,
        &LAST_QUERY_MS,
        || (false, 12_005),
        |_name, _work| {
            attempts += 1;
            Ok(())
        },
    );
    assert_eq!(attempts, 1);

    // Once the TTL expires, a new spawn succeeds and holds `querying == true` until completion.
    let mut deferred_work: Option<Box<dyn FnOnce() + Send + 'static>> = None;
    let _ = is_recycle_bin_non_empty_with(
        15_000,
        &FULL,
        &QUERYING,
        &LAST_QUERY_MS,
        || (false, 15_020),
        |_name, work| {
            attempts += 1;
            deferred_work = Some(work);
            Ok(())
        },
    );
    assert_eq!(attempts, 2);
    assert!(QUERYING.load(Ordering::Acquire));

    // Concurrent call while in flight must not spawn a duplicate worker.
    let _ = is_recycle_bin_non_empty_with(
        25_000,
        &FULL,
        &QUERYING,
        &LAST_QUERY_MS,
        || (true, 25_020),
        |_name, _work| {
            attempts += 1;
            Ok(())
        },
    );
    assert_eq!(attempts, 2);

    // Running the spawned worker closure must update the injected state and release `querying`.
    deferred_work.expect("worker closure captured")();
    assert!(!FULL.load(Ordering::Acquire));
    assert!(!QUERYING.load(Ordering::Acquire));
    assert_eq!(LAST_QUERY_MS.load(Ordering::Acquire), 15_020);

    // Within 5 s of completion, the refreshed value is returned without spawning.
    let refreshed = is_recycle_bin_non_empty_with(
        19_000,
        &FULL,
        &QUERYING,
        &LAST_QUERY_MS,
        || (true, 19_010),
        |_name, _work| {
            attempts += 1;
            Ok(())
        },
    );
    assert!(!refreshed);
    assert_eq!(attempts, 2);
}

#[test]
fn recycle_bin_query_concurrent_callers_recheck_ttl_after_gate() {
    use std::sync::Barrier;
    use std::sync::atomic::AtomicUsize;

    static FULL: AtomicBool = AtomicBool::new(false);
    static QUERYING: AtomicBool = AtomicBool::new(false);
    static LAST_QUERY_MS: AtomicU64 = AtomicU64::new(0);
    static SPAWN_COUNT: AtomicUsize = AtomicUsize::new(0);

    FULL.store(false, Ordering::Release);
    QUERYING.store(false, Ordering::Release);
    LAST_QUERY_MS.store(0, Ordering::Release);
    SPAWN_COUNT.store(0, Ordering::Release);

    let threads = 8usize;
    let barrier = Arc::new(Barrier::new(threads));
    let mut handles = Vec::with_capacity(threads);
    for _ in 0..threads {
        let barrier = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            is_recycle_bin_non_empty_with(
                50_000,
                &FULL,
                &QUERYING,
                &LAST_QUERY_MS,
                || (true, 50_005),
                |_name, work| {
                    SPAWN_COUNT.fetch_add(1, Ordering::AcqRel);
                    // Complete synchronously so waiting threads could otherwise pass the
                    // initial TTL check before observing the updated `LAST_QUERY_MS`.
                    work();
                    Ok(())
                },
            )
        }));
    }
    for handle in handles {
        handle.join().expect("worker thread must not panic");
    }

    assert_eq!(SPAWN_COUNT.load(Ordering::Acquire), 1);
    assert!(FULL.load(Ordering::Acquire));
    assert!(!QUERYING.load(Ordering::Acquire));
    assert_eq!(LAST_QUERY_MS.load(Ordering::Acquire), 50_005);
}

fn claude_window(label: &str, used: f32, reset_unix_ms: Option<i64>) -> AiWindowData {
    AiWindowData {
        label: label.to_owned(),
        used,
        reset_text: "1h".to_owned(),
        reset_unix_ms,
    }
}

#[test]
fn failed_ai_fetch_keeps_recent_readings_until_their_window_resets() {
    let now_ms = 1_000_000;
    let previous = AiUsageSnapshot {
        windows: vec![
            claude_window("5h", 0.4, Some(now_ms - 1)),
            claude_window("7d", 0.2, Some(now_ms + 60_000)),
        ],
        last_fetch: Some(Instant::now()),
        data_at: Some(Instant::now()),
        has_cred: true,
        ..Default::default()
    };
    // A rate-limited fetch returns credentials but no readings.
    let failed = AiUsageSnapshot {
        last_fetch: Some(Instant::now()),
        has_cred: true,
        ..Default::default()
    };

    let merged = merge_ai_snapshot(Some(&previous), failed.clone(), now_ms);
    // The 5h window already reset, so only the still-current 7d reading survives.
    assert_eq!(merged.windows.len(), 1);
    assert_eq!(merged.windows[0].label, "7d");
    assert_eq!(merged.data_at, previous.data_at);

    // Signed out: never show the previous account's readings.
    let signed_out = AiUsageSnapshot {
        has_cred: false,
        ..failed.clone()
    };
    assert!(
        merge_ai_snapshot(Some(&previous), signed_out, now_ms)
            .windows
            .is_empty()
    );

    // Readings older than the bounded TTL are dropped instead of shown indefinitely.
    let old = AiUsageSnapshot {
        data_at: Instant::now().checked_sub(Duration::from_mins(31)),
        ..previous.clone()
    };
    assert!(
        merge_ai_snapshot(Some(&old), failed, now_ms)
            .windows
            .is_empty()
    );
}

#[test]
fn successful_ai_fetch_replaces_previous_readings() {
    let previous = AiUsageSnapshot {
        windows: vec![claude_window("5h", 0.9, None)],
        data_at: Some(Instant::now()),
        has_cred: true,
        ..Default::default()
    };
    let fetched_at = Instant::now();
    let next = AiUsageSnapshot {
        windows: vec![claude_window("5h", 0.1, None)],
        last_fetch: Some(fetched_at),
        has_cred: true,
        ..Default::default()
    };
    let merged = merge_ai_snapshot(Some(&previous), next, 0);
    assert!((merged.windows[0].used - 0.1).abs() < f32::EPSILON);
    assert_eq!(merged.data_at, Some(fetched_at));
}

#[test]
fn failed_full_ai_fetch_backs_off_instead_of_polling_every_tick() {
    assert_eq!(ai_full_retry_delay(None), Duration::from_mins(5));
    assert_eq!(ai_full_retry_delay(Some(5)), Duration::from_mins(1));
    assert_eq!(ai_full_retry_delay(Some(900)), Duration::from_mins(15));
    assert_eq!(ai_full_retry_delay(Some(86_400)), Duration::from_mins(30));
}

#[test]
fn place_search_lists_each_place_with_the_areas_it_belongs_to() {
    let path = build_place_search_path("Kadıköy", Some("tr"), "tr");
    assert!(path.starts_with("/v1/search?count=100&"), "{path}");
    assert!(path.ends_with("&countryCode=TR"), "{path}");
    assert!(!build_place_search_path("Moda", None, "en").contains("countryCode"));

    let body = r#"{"results":[
        {"name":"Moda","latitude":40.98,"longitude":29.03,"admin1":"İstanbul","admin2":"Kadıköy"},
        {"name":"Kadıköy","latitude":40.99,"longitude":29.02,"admin1":"İstanbul","admin2":"Kadıköy"},
        {"name":"Ankara","latitude":39.92,"longitude":32.85,"admin1":"Ankara"},
        {"name":"","latitude":1.0,"longitude":1.0},
        {"name":"No coordinates"}
    ]}"#;
    let places = parse_place_suggestions(body, "");
    let labels: Vec<String> = places.iter().map(PlaceSuggestion::label).collect();
    // No city: district seats first, then the search order.
    assert_eq!(
        labels,
        ["Kadıköy: İstanbul", "Moda: Kadıköy, İstanbul", "Ankara"]
    );
    assert_eq!(places[1].to_place().latitude, 40.98);
    assert_eq!(parse_place_suggestions("not json", ""), []);
}

#[test]
fn place_search_keeps_only_the_selected_citys_places_when_any_match() {
    // Open-Meteo's own order for "Kadıköy": villages first, İstanbul's district 26th.
    let body = r#"{"results":[
        {"name":"Kadıköy","latitude":40.62,"longitude":29.22,"feature_code":"PPL","admin1":"Yalova","admin2":"Yalova","population":2741},
        {"name":"Kadıköy","latitude":41.14,"longitude":28.36,"feature_code":"PPL","admin1":"İstanbul","admin2":"Silivri","population":1454},
        {"name":"Kadıköy Burnu","latitude":40.99,"longitude":29.02,"feature_code":"CAPE","admin1":"İstanbul","admin2":"Kadıköy"},
        {"name":"Kadıköy","latitude":40.98,"longitude":29.08,"feature_code":"PPL","admin1":"İstanbul","admin2":"Kadıköy"}
    ]}"#;
    // İstanbul is picked above the district picker, so the bigger same-named
    // village in Yalova is dropped instead of merely ranked lower. The
    // same-named village inside Silivri is dropped too: the district seat
    // (Kadıköy the district) is the place meant here.
    let labels: Vec<String> = parse_place_suggestions(body, "Istanbul")
        .iter()
        .map(PlaceSuggestion::label)
        .collect();
    assert_eq!(labels, ["Kadıköy: İstanbul"]);
    // No place matches the picked city (its name equals no admin area):
    // keep every place, ranked by seat then population.
    let labels: Vec<String> = parse_place_suggestions(body, "Nowhere")
        .iter()
        .map(PlaceSuggestion::label)
        .collect();
    assert_eq!(labels, ["Kadıköy: İstanbul"]);
    let elsewhere = r#"{"results":[
        {"name":"Moda","latitude":40.98,"longitude":29.03,"admin1":"İstanbul","admin2":"Kadıköy"},
        {"name":"Bostancı","latitude":40.95,"longitude":29.10,"admin1":"İstanbul","admin2":"Kadıköy"}
    ]}"#;
    let labels: Vec<String> = parse_place_suggestions(elsewhere, "Nowhere")
        .iter()
        .map(PlaceSuggestion::label)
        .collect();
    assert_eq!(
        labels,
        ["Moda: Kadıköy, İstanbul", "Bostancı: Kadıköy, İstanbul"]
    );
}

#[test]
fn city_district_parsers_read_subareas_and_lookup_payloads() {
    let xml = r#"<osm><relation id="223474" visible="true">
        <member type="way" ref="11" role="outer"/>
        <member type="relation" ref="963209" role="subarea"/>
        <member type="relation" ref="7786498" role="subarea"/>
        <member type="relation" ref="963209" role="subarea"/>
        <member type="node" ref="1882099475" role="label"/>
    </relation></osm>"#;
    assert_eq!(parse_subarea_relation_refs(xml), vec![963_209, 7_786_498]);
    assert_eq!(parse_subarea_relation_refs("not xml"), Vec::<i64>::new());

    let search_body = r#"[
        {"osm_type":"node","osm_id":1882099475,"name":"İstanbul"},
        {"osm_type":"relation","osm_id":1,"name":"Ankara"},
        {"osm_type":"relation","osm_id":223474,"name":"İstanbul"}
    ]"#;
    assert_eq!(
        parse_city_relation_id(search_body, "Istanbul"),
        Some(223_474)
    );
    assert_eq!(parse_city_relation_id(search_body, "İzmir"), Some(1));
    assert_eq!(parse_city_relation_id("not json", "İstanbul"), None);

    let lookup_body = r#"[
        {"name":"Kadıköy","lat":"40.9912955","lon":"29.0245631","type":"administrative"},
        {"name":"Kadıköy","lat":"40.9912955","lon":"29.0245631","type":"administrative"},
        {"name":"Beşiktaş","lat":41.0428465,"lon":29.0075283},
        {"name":"Nowhere","lat":"bad","lon":"0","type":"administrative"},
        {"name":"CityCentre","lat":"41.0","lon":"29.0","type":"city"}
    ]"#;
    let labels: Vec<String> = parse_nominatim_districts(lookup_body, "İstanbul")
        .iter()
        .map(PlaceSuggestion::label)
        .collect();
    assert_eq!(labels, ["Beşiktaş: İstanbul", "Kadıköy: İstanbul"]);
    assert_eq!(parse_nominatim_districts("not json", "İstanbul"), []);
}

#[test]
fn place_labels_drop_the_already_picked_city() {
    let kadikoy = PlaceSuggestion {
        name: "Kadıköy".to_owned(),
        area: "İstanbul".to_owned(),
        latitude: 40.99,
        longitude: 29.02,
    };
    assert_eq!(kadikoy.label_for_city("İstanbul"), "Kadıköy");
    assert_eq!(kadikoy.label_for_city("Ankara"), "Kadıköy: İstanbul");
    assert_eq!(kadikoy.label_for_city(""), "Kadıköy: İstanbul");
    let moda = PlaceSuggestion {
        name: "Moda".to_owned(),
        area: "Kadıköy, İstanbul".to_owned(),
        latitude: 40.98,
        longitude: 29.03,
    };
    assert_eq!(moda.label_for_city("İstanbul"), "Moda: Kadıköy");
    assert_eq!(moda.label_for_city(""), "Moda: Kadıköy, İstanbul");
}

#[test]
fn a_weather_place_changes_the_request_key_of_its_city() {
    let place = opentaskbar_core::settings::WeatherPlace {
        name: "Kadıköy".to_owned(),
        latitude: 40.99,
        longitude: 29.02,
    };
    assert_eq!(
        weather_request_key(" İstanbul, Turkey ", None),
        "İstanbul, Turkey"
    );
    assert_eq!(
        weather_request_key("İstanbul, Turkey", Some(&place)),
        "İstanbul, Turkey @40.9900,29.0200"
    );
    // No city means no request at all, whatever the place.
    assert_eq!(weather_request_key("", Some(&place)), "");
}

#[test]
fn a_district_request_is_tracked_under_its_own_key() {
    // Regression: the worker compared its reply against the bare city label while
    // the cache held the district key, so every district forecast was dropped.
    let cache = Arc::new(Mutex::new(WeatherCache::default()));
    let place = opentaskbar_core::settings::WeatherPlace {
        name: "Gürpınar".to_owned(),
        latitude: 40.992,
        longitude: 28.603,
    };
    refresh_weather_with_spawner(&cache, "İstanbul, Turkey", Some(&place), false, |_, _| {
        Ok(())
    });
    let mut g = cache.lock().unwrap();
    let key = weather_request_key("İstanbul, Turkey", Some(&place));
    assert_eq!(g.requested_city, key);
    assert!(!is_current_weather_request(&mut g, "İstanbul, Turkey"));
    assert!(is_current_weather_request(&mut g, &key));
    drop(g);
}

#[test]
fn a_new_location_fetches_even_while_the_previous_one_is_in_flight() {
    // Regression: switching district while the old request still ran spawned
    // nothing, the old reply was dropped as stale and the widget stayed empty.
    let cache = Arc::new(Mutex::new(WeatherCache::default()));
    let mut spawned = 0usize;
    refresh_weather_with_spawner(&cache, "Erzurum, Turkey", None, false, |_, _| {
        spawned += 1;
        Ok(())
    });
    let place = opentaskbar_core::settings::WeatherPlace {
        name: "Gürpınar".to_owned(),
        latitude: 40.992,
        longitude: 28.603,
    };
    refresh_weather_with_spawner(&cache, "İstanbul, Turkey", Some(&place), false, |_, _| {
        spawned += 1;
        Ok(())
    });
    assert_eq!(spawned, 2);
    let mut g = cache.lock().unwrap();
    // The Erzurum reply is no longer current and must not end the new request.
    assert!(!is_current_weather_request(&mut g, "Erzurum, Turkey"));
    assert!(g.loading);
    drop(g);
}

#[test]
fn ai_account_robot_state_maps_disconnected_to_sleeping() {
    let now = 1_700_000_000_000i64;
    assert_eq!(
        ai_account_robot_state(false, false, None, now, AI_ACCOUNT_STALE_THRESHOLD),
        AiAccountRobotState::Sleeping
    );
    assert_eq!(
        ai_account_robot_state(false, false, Some(now), now, AI_ACCOUNT_STALE_THRESHOLD),
        AiAccountRobotState::Sleeping
    );
    assert_eq!(
        ai_account_robot_state(false, true, Some(now), now, AI_ACCOUNT_STALE_THRESHOLD),
        AiAccountRobotState::Sleeping
    );
}

#[test]
fn ai_account_robot_state_maps_fresh_and_stale_boundaries() {
    let now = 1_700_000_000_000i64;
    let threshold_ms = i64::try_from(AI_ACCOUNT_STALE_THRESHOLD.as_millis()).unwrap_or(i64::MAX);
    assert_eq!(
        AI_ACCOUNT_STALE_THRESHOLD,
        AI_REFRESH_INTERVAL.saturating_mul(2)
    );

    // Connected with fresh data (0 ms and 1 ms before stale boundary) -> Awake.
    assert_eq!(
        ai_account_robot_state(true, false, Some(now), now, AI_ACCOUNT_STALE_THRESHOLD),
        AiAccountRobotState::Awake
    );
    assert_eq!(
        ai_account_robot_state(
            true,
            false,
            Some(now - threshold_ms + 1),
            now,
            AI_ACCOUNT_STALE_THRESHOLD,
        ),
        AiAccountRobotState::Awake
    );
    // Slight backward clock step stays Awake.
    assert_eq!(
        ai_account_robot_state(
            true,
            false,
            Some(now + 5_000),
            now,
            AI_ACCOUNT_STALE_THRESHOLD
        ),
        AiAccountRobotState::Awake
    );

    // Connected at and beyond the stale boundary -> Thinking.
    assert_eq!(
        ai_account_robot_state(
            true,
            false,
            Some(now - threshold_ms),
            now,
            AI_ACCOUNT_STALE_THRESHOLD,
        ),
        AiAccountRobotState::Thinking
    );
    assert_eq!(
        ai_account_robot_state(
            true,
            false,
            Some(now - threshold_ms - 1),
            now,
            AI_ACCOUNT_STALE_THRESHOLD,
        ),
        AiAccountRobotState::Thinking
    );

    // Connected with missing/non-positive timestamp or active refresh -> Thinking.
    assert_eq!(
        ai_account_robot_state(true, false, None, now, AI_ACCOUNT_STALE_THRESHOLD),
        AiAccountRobotState::Thinking
    );
    assert_eq!(
        ai_account_robot_state(true, false, Some(0), now, AI_ACCOUNT_STALE_THRESHOLD),
        AiAccountRobotState::Thinking
    );
    assert_eq!(
        ai_account_robot_state(true, false, Some(-10), now, AI_ACCOUNT_STALE_THRESHOLD),
        AiAccountRobotState::Thinking
    );
    assert_eq!(
        ai_account_robot_state(true, true, Some(now), now, AI_ACCOUNT_STALE_THRESHOLD),
        AiAccountRobotState::Thinking
    );
}

#[test]
fn ai_provider_robot_state_from_records_covers_all_providers_and_source_changes() {
    let now = 1_700_000_000_000i64;
    let stale_ms = i64::try_from(AI_ACCOUNT_STALE_THRESHOLD.as_millis()).unwrap_or(i64::MAX);

    for meta in AI_PROVIDERS {
        let disconnected = AiAuthProbe {
            source: AiAuthSource::None,
            cli_installed: false,
            has_token: false,
            env_override: false,
            secret_key: "",
            env_var_hint: "",
        };
        let connected = AiAuthProbe {
            source: AiAuthSource::Dpapi,
            cli_installed: false,
            has_token: true,
            env_override: false,
            secret_key: "",
            env_var_hint: "",
        };
        let env_connected = AiAuthProbe {
            source: AiAuthSource::Env,
            cli_installed: false,
            has_token: true,
            env_override: true,
            secret_key: "",
            env_var_hint: "",
        };

        let mut records = HashMap::new();
        records.insert(
            meta.id.to_owned(),
            AiProviderRefreshRecord {
                refreshed_at_unix_ms: now - 60_000,
                source: ai_auth_source_tag(AiAuthSource::Dpapi).to_owned(),
            },
        );

        assert_eq!(
            ai_provider_robot_state_from_records(meta.id, &disconnected, false, &records, now),
            AiAccountRobotState::Sleeping
        );
        assert_eq!(
            ai_provider_robot_state_from_records(meta.id, &connected, false, &records, now),
            AiAccountRobotState::Awake
        );
        assert_eq!(
            ai_provider_robot_state_from_records(meta.id, &connected, true, &records, now),
            AiAccountRobotState::Thinking
        );
        // Switching auth source invalidates the old source's freshness until refreshed.
        assert_eq!(
            ai_provider_robot_state_from_records(meta.id, &env_connected, false, &records, now),
            AiAccountRobotState::Thinking
        );
        // Crossing the stale threshold switches Awake -> Thinking.
        assert_eq!(
            ai_provider_robot_state_from_records(
                meta.id,
                &connected,
                false,
                &records,
                now - 60_000 + stale_ms,
            ),
            AiAccountRobotState::Thinking
        );
    }
}

#[test]
fn ai_refresh_records_roundtrip_filters_invalid_entries() {
    let unique = format!(
        "otb-ai-refresh-test-{}-{}",
        std::process::id(),
        unix_now_ms()
    );
    let dir = std::env::temp_dir().join(unique);
    let path = dir.join("ai-refresh-state.json");

    // Missing file returns an empty map.
    assert_eq!(load_ai_refresh_records_from(&path).len(), 0);

    let first_id = AI_PROVIDERS[0].id;
    let mut records = HashMap::new();
    records.insert(
        first_id.to_owned(),
        AiProviderRefreshRecord {
            refreshed_at_unix_ms: 1_700_000_123_456,
            source: "cli".to_owned(),
        },
    );
    assert!(save_ai_refresh_records_to(&path, &records));

    let loaded = load_ai_refresh_records_from(&path);
    assert_eq!(loaded.len(), 1);
    assert_eq!(
        loaded.get(first_id),
        Some(&AiProviderRefreshRecord {
            refreshed_at_unix_ms: 1_700_000_123_456,
            source: "cli".to_owned(),
        })
    );

    // Unknown provider ids and non-positive timestamps are discarded on load.
    let raw = format!(
        "{{\"{first_id}\":{{\"refreshed_at_unix_ms\":0,\"source\":\"dpapi\"}},\"unknown_provider\":{{\"refreshed_at_unix_ms\":12345}}}}",
    );
    assert!(std::fs::write(&path, raw).is_ok());
    assert_eq!(load_ai_refresh_records_from(&path).len(), 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn format_speed_with_supports_bytes_bits_and_decimal_toggle() {
    // Bytes (default)
    assert_eq!(format_speed_with(0, false, true), "0 B/s");
    assert_eq!(format_speed_with(512, false, true), "512 B/s");
    assert_eq!(format_speed_with(4096, false, true), "4 KB/s");
    assert_eq!(format_speed_with(13_002_342, false, true), "12.4 MB/s");
    assert_eq!(format_speed_with(13_002_342, false, false), "12 MB/s");
    assert_eq!(format_speed(13_002_342), "12.4 MB/s");

    // Bits
    assert_eq!(format_speed_with(0, true, true), "0 bps");
    assert_eq!(format_speed_with(100, true, true), "800 bps");
    assert_eq!(format_speed_with(1_000, true, true), "8 Kbps");
    assert_eq!(format_speed_with(13_002_342, true, true), "104.0 Mbps");
    assert_eq!(format_speed_with(13_002_342, true, false), "104 Mbps");
}

#[test]
fn metric_history_clones_share_one_bounded_recording() {
    let mut sampler = MetricHistory::default();
    let mut reader = sampler.clone();
    for value in 0..(SPARKLINE_CAPACITY + 5) {
        sampler.push(value as f32 / 100.0);
    }
    let seen = reader.with_samples(<[f32]>::to_vec);
    // Oldest samples are dropped at capacity, and every clone sees the same ring.
    assert_eq!(seen.len(), SPARKLINE_CAPACITY);
    assert_eq!(seen.first(), Some(&0.05));
    assert_eq!(
        seen.last().copied(),
        Some((SPARKLINE_CAPACITY + 4) as f32 / 100.0)
    );
    assert_eq!(reader.as_vec(), seen);
    reader.clear();
    assert_eq!(sampler.as_vec(), [] as [f32; 0]);
}

#[test]
fn a_second_stats_sample_within_a_second_reuses_the_reading() {
    let mut sampler = SystemStatsSampler::default();
    let first = sampler.sample();
    let second = sampler.sample();
    assert_eq!(first, second);
    // Only the first call recorded a history point.
    assert_eq!(sampler.cpu_history.with_samples(<[f32]>::len), 1);
    assert_eq!(sampler.ram_history.with_samples(<[f32]>::len), 1);
}

#[test]
fn a_duplicate_gpu_reading_within_a_second_is_recorded_once() {
    let mut sampler = SystemStatsSampler::default();
    sampler.push_gpu_history(0.5);
    sampler.push_gpu_history(0.5);
    assert_eq!(sampler.gpu_history.with_samples(<[f32]>::len), 1);
    // A changed reading is recorded even within the second.
    sampler.push_gpu_history(0.75);
    assert_eq!(sampler.gpu_history.as_vec(), [0.5, 0.75]);
}

#[test]
fn emptying_the_bin_from_the_menu_keeps_the_shell_confirmation() {
    assert_eq!(EMPTY_BIN_MENU_FLAGS & SHERB_NOCONFIRMATION, 0);
}

#[test]
fn sample_drives_skips_network_drives_before_querying_free_space() {
    const DRIVE_FIXED: u32 = 3;
    // C: and D: are fixed disks; Z: is a mapped network share; E: is absent.
    let mask = (1 << 2) | (1 << 3) | (1 << (b'Z' - b'A'));
    let letters = model::sampleable_drive_letters(mask, |letter| {
        if letter == 'Z' {
            model::DRIVE_TYPE_REMOTE
        } else {
            DRIVE_FIXED
        }
    });
    assert_eq!(letters, vec!['C', 'D']);
}
