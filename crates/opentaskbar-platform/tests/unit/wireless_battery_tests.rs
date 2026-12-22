use super::poll::ProbeQueue;
use super::*;

#[test]
fn probe_completion_wakes_on_exit_and_honours_deadline() {
    let completion = Arc::new(ProbeCompletion::default());
    assert!(completion.wait_all(Instant::now()), "nothing registered");

    completion.register();
    let done = ProbeDone(Arc::clone(&completion));
    let started = Instant::now();
    let handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        drop(done);
    });
    assert!(completion.wait_all(Instant::now() + Duration::from_secs(5)));
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "woken, not timed out"
    );
    handle.join().unwrap();

    completion.register();
    let _held = ProbeDone(Arc::clone(&completion));
    assert!(!completion.wait_all(Instant::now() + Duration::from_millis(20)));
}
#[test]
fn try_claim_source_prevents_duplicates_and_releases_on_drop() {
    let first = try_claim_source(BatterySource::SteelSeriesGg);
    assert!(first.is_some(), "initial claim must succeed");
    assert!(
        try_claim_source(BatterySource::SteelSeriesGg).is_none(),
        "duplicate concurrent claim for the same source must be rejected"
    );
    let other = try_claim_source(BatterySource::LogitechGHub);
    assert!(
        other.is_some(),
        "different sources must be claimable concurrently"
    );
    drop(first);
    let reclaimed = try_claim_source(BatterySource::SteelSeriesGg);
    assert!(
        reclaimed.is_some(),
        "slot must be released when guard is dropped"
    );
    drop(reclaimed);
    drop(other);
}

#[test]
fn live_polling_covers_every_probe_provider() {
    // The loopback providers used to exist only in `run_probe`, so they
    // could never appear in a live snapshot. Guard the complete list.
    for source in [
        BatterySource::XInput,
        BatterySource::LogitechHidPlusPlus,
        BatterySource::RazerHid,
        BatterySource::SteelSeriesHid,
        BatterySource::StandardHid,
        BatterySource::BluetoothGatt,
        BatterySource::AsusRogHid,
        BatterySource::CorsairHid,
        BatterySource::GamepadHid,
        BatterySource::HyperXHid,
        BatterySource::CompxAtkVxe,
        BatterySource::Keyboard24gHid,
        BatterySource::Bluetooth,
        BatterySource::LogitechGHub,
        BatterySource::SteelSeriesGg,
    ] {
        assert!(
            ALL_SOURCES.contains(&source),
            "{source:?} must be polled by read_all()"
        );
    }
}

#[test]
fn disk_cache_path_is_the_shared_reference_file() {
    let aggregator = WirelessBatteryAggregator::new(AggregatorSettings::default());
    assert_eq!(
        aggregator.cache_path.as_deref(),
        Some(
            opentaskbar_core::paths::shared_app_data_dir()
                .join("wireless-battery-cache.json")
                .as_path()
        )
    );
}

#[test]
fn reads_reference_bom_and_pascalcase_cache_fields() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ot-wb-reference-cache-{}-{unique}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("wireless-battery-cache.json");
    let sampled = unix_secs_to_rfc3339(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            - 30,
    );
    let document = format!(
        "\u{feff}{{\"reference-key\":{{\"Id\":\"hid:046D:C52B\",\"Name\":\"Mouse\",\"BatteryLevel\":72,\"IsCharging\":true,\"Source\":2,\"SampledAt\":\"{sampled}\"}}}}"
    );
    std::fs::write(&path, document).expect("reference-format cache fixture must be writable");
    let mut aggregator =
        WirelessBatteryAggregator::new(AggregatorSettings::default()).with_cache_path(path.clone());
    aggregator.ensure_loaded(Instant::now());
    let cached = aggregator
        .cache
        .get("hid:046d:c52b")
        .expect("BOM + PascalCase entry must load");
    assert_eq!(cached.name, "Mouse");
    assert_eq!(cached.level, 72);
    assert!(cached.charging);
    assert_eq!(cached.source, BatterySource::SteelSeriesHid);
    assert!(cached.stale);

    aggregator.save(Instant::now());
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(
        saved.starts_with('\u{feff}'),
        "reference writes a UTF-8 BOM"
    );
    assert!(saved.contains("\"BatteryLevel\":72"));
    assert!(saved.contains("\"SampledAt\":"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unchanged_cache_is_not_rewritten() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ot-wb-unchanged-cache-{}-{unique}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("wireless-battery-cache.json");
    let mut aggregator =
        WirelessBatteryAggregator::new(AggregatorSettings::default()).with_cache_path(path.clone());
    let now = Instant::now();
    let wall = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let id = "hid:0040:0001";
    aggregator.cache.insert(
        physical_key(id),
        BatteryReading::new(id, "Mouse", 55, false, BatterySource::Bluetooth),
    );
    aggregator.save_at(now, wall);
    let first_modified = std::fs::metadata(&path).unwrap().modified().unwrap();

    std::thread::sleep(std::time::Duration::from_millis(20));
    aggregator.save_at(now, wall);
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        first_modified,
        "an unchanged document must not be rewritten"
    );

    // A changed reading still persists.
    aggregator.cache.get_mut(&physical_key(id)).unwrap().level = 42;
    aggregator.save_at(now, wall);
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("\"BatteryLevel\":42"), "{saved}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reference_timestamp_parser_handles_offsets() {
    assert_eq!(
        reference_timestamp_secs("2026-11-27T12:34:56+00:00"),
        reference_timestamp_secs("2026-11-27T12:34:56Z")
    );
    assert_eq!(
        reference_timestamp_secs("2026-11-27T12:34:56.1234567+03:00"),
        reference_timestamp_secs("2026-11-27T09:34:56Z")
    );
    assert_eq!(reference_timestamp_secs("bad"), None);
}

#[test]
fn xinput_coarse_levels_map_without_fake_percent() {
    assert_eq!(xinput_level_01(0), Some(0.05));
    assert_eq!(xinput_level_01(1), Some(0.20));
    assert_eq!(xinput_level_01(2), Some(0.60));
    assert_eq!(xinput_level_01(3), Some(1.00));
    assert_eq!(xinput_level_01(4), None);
    assert_eq!(coarse_level_text(BatterySource::XInput, 0.20), Some("Low"));
    assert_eq!(coarse_level_text(BatterySource::RazerHid, 0.5), None);
}

#[test]
fn device_id_normalizes_serial_and_falls_back_to_path_hash() {
    assert_eq!(
        build_device_id("hid", 0x046D, 0xC52B, "  SN#12345  ", r"\\?\hid#ignored"),
        "hid:046D:C52B:SN12345"
    );
    let first = build_device_id("hid", 0x046D, 0xC52B, "", r"\\?\hid#one");
    let second = build_device_id("hid", 0x046D, 0xC52B, "", r"\\?\hid#two");
    assert_ne!(first, second);
    assert_eq!(
        first,
        build_device_id("hid", 0x046D, 0xC52B, "", r"\\?\hid#one")
    );
    assert!(first.starts_with("hid:046D:C52B:"));
    assert_eq!(first.len(), "hid:046D:C52B:00000000".len());
}

#[test]
fn wired_device_name_filter() {
    assert!(is_ignored_wired_device(""));
    assert!(is_ignored_wired_device("  Wraith W75 Keyboard  "));
    assert!(is_ignored_wired_device("Wraith W75 Wireless Headset"));
    // Bug G1: USB-cabled wireless mice/keyboards often carry "Wired" while charging and must not be dropped.
    assert!(!is_ignored_wired_device("Razer Viper V3 Pro Wired"));
    assert!(!is_ignored_wired_device("ROG Azoth Wired"));
    assert!(!is_ignored_wired_device("Xbox Wireless Controller"));
    let wired = reading(
        "hid:2E3C:C368:1".into(),
        "Unknown".into(),
        0.5,
        true,
        false,
        BatterySource::StandardHid,
    );
    assert!(is_ignored_wired_reading(&wired));
}

#[test]
fn standard_hid_logical_range_scaling() {
    assert_eq!(normalize_logical_to_percent(50, 0, 100), 50);
    assert_eq!(normalize_logical_to_percent(5, 0, 10), 50);
    assert_eq!(normalize_logical_to_percent(3, 1, 4), 67);
    assert_eq!(normalize_logical_to_percent(101, 0, 100), -1);
    assert_eq!(normalize_logical_to_percent(200, 0, 1000), 20);
    assert_eq!(normalize_logical_to_percent(70, 0, 10), -1);
}

#[test]
fn razer_crc_checksum_validates_reply() {
    let request = razer_build_command(RAZER_CMD_BATTERY, 0x1F, false);
    assert_eq!(request.len(), RAZER_PAYLOAD_LEN);
    assert_eq!(request[88], razer_xor_crc(&request));
    let mut framed = vec![0u8; RAZER_BUFFER_LEN];
    framed[1..].copy_from_slice(&request);
    assert_eq!(razer_xor_crc(&framed), request[88]);
    let mut reply = vec![0u8; RAZER_BUFFER_LEN];
    reply[1] = RAZER_STATUS_SUCCESS;
    reply[7] = RAZER_COMMAND_CLASS_POWER;
    reply[8] = RAZER_CMD_BATTERY;
    reply[10] = 200;
    reply[89] = razer_xor_crc(&reply);
    assert_eq!(razer_parse_reply(&reply, RAZER_CMD_BATTERY), Some(200));
    reply[20] ^= 0x01;
    assert_eq!(razer_parse_reply(&reply, RAZER_CMD_BATTERY), None);
    assert!((razer_level_01(255) - 1.0).abs() < f32::EPSILON);
}

#[test]
fn logitech_unified_and_voltage_parsing() {
    let mut reply = [0u8; 7];
    reply[0] = HIDPP_LONG_REPORT;
    reply[1] = 0xFF;
    reply[2] = 0x03;
    reply[4] = 75;
    reply[5] = 0;
    reply[6] = 0x01;
    assert_eq!(hidpp_parse_unified(&reply, 0xFF, 3), Some((0.75, true)));
    assert_eq!(hidpp_parse_status(&reply, 0xFF, 3), Some((0.75, true)));
    reply[4] = 0;
    reply[5] = 0x02;
    assert_eq!(hidpp_parse_unified(&reply, 0xFF, 3), Some((0.20, true)));
    assert_eq!(estimate_percent_from_voltage_mv(3500), 0);
    assert_eq!(estimate_percent_from_voltage_mv(4186), 100);
    assert_eq!(estimate_percent_from_voltage_mv(4180), 99);
    assert_eq!(estimate_percent_from_voltage_mv(3700), 16);
}

#[test]
fn steelseries_step_scaling_and_protocol_parsing() {
    assert!((ss_scale8(4) - 0.5).abs() < f32::EPSILON);
    assert!((ss_scale4(2) - 0.5).abs() < f32::EPSILON);
    assert_eq!(ss_protocol_for_pid(0x12E0), Some(SsProtocol::NovaPro));
    assert_eq!(ss_protocol_for_pid(0x2202), Some(SsProtocol::Nova7));
    assert_eq!(ss_protocol_for_pid(0x1858), Some(SsProtocol::Mouse));
    let mut reply = vec![0u8; 16];
    reply[0] = 0x06;
    reply[1] = 0xB0;
    reply[6] = 8;
    reply[7] = 4;
    reply[15] = 0x08;
    let parsed = ss_parse(SsProtocol::NovaPro, &reply).expect("valid nova pro reply");
    assert!((parsed.level - 1.0).abs() < f32::EPSILON);
    assert!(parsed.connected && !parsed.charging);
    assert_eq!(parsed.spare, Some(0.5));
}

#[test]
fn probe_queue_hands_every_source_to_exactly_one_worker() {
    // The bounded fan-out replaced one thread per source: every enabled source must
    // still be probed exactly once per poll, however many workers drain the queue.
    let sources = ALL_SOURCES.to_vec();
    let queue = Arc::new(ProbeQueue::new(sources.clone()));
    let popped = Arc::new(Mutex::new(Vec::new()));
    let workers: Vec<_> = (0..4)
        .map(|_| {
            let queue = Arc::clone(&queue);
            let popped = Arc::clone(&popped);
            std::thread::spawn(move || {
                while let Some(source) = queue.pop() {
                    popped.lock().unwrap().push(source);
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    let mut popped = popped.lock().unwrap().clone();
    popped.sort_by_key(|source| *source as usize);
    let mut expected = sources;
    expected.sort_by_key(|source| *source as usize);
    assert_eq!(popped, expected, "each source must be dispatched once");
}

#[test]
fn probe_queue_stops_dispatching_after_cancel() {
    let queue = ProbeQueue::new(vec![BatterySource::XInput, BatterySource::RazerHid]);
    assert_eq!(queue.pop(), Some(BatterySource::XInput));
    queue.cancel();
    assert_eq!(
        queue.pop(),
        None,
        "a cancelled poll must not start more probes"
    );
}

fn test_reading(id: &str, sampled_at: Instant) -> WirelessReading {
    WirelessReading {
        id: id.to_owned(),
        name: "Sync batch device".to_owned(),
        level_01: 0.5,
        sampled_at,
        is_connected: false,
        is_charging: false,
        source: BatterySource::StandardHid,
        stale: true,
        device_kind: WirelessDeviceKind::Mouse,
        secondary_level: None,
    }
}

#[test]
fn expired_cache_entries_are_tombstoned_after_the_cache_lock_is_released() {
    let reading = test_reading(
        "test:sync-batch:expired",
        Instant::now()
            .checked_sub(STALE_WINDOW + Duration::from_secs(1))
            .expect("the test clock is past the stale window"),
    );
    let key = canonical_key(&reading);
    lock_cache().insert(
        key.clone(),
        CachedReading {
            sampled_at: reading.sampled_at,
            reading,
        },
    );
    lock_tombstones().remove(&key);

    let _ = cached_snapshot();

    assert!(!lock_cache().contains_key(&key), "expired entry evicted");
    assert!(
        lock_tombstones().contains(&key),
        "evicted key remembered so it cannot be resurrected"
    );
    lock_tombstones().remove(&key);
}

#[test]
fn a_tombstoned_stale_report_is_not_resurrected_and_a_live_one_clears_it() {
    let retained = test_reading("test:sync-batch:tombstone", Instant::now());
    let key = canonical_key(&retained);
    lock_cache().remove(&key);
    lock_tombstones().insert(key.clone());

    // A stale re-report is dropped instead of seeding the cache again.
    let reported = finalize(vec![retained.clone()]);
    assert!(reported.iter().all(|r| canonical_key(r) != key));
    assert!(!lock_cache().contains_key(&key));

    // A live reading clears the tombstone and is published.
    let mut live = retained;
    live.is_connected = true;
    live.stale = false;
    let reported = finalize(vec![live]);
    assert!(reported.iter().any(|r| canonical_key(r) == key));
    assert!(!lock_tombstones().contains(&key));

    lock_cache().remove(&key);
}

fn nova_pro_collection(
    path: &str,
    usage_page: u16,
    usage: u16,
    feature_len: u16,
    input_len: u16,
    output_len: u16,
) -> HidDevice {
    HidDevice {
        path: path.to_owned(),
        vid: 0x1038,
        pid: 0x12E0,
        usage_page,
        usage,
        input_len,
        output_len,
        feature_len,
        product: "Arctis Nova Pro Wireless".to_owned(),
        serial: "NOVAPRO123".to_owned(),
        container: "11111111-2222-3333-4444-555555555555".to_owned(),
        battery_caps: Vec::new(),
    }
}

#[test]
fn steelseries_12e0_frames_boundaries_and_empty_vs_full_spare() {
    // Spec vector 1: online + spare (step 5 -> 62%, spare 7 -> 87%)
    let mut online = vec![0u8; 64];
    online[0] = 0x06;
    online[1] = 0xB0;
    online[6] = 5;
    online[7] = 7;
    online[15] = 0x08;
    let parsed = ss_parse(SsProtocol::NovaPro, &online).expect("online + spare");
    assert_eq!((parsed.level * 100.0).round() as i32, 62);
    assert_eq!(parsed.spare.map(|s| (s * 100.0).round() as i32), Some(87));
    assert!(parsed.connected && !parsed.charging);

    // Spec vector 2: offline + empty spare slot (0 => None, never 0%)
    let mut off_empty = vec![0u8; 64];
    off_empty[0] = 0x06;
    off_empty[1] = 0xB0;
    off_empty[6] = 0;
    off_empty[7] = 0;
    off_empty[15] = 0x01;
    let parsed = ss_parse(SsProtocol::NovaPro, &off_empty).expect("offline + empty bay");
    assert!(!parsed.connected && !parsed.charging);
    assert_eq!(parsed.spare, None, "empty spare slot must be None, not 0%");

    // Spec vector 3: offline + full spare (step 8 -> 100%)
    let mut off_full = off_empty.clone();
    off_full[7] = 8;
    let parsed = ss_parse(SsProtocol::NovaPro, &off_full).expect("offline + full spare");
    assert!(!parsed.connected && !parsed.charging);
    assert_eq!(parsed.spare, Some(1.0));

    // Charging (status 0x02) + boundary levels: headset 0% (critical) & 100%, spare 1 (12%) & 9 (ignored)
    let mut chg = online.clone();
    chg[0] = 0x07;
    chg[6] = 0;
    chg[7] = 1;
    chg[15] = 0x02;
    let parsed = ss_parse(SsProtocol::NovaPro, &chg).expect("charging at 0% + spare step 1");
    assert!(parsed.connected && parsed.charging);
    assert_eq!((parsed.level * 100.0).round() as i32, 0);
    assert_eq!(parsed.spare.map(|s| (s * 100.0).round() as i32), Some(12));

    chg[6] = 8;
    chg[7] = 9;
    let parsed =
        ss_parse(SsProtocol::NovaPro, &chg).expect("headset 100%, out-of-range spare ignored");
    assert_eq!((parsed.level * 100.0).round() as i32, 100);
    assert_eq!(parsed.spare, None);

    // Out-of-range headset step while connected is rejected.
    chg[6] = 9;
    assert!(ss_parse(SsProtocol::NovaPro, &chg).is_none());

    // Leading 0x00 Windows report-id framing still parses.
    let mut framed = vec![0u8; 65];
    framed[1..].copy_from_slice(&online);
    let parsed = ss_parse(SsProtocol::NovaPro, &framed).expect("65-byte framed reply");
    assert_eq!((parsed.level * 100.0).round() as i32, 62);

    // Wrong echo, bad status, and short frame are rejected.
    let mut bad_echo = online.clone();
    bad_echo[1] = 0xB1;
    assert!(ss_parse(SsProtocol::NovaPro, &bad_echo).is_none());
    let mut bad_id = online.clone();
    bad_id[0] = 0x05;
    assert!(ss_parse(SsProtocol::NovaPro, &bad_id).is_none());
    let mut bad_status = online.clone();
    bad_status[15] = 0x04;
    assert!(ss_parse(SsProtocol::NovaPro, &bad_status).is_none());
    assert!(ss_parse(SsProtocol::NovaPro, &online[..15]).is_none());
}

#[test]
fn steelseries_12e0_prefers_ffc0_in_both_enumeration_orders() {
    let ff00 = nova_pro_collection(
        r"\\?\hid#vid_1038&pid_12e0&mi_03&col01#1",
        0xFF00,
        0x0001,
        64,
        64,
        64,
    );
    let ffc0_feat1024 = nova_pro_collection(
        r"\\?\hid#vid_1038&pid_12e0&mi_04&col01#2",
        0xFFC0,
        0x0001,
        1024,
        64,
        64,
    );
    let ffc0_mi03 = nova_pro_collection(
        r"\\?\hid#vid_1038&pid_12e0&mi_03&col02#3",
        0xFFC0,
        0x0001,
        64,
        64,
        64,
    );

    // Both FF00-first and FFC0-first select only FFC0:0001.
    for pair in [
        vec![ff00.clone(), ffc0_feat1024.clone()],
        vec![ffc0_feat1024.clone(), ff00.clone()],
    ] {
        let selected = ss_select_candidates(&pair);
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].0.usage_page, 0xFFC0);
        assert_eq!(selected[0].0.feature_len, 1024);
    }

    // Multiple FFC0 collections always put interface 4 / feature 1024 ahead of interface 3.
    for pair in [
        vec![ffc0_mi03.clone(), ffc0_feat1024.clone()],
        vec![ffc0_feat1024.clone(), ffc0_mi03.clone()],
    ] {
        let selected = ss_select_candidates(&pair);
        assert_eq!(selected.len(), 2);
        assert_eq!(selected[0].0.feature_len, 1024);
        assert_eq!(hid_interface_number(&selected[0].0.path), Some(4));
        assert_eq!(hid_interface_number(&selected[1].0.path), Some(3));
    }
}

#[test]
fn steelseries_12e0_offline_headset_keeps_live_spare_and_skips_second_probe() {
    let ffc0_mi04 = nova_pro_collection(
        r"\\?\hid#vid_1038&pid_12e0&mi_04&col01#1",
        0xFFC0,
        0x0001,
        1024,
        64,
        64,
    );
    let ffc0_mi03 = nova_pro_collection(
        r"\\?\hid#vid_1038&pid_12e0&mi_03&col01#2",
        0xFFC0,
        0x0001,
        64,
        64,
        64,
    );
    let devices = [ffc0_mi03, ffc0_mi04];
    let candidates = ss_select_candidates(&devices);
    assert_eq!(candidates.len(), 2);

    // Headset switched off with live spare at 87%: emits live spare reading, probes only once.
    let mut probe_calls = 0usize;
    let readings = ss_probe_candidates(&candidates, |dev, protocol, _| {
        probe_calls += 1;
        assert_eq!(protocol, SsProtocol::NovaPro);
        assert_eq!(dev.feature_len, 1024);
        Some(SsParsed {
            level: 0.0,
            charging: false,
            connected: false,
            spare: Some(0.87),
        })
    });
    assert_eq!(
        probe_calls, 1,
        "switched-off reply must not trigger a second probe"
    );
    assert_eq!(readings.len(), 1);
    assert!(!readings[0].is_connected);
    assert!(!readings[0].stale);
    assert_eq!(readings[0].level_percent_opt(), None);
    assert_eq!(readings[0].secondary_level, Some(0.87));

    // Headset switched off with empty bay: emits nothing, still probes only once.
    probe_calls = 0;
    let empty_readings = ss_probe_candidates(&candidates, |_, _, _| {
        probe_calls += 1;
        Some(SsParsed {
            level: 0.0,
            charging: false,
            connected: false,
            spare: None,
        })
    });
    assert_eq!(
        probe_calls, 1,
        "offline empty-bay reply must not trigger a second probe"
    );
    assert_eq!(empty_readings.len(), 0);

    // Aggregator keeps the live spare battery fresh across polls even past 30 minutes while
    // the headset remains switched off.
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let cache_path = std::env::temp_dir().join(format!(
        "ot-wb-12e0-spare-{}-{unique}.json",
        std::process::id()
    ));
    let now = Instant::now();
    let wall0 = wall_clock_secs();
    let mut online = BatteryReading::new(
        &readings[0].id,
        &readings[0].name,
        62,
        false,
        BatterySource::SteelSeriesHid,
    );
    online.secondary_level = Some(50);
    online.sampled_unix = Some(wall0);
    let mut agg = WirelessBatteryAggregator::new(AggregatorSettings::default())
        .with_cache_path(cache_path.clone());
    let first = agg.merge_at(vec![online], now, wall0);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].secondary_level, Some(50));

    let mut off_spare = to_battery_reading(&readings[0]);
    off_spare.sampled_unix = Some(wall0 + 35 * 60);
    let mut agg2 = WirelessBatteryAggregator::new(AggregatorSettings::default())
        .with_cache_path(cache_path.clone());
    let second = agg2.merge_at(vec![off_spare], now, wall0 + 35 * 60);
    assert_eq!(second.len(), 1);
    assert!(!second[0].connected);
    assert!(!second[0].stale, "live dock spare must stay non-stale");
    assert_eq!(second[0].level, -1, "off headset must stay unknown, not 0%");
    assert_eq!(second[0].secondary_level, Some(87));
    let _ = std::fs::remove_file(cache_path);
}

#[test]
fn read_until_valid_skips_unrelated_packets_within_bounds() {
    let cancel = AtomicBool::new(false);
    let mut buf = [0u8; 64];
    let mut count = 0usize;
    let found = read_until_valid(
        &mut buf,
        500,
        64,
        |dst, _| {
            count += 1;
            dst.fill(0);
            if count < 20 {
                // Unrelated OLED / GG traffic.
                dst[0] = 0x06;
                dst[1] = 0x99;
            } else {
                dst[0] = 0x06;
                dst[1] = 0xB0;
                dst[6] = 6;
                dst[7] = 5;
                dst[15] = 0x08;
            }
            Some(64)
        },
        |pkt| ss_valid_packet(SsProtocol::NovaPro, pkt),
        &cancel,
    );
    assert_eq!(found, Some(64));
    assert_eq!(count, 20);

    // Respects max_reads when only noise arrives.
    let mut noise_reads = 0usize;
    let missed = read_until_valid(
        &mut buf,
        500,
        8,
        |dst, _| {
            noise_reads += 1;
            dst[0] = 0x06;
            dst[1] = 0x99;
            Some(64)
        },
        |pkt| ss_valid_packet(SsProtocol::NovaPro, pkt),
        &cancel,
    );
    assert_eq!(missed, None);
    assert_eq!(noise_reads, 8);

    // Stops immediately when cancelled.
    cancel.store(true, Ordering::Relaxed);
    let mut cancelled_reads = 0usize;
    assert_eq!(
        read_until_valid(
            &mut buf,
            500,
            64,
            |_, _| {
                cancelled_reads += 1;
                Some(64)
            },
            |_| true,
            &cancel,
        ),
        None
    );
    assert_eq!(cancelled_reads, 0);
}

#[test]
fn steelseries_other_protocols_and_missing_pids() {
    // Missing PIDs mapped to the right protocols; wrong Nova 3P/3X PIDs (2266/226A) removed.
    assert_eq!(ss_protocol_for_pid(0x225D), Some(SsProtocol::NovaPro));
    for pid in [0x2290, 0x2244, 0x2270] {
        assert_eq!(ss_protocol_for_pid(pid), Some(SsProtocol::NovaProOmni));
    }
    for pid in [0x12F0, 0x12F2, 0x12F6] {
        assert_eq!(ss_protocol_for_pid(pid), Some(SsProtocol::Nova4));
    }
    for pid in [0x2253, 0x2269, 0x226D] {
        assert_eq!(ss_protocol_for_pid(pid), Some(SsProtocol::Nova5));
    }
    assert_eq!(ss_protocol_for_pid(0x2266), None);
    assert_eq!(ss_protocol_for_pid(0x226A), None);
    for pid in [0x230A, 0x2317] {
        assert_eq!(ss_protocol_for_pid(pid), Some(SsProtocol::GameBuds));
    }
    for pid in [0x227A, 0x22A4] {
        assert_eq!(ss_protocol_for_pid(pid), Some(SsProtocol::Nova7));
    }
    for pid in [
        0x22A1, 0x229E, 0x22AD, 0x22A5, 0x22A9, 0x22A7, 0x2298, 0x22AB,
    ] {
        assert_eq!(ss_protocol_for_pid(pid), Some(SsProtocol::NovaDirect));
    }
    assert_eq!(ss_protocol_for_pid(0x1252), Some(SsProtocol::ArctisLegacy));
    for pid in [0x12B3, 0x12B6, 0x12D5, 0x12D7] {
        assert_eq!(ss_protocol_for_pid(pid), Some(SsProtocol::Arctis1));
    }
    assert_eq!(ss_protocol_for_pid(0x12C4), Some(SsProtocol::Arctis9));

    // Nova Pro Omni / Elite (01 B0): 99 -> 100%, spare 0 -> None, spare 1..=100 direct %
    assert_eq!(
        &ss_build_request(SsProtocol::NovaProOmni, 64, false)[..2],
        &[0x01, 0xB0]
    );
    let mut omni = vec![0u8; 64];
    omni[0] = 0x01;
    omni[1] = 0xB0;
    omni[6] = 99;
    omni[7] = 85;
    omni[14] = 0x08;
    omni[15] = 0x08;
    let p = ss_parse(SsProtocol::NovaProOmni, &omni).expect("Nova Pro Omni online");
    assert!(p.connected && !p.charging);
    assert_eq!((p.level * 100.0).round() as i32, 100);
    assert_eq!(p.spare.map(|s| (s * 100.0).round() as i32), Some(85));
    omni[6] = 0;
    omni[7] = 0;
    omni[15] = 0x02;
    let chg = ss_parse(SsProtocol::NovaProOmni, &omni).expect("Omni charging at 0% empty spare");
    assert!(chg.connected && chg.charging);
    assert_eq!((chg.level * 100.0).round() as i32, 0);
    assert_eq!(chg.spare, None);
    omni[15] = 0x01;
    omni[7] = 100;
    let off = ss_parse(SsProtocol::NovaProOmni, &omni).expect("Omni offline + full spare");
    assert!(!off.connected);
    assert_eq!(off.spare, Some(1.0));
    assert!(ss_parse(SsProtocol::NovaProOmni, &omni[..15]).is_none());
    omni[0] = 0x06;
    assert!(ss_parse(SsProtocol::NovaProOmni, &omni).is_none());

    // Nova 4 / 4X (00 B0): r[1]==03 online, r[2] 0..4, r[3] charging; cable 12F0 dedups with 12F2
    let mut n4 = vec![0u8; 7];
    n4[0] = 0xB0;
    n4[1] = 0x03;
    n4[2] = 4;
    n4[3] = 0x01;
    let p = ss_parse(SsProtocol::Nova4, &n4).expect("Nova 4 charging 100%");
    assert!(p.connected && p.charging);
    assert_eq!((p.level * 100.0).round() as i32, 100);
    n4[1] = 0x01;
    assert!(!ss_parse(SsProtocol::Nova4, &n4).unwrap().connected);
    n4[1] = 0x03;
    n4[2] = 5;
    assert!(ss_parse(SsProtocol::Nova4, &n4).is_none());
    assert!(ss_parse(SsProtocol::Nova4, &n4[..6]).is_none());
    let mut cable = nova_pro_collection(r"\\?\hid#12f0&mi_03", 0xFFC0, 0x0001, 0, 64, 64);
    cable.pid = 0x12F0;
    let mut dongle = nova_pro_collection(r"\\?\hid#12f2&mi_03", 0xFFC0, 0x0001, 0, 64, 64);
    dongle.pid = 0x12F2;
    assert_eq!(ss_logical_id(&cable), ss_logical_id(&dongle));

    // GameBuds / GameBuds X: L/R out of case when r[3]/r[4] == 0x03, primary = min(active)
    let mut gb = vec![0u8; 7];
    gb[0] = 0xB0;
    gb[3] = 0x03;
    gb[4] = 0x03;
    gb[5] = 80;
    gb[6] = 65;
    let p = ss_parse(SsProtocol::GameBuds, &gb).expect("GameBuds both active");
    assert!(p.connected && !p.charging);
    assert_eq!((p.level * 100.0).round() as i32, 65);
    gb[3] = 0x01; // left in case, right active
    let p = ss_parse(SsProtocol::GameBuds, &gb).expect("GameBuds right only");
    assert!(p.connected);
    assert_eq!((p.level * 100.0).round() as i32, 65);
    gb[4] = 0x01; // both in case -> offline
    assert!(!ss_parse(SsProtocol::GameBuds, &gb).unwrap().connected);
    gb[3] = 0x03;
    gb[5] = 101;
    assert!(ss_parse(SsProtocol::GameBuds, &gb).is_none());
    assert!(ss_parse(SsProtocol::GameBuds, &gb[..6]).is_none());

    // Nova 7 spec vector: B0 00 03 02 00 00 00 => connected=true, charging=true, 75%
    let n7_vec = [0xB0, 0x00, 0x03, 0x02, 0x00, 0x00, 0x00];
    let p = ss_parse(SsProtocol::Nova7, &n7_vec).expect("Nova 7 spec vector");
    assert!(p.connected && p.charging);
    assert_eq!((p.level * 100.0).round() as i32, 75);
    // Boundary levels: 0 -> 0%, 4 -> 100%, 100 -> 100%, 101 -> None, r[3]=04 -> None, short -> None
    assert_eq!(
        (ss_parse(SsProtocol::Nova7, &[0xB0, 0, 0, 3, 0, 0, 0])
            .unwrap()
            .level
            * 100.0)
            .round() as i32,
        0
    );
    assert_eq!(
        (ss_parse(SsProtocol::Nova7, &[0xB0, 0, 4, 1, 0, 0, 0])
            .unwrap()
            .level
            * 100.0)
            .round() as i32,
        100
    );
    assert!(ss_parse(SsProtocol::Nova7, &[0xB0, 0, 101, 3, 0, 0, 0]).is_none());
    assert!(ss_parse(SsProtocol::Nova7, &[0xB0, 0, 3, 4, 0, 0, 0]).is_none());
    assert!(ss_parse(SsProtocol::Nova7, &[0xB1, 0, 3, 2, 0, 0, 0]).is_none());
    assert!(ss_parse(SsProtocol::Nova7, &[0xB0, 0, 3, 2, 0, 0]).is_none());

    // Arctis 1 / 7P / 7X (06 12): r[2]==01 offline, r[3] %, r[4] charging
    assert_eq!(
        &ss_build_request(SsProtocol::Arctis1, 31, false)[..2],
        &[0x06, 0x12]
    );
    let mut a1 = vec![0u8; 31];
    a1[0] = 0x06;
    a1[1] = 0x12;
    a1[2] = 0x03;
    a1[3] = 58;
    a1[4] = 0x01;
    let p = ss_parse(SsProtocol::Arctis1, &a1).expect("Arctis 1 charging");
    assert!(p.connected && p.charging);
    assert_eq!((p.level * 100.0).round() as i32, 58);
    a1[2] = 0x01;
    assert!(!ss_parse(SsProtocol::Arctis1, &a1).unwrap().connected);
    a1[2] = 0x03;
    a1[3] = 101;
    assert!(ss_parse(SsProtocol::Arctis1, &a1).is_none());
    // Wrong echo (06 18) and short frame rejected.
    a1[1] = 0x18;
    a1[3] = 50;
    assert!(ss_parse(SsProtocol::Arctis1, &a1).is_none());
    assert!(ss_parse(SsProtocol::Arctis1, &[0x06, 0x12, 0x03]).is_none());

    // Arctis Pro Wireless (1290): 41 AA link, 40 AA raw headset 0..4, 42 AA raw spare 0/1..4
    assert_eq!(
        &ss_build_arctis_pro_request(0x41, 31, false)[..2],
        &[0x41, 0xAA]
    );
    assert_eq!(
        &ss_build_arctis_pro_request(0x40, 31, true)[..3],
        &[0x00, 0x40, 0xAA]
    );
    assert_eq!(
        &ss_build_arctis_pro_request(0x42, 31, false)[..2],
        &[0x42, 0xAA]
    );
    assert_eq!(ss_arctis_pro_parse_link(&[0x04, 0x00], false), Some(true));
    assert_eq!(ss_arctis_pro_parse_link(&[0x02, 0x00], false), Some(false));
    assert_eq!(ss_arctis_pro_parse_link(&[0x00, 0x04], true), Some(true));
    assert_eq!(ss_arctis_pro_parse_link(&[0x41, 0xAA], false), None);
    assert_eq!(ss_arctis_pro_parse_headset(&[0x00], false), Some(0.0));
    assert_eq!(ss_arctis_pro_parse_headset(&[0x03], false), Some(0.75));
    assert_eq!(ss_arctis_pro_parse_headset(&[0x04], false), Some(1.0));
    assert_eq!(ss_arctis_pro_parse_headset(&[0x05], false), None);
    assert_eq!(ss_arctis_pro_parse_spare(&[0x00], false), Some(None));
    assert_eq!(ss_arctis_pro_parse_spare(&[0x04], false), Some(Some(1.0)));
    assert_eq!(ss_arctis_pro_parse_spare(&[0x05], false), None);

    // Arctis 9 (12C2/12C4): spec vector 0xA0 clamps to 100%, 0x64 -> 0%, 0x50 clamps to 0%
    assert_eq!(
        (ss_parse(SsProtocol::Arctis9, &[0xAA, 0x01, 0, 0xA0, 0])
            .unwrap()
            .level
            * 100.0)
            .round() as i32,
        100
    );
    assert_eq!(
        (ss_parse(SsProtocol::Arctis9, &[0xAA, 0x01, 0, 0x64, 0])
            .unwrap()
            .level
            * 100.0)
            .round() as i32,
        0
    );
    assert!(ss_parse(SsProtocol::Arctis9, &[0xAA, 0x01, 0, 0x80]).is_none());
}

#[test]
fn corsair_legacy_ffc5_critical_and_bragi_headset_report02_and_late_replies() {
    // Legacy Void (0A55): request is C9 64 padded to collection output_len (no 64B requirement).
    assert_eq!(CORSAIR_LEGACY_USAGE_PAGE, 0xFFC5);
    assert_eq!(build_corsair_legacy_request(2), vec![0xC9, 0x64]);
    assert_eq!(&build_corsair_legacy_request(5)[..2], &[0xC9, 0x64]);

    // Spec vector: 64 00 CE B1 04 -> 78% charging (mic boom bit 7 set).
    let parsed = parse_corsair_legacy(&[0x64, 0x00, 0xCE, 0xB1, 0x04], "c:1", "Void")
        .expect("Legacy Void spec vector");
    assert_eq!(parsed.level, 78);
    assert!(parsed.charging);
    // Leading 0x00 Windows report-id byte stripped on 6-byte reply.
    let framed = parse_corsair_legacy(&[0x00, 0x64, 0x00, 0xCE, 0xB1, 0x04], "c:1", "Void")
        .expect("6-byte framed legacy Void");
    assert_eq!(framed.level, 78);
    assert!(framed.charging);
    // Critical battery r[4] == 3 is valid discharging, boundary 0% and 100% accepted.
    let crit = parse_corsair_legacy(&[0x64, 0x00, 0x00, 0xB1, 0x03], "c:1", "Void")
        .expect("Legacy critical state r[4]==3");
    assert_eq!(crit.level, 0);
    assert!(!crit.charging);
    let full = parse_corsair_legacy(&[0x64, 0x00, 100, 0xB1, 0x05], "c:1", "Void")
        .expect("Legacy full charging");
    assert_eq!(full.level, 100);
    assert!(full.charging);
    // Offline (r[4]==0), disconnected link codes (49/51/52), echoed C9 64, >100%, short frame rejected.
    assert!(parse_corsair_legacy(&[0x64, 0x00, 50, 0xB1, 0x00], "c:1", "Void").is_none());
    for link_code in [49u8, 51, 52, 0x00] {
        assert!(
            parse_corsair_legacy(&[0x64, 0x00, 0x00, link_code, 0x01], "c:1", "Void").is_none()
        );
    }
    assert!(parse_corsair_legacy(&[0xC9, 0x64, 50, 0xB1, 0x01], "c:1", "Void").is_none());
    assert!(parse_corsair_legacy(&[0x64, 0x00, 101, 0xB1, 0x01], "c:1", "Void").is_none());
    assert!(parse_corsair_legacy(&[0x64, 0x00, 50, 0xB1], "c:1", "Void").is_none());

    // Legacy collection selection: prefers FFC5:0001 (skips FF00 when FFC5 exists; falls back to FF00 otherwise).
    let void_ffc5 = HidDevice {
        path: r"\\?\hid#vid_1b1c&pid_0a55&mi_03#1".into(),
        vid: CORSAIR_VID,
        pid: 0x0A55,
        usage_page: 0xFFC5,
        usage: 0x0001,
        input_len: 5,
        output_len: 2,
        feature_len: 0,
        product: "Corsair Void Elite Wireless".into(),
        serial: "VOID1".into(),
        container: "C1".into(),
        battery_caps: Vec::new(),
    };
    let void_ff00 = HidDevice {
        path: r"\\?\hid#vid_1b1c&pid_0a55&mi_00#2".into(),
        usage_page: 0xFF00,
        ..void_ffc5.clone()
    };
    let pair = [void_ff00.clone(), void_ffc5];
    let both = corsair_select_candidates(&pair);
    assert_eq!(both.len(), 1);
    assert_eq!(both[0].usage_page, 0xFFC5);
    let single = [void_ff00];
    let fallback_only = corsair_select_candidates(&single);
    assert_eq!(fallback_only.len(), 1);
    assert_eq!(fallback_only[0].usage_page, 0xFF00);

    // Bragi headset (HS80 Max 0A97): Report ID 0x02 on 64B numbered and 65B unnumbered collections.
    let req64 = build_bragi_headset_request(0x09, BRAGI_PROPERTY_LEVEL, 64);
    assert_eq!(req64.len(), 64);
    assert_eq!(&req64[..5], &[0x02, 0x09, 0x02, 0x0F, 0x00]);
    let req65 = build_bragi_headset_request(0x09, BRAGI_PROPERTY_STATUS, 65);
    assert_eq!(req65.len(), 65);
    assert_eq!(&req65[..6], &[0x00, 0x02, 0x09, 0x02, 0x10, 0x00]);

    // Spec vector: Rep 01 01 02 00 36 01 ... => 310 -> 31%; Charge Rep 01 01 02 00 01 00 => charging.
    let mut rep = vec![0u8; 64];
    rep[..6].copy_from_slice(&[0x01, 0x01, 0x02, 0x00, 0x36, 0x01]);
    let (raw_level, level_prefix) =
        parse_bragi_headset_value(&rep, 0x09, false).expect("HS80 Max level");
    assert_eq!(raw_level, 310);
    assert_eq!(bragi_level_percent(raw_level as u16), Some(31));
    // Wrong route (0x08 expects channel 0x00), refused status (0x05/0x09), short frame rejected.
    assert!(parse_bragi_headset_value(&rep, 0x08, false).is_none());
    let mut refused = rep.clone();
    refused[3] = 0x05;
    assert!(parse_bragi_headset_value(&refused, 0x09, false).is_none());
    refused[3] = 0x09;
    assert!(parse_bragi_headset_value(&refused, 0x09, false).is_none());
    assert!(parse_bragi_headset_value(&rep[..5], 0x09, false).is_none());

    // 32-bit cable reply (Virtuoso XT 0A62 on route 0x08 -> channel 0x00).
    let mut xt_rep = vec![0u8; 64];
    xt_rep[..8].copy_from_slice(&[0x01, 0x00, 0x02, 0x00, 0xE8, 0x03, 0x00, 0x00]);
    let (xt_raw, _) = parse_bragi_headset_value(&xt_rep, 0x08, true).expect("32-bit XT level");
    assert_eq!(xt_raw, 1000);
    assert_eq!(bragi_level_percent(xt_raw as u16), Some(100));

    // Late-reply guard on property 0x10: duplicate of previous level reply (e.g. 0x0001 = 0.1%)
    // must be skipped so it is not misread as charging=true (1).
    let mut low_level_rep = vec![0u8; 64];
    low_level_rep[..6].copy_from_slice(&[0x01, 0x01, 0x02, 0x00, 0x01, 0x00]);
    let (_, low_prefix) =
        parse_bragi_headset_value(&low_level_rep, 0x09, false).expect("0.1% level");
    assert!(!is_bragi_headset_charge_reply(
        &low_level_rep,
        0x09,
        &low_prefix
    ));
    let mut real_chg_rep = vec![0u8; 64];
    real_chg_rep[..6].copy_from_slice(&[0x01, 0x01, 0x02, 0x00, 0x02, 0x00]);
    assert!(is_bragi_headset_charge_reply(
        &real_chg_rep,
        0x09,
        &low_prefix
    ));
    assert!(is_bragi_headset_charge_reply(
        &low_level_rep,
        0x09,
        &level_prefix
    ));

    // End-to-end skip test via read_until_valid: late duplicate skipped, real charge reply wins.
    let cancel = AtomicBool::new(false);
    let mut read_buf = [0u8; 64];
    let mut step = 0usize;
    let len = read_until_valid(
        &mut read_buf,
        500,
        6,
        |dst, _| {
            step += 1;
            if step == 1 {
                dst.copy_from_slice(&low_level_rep);
            } else {
                dst.copy_from_slice(&real_chg_rep);
            }
            Some(64)
        },
        |pkt| is_bragi_headset_charge_reply(pkt, 0x09, &low_prefix),
        &cancel,
    )
    .expect("real charge reply after late level packet");
    assert_eq!(step, 2);
    let (chg_raw, _) = parse_bragi_headset_value(&read_buf[..len], 0x09, false).unwrap();
    assert_eq!(bragi_charging_state(chg_raw as u16), Some(false));

    // Interface filtering: HS80 Max (0A97) requires iface 4; HS80 Max v2 (2A1A) requires iface 3.
    let mut hs80_max = HidDevice {
        path: r"\\?\hid#vid_1b1c&pid_0a97&mi_03#1".into(),
        vid: CORSAIR_VID,
        pid: 0x0A97,
        usage_page: 0xFF42,
        usage: 0x0001,
        input_len: 64,
        output_len: 64,
        feature_len: 0,
        product: "Corsair HS80 Max Wireless".into(),
        serial: String::new(),
        container: "C2".into(),
        battery_caps: Vec::new(),
    };
    assert_eq!(corsair_collection_match(&hs80_max), Err("interface"));
    hs80_max.path = r"\\?\hid#vid_1b1c&pid_0a97&mi_04#1".into();
    assert!(corsair_collection_match(&hs80_max).is_ok());

    hs80_max.pid = 0x2A1A;
    assert_eq!(corsair_collection_match(&hs80_max), Err("interface"));
    hs80_max.path = r"\\?\hid#vid_1b1c&pid_2a1a&mi_03#1".into();
    assert!(corsair_collection_match(&hs80_max).is_ok());
}

#[test]
fn logitech_hidpp_headset_collections_and_adc_measurement() {
    // Collections: FF43:0202 (20B) for G933/G533/G935/G733/G733 rev2/G PRO X/G735,
    // 000C:0001 iface 3 (20B) for G535 (0AC4).
    let mk_logi = |pid: u16, page: u16, usage: u16, len: u16, path: &str| HidDevice {
        path: path.into(),
        vid: 0x046D,
        pid,
        usage_page: page,
        usage,
        input_len: len,
        output_len: len,
        feature_len: 0,
        product: String::new(),
        serial: String::new(),
        container: "L1".into(),
        battery_caps: Vec::new(),
    };
    for pid in [0x0A5B, 0x0A66, 0x0A87, 0x0AB5, 0x0AFE, 0x0ABA, 0x0AC4] {
        assert!(hidpp_matches(&mk_logi(
            pid,
            0xFF43,
            0x0202,
            20,
            r"\\?\hid#vid_046d&mi_03#1"
        )));
        // Wrong usage or short 7B collection on FF43 must not match.
        assert!(!hidpp_matches(&mk_logi(
            pid,
            0xFF43,
            0x0001,
            20,
            r"\\?\hid#vid_046d&mi_03#1"
        )));
        assert!(!hidpp_matches(&mk_logi(
            pid,
            0xFF43,
            0x0202,
            7,
            r"\\?\hid#vid_046d&mi_03#1"
        )));
    }
    // G735 (0AD8) does NOT use classic HID++ on FF43:0202 (uses 271 B Report 0xF2 on FF03:0001).
    assert!(!hidpp_matches(&mk_logi(
        0x0AD8,
        0xFF43,
        0x0202,
        20,
        r"\\?\hid#vid_046d&pid_0ad8&mi_03#1"
    )));
    assert!(hidpp_matches(&mk_logi(
        0x0AC4,
        0x000C,
        0x0001,
        20,
        r"\\?\hid#vid_046d&pid_0ac4&mi_03&col02#1"
    )));
    assert!(!hidpp_matches(&mk_logi(
        0x0AC4,
        0x000C,
        0x0001,
        20,
        r"\\?\hid#vid_046d&pid_0ac4&mi_02&col01#1"
    )));
    // Unlisted Logitech PIDs (e.g. Centurion 0AF7 or generic media keys) never match FF43/000C.
    assert!(!hidpp_matches(&mk_logi(
        0x0AF7,
        0xFF43,
        0x0202,
        20,
        r"\\?\hid#vid_046d&pid_0af7&mi_03#1"
    )));
    assert!(!hidpp_matches(&mk_logi(
        0xC547,
        0x000C,
        0x0001,
        20,
        r"\\?\hid#vid_046d&pid_c547&mi_03#1"
    )));

    // Spec vectors: G935 (0A87) 11 FF 08 0F 0E D8 01 ... -> 3800 mV => 50%; 3575 mV => 15%.
    let mut adc = [0u8; 20];
    adc[..7].copy_from_slice(&[0x11, 0xFF, 0x08, 0x0F, 0x0E, 0xD8, 0x01]);
    let (pct, chg, mv) = hidpp_parse_adc(&adc, 0xFF, 0x08, 0x0A87).expect("G935 3800 mV");
    assert_eq!((pct * 100.0).round() as i32, 50);
    assert!(!chg);
    assert_eq!(mv, 3800);

    adc[4..6].copy_from_slice(&3575u16.to_be_bytes());
    let (pct, chg, mv) = hidpp_parse_adc(&adc, 0xFF, 0x08, 0x0A87).expect("G935 3575 mV");
    assert_eq!((pct * 100.0).round() as i32, 15);
    assert!(!chg);
    assert_eq!(mv, 3575);

    // Charging (0x03) and full (0x07 -> 100%).
    adc[4..6].copy_from_slice(&3950u16.to_be_bytes());
    adc[6] = 0x03;
    let (pct, chg, _) = hidpp_parse_adc(&adc, 0xFF, 0x08, 0x0A87).expect("G935 charging");
    assert_eq!((pct * 100.0).round() as i32, 80);
    assert!(chg);
    adc[6] = 0x07;
    let (pct, chg, _) = hidpp_parse_adc(&adc, 0xFF, 0x08, 0x0A87).expect("G935 full");
    assert_eq!((pct * 100.0).round() as i32, 100);
    assert!(!chg);

    // Offline (0x00), error (0xFF), out-of-range mV, wrong echo, and short frame rejected.
    adc[6] = 0x00;
    assert!(hidpp_parse_adc(&adc, 0xFF, 0x08, 0x0A87).is_none());
    adc[6] = 0xFF;
    assert!(hidpp_parse_adc(&adc, 0xFF, 0x08, 0x0A87).is_none());
    adc[6] = 0x01;
    adc[4..6].copy_from_slice(&0u16.to_be_bytes());
    assert!(hidpp_parse_adc(&adc, 0xFF, 0x08, 0x0A87).is_none());
    adc[4..6].copy_from_slice(&3800u16.to_be_bytes());
    assert!(hidpp_parse_adc(&adc, 0x01, 0x08, 0x0A87).is_none());
    assert!(hidpp_parse_adc(&adc, 0xFF, 0x09, 0x0A87).is_none());
    assert!(hidpp_parse_adc(&adc[..6], 0xFF, 0x08, 0x0A87).is_none());

    // Curve boundary levels & worked vectors across all four calibrated ADC model groups.
    assert_eq!(hidpp_adc_percent_from_mv(0x0A5B, 3150), 0);
    assert_eq!(hidpp_adc_percent_from_mv(0x0AFE, 4100), 100);
    assert_eq!(hidpp_adc_percent_from_mv(0x0AB5, 3800), 50);
    assert_eq!(hidpp_adc_percent_from_mv(0x0A66, 3330), 0);
    assert_eq!(hidpp_adc_percent_from_mv(0x0A66, 3820), 40);
    assert_eq!(hidpp_adc_percent_from_mv(0x0A66, 4200), 100);
    assert_eq!(hidpp_adc_percent_from_mv(0x0AC4, 3310), 0);
    assert_eq!(hidpp_adc_percent_from_mv(0x0AC4, 3791), 40);
    assert_eq!(hidpp_adc_percent_from_mv(0x0AC4, 4175), 100);
    assert_eq!(hidpp_adc_percent_from_mv(0x0ABA, 3320), 0);
    assert_eq!(hidpp_adc_percent_from_mv(0x0ABA, 3990), 75);
    assert_eq!(hidpp_adc_percent_from_mv(0x0ABA, 4150), 100);
    // G533 below 3330 mV is treated as offline.
    adc[4..6].copy_from_slice(&3329u16.to_be_bytes());
    adc[6] = 0x01;
    assert!(hidpp_parse_adc(&adc, 0xFF, 0x08, 0x0A66).is_none());

    // Root lookup request for feature 0x1F20.
    let root = hidpp_root_request(0xFF, HIDPP_FEATURE_ADC_MEASUREMENT, 20);
    assert_eq!(
        &root[..6],
        &[0x11, 0xFF, 0x00, HIDPP_SOFTWARE_ID, 0x1F, 0x20]
    );
}
