use super::*;

fn sample_series(start: u64, pairs: &[(u64, u8, bool, bool)]) -> Vec<BatterySample> {
    pairs
        .iter()
        .map(|&(offset_mins, pct, charging, coarse)| {
            BatterySample::new(start + offset_mins * 60, pct, charging, coarse)
        })
        .collect()
}

#[test]
fn opaque_history_key_hashes_serial_and_mac_never_in_clear() {
    let raw_hid = "hidpp:046D:C547:SECRET99887766";
    let key = opaque_history_key(raw_hid);
    assert!(key.starts_with("dev:"));
    assert_eq!(key.len(), 36);
    assert!(!key.contains("SECRET"));
    assert!(!key.contains("046D"));
    assert!(!key.contains("C547"));
    // Cross-provider HID ids with the same VID:PID:serial hash identically.
    assert_eq!(opaque_history_key("logitech:046D:C547:SECRET99887766"), key);

    let raw_bt = "bt:AA11BB22CC33";
    let bt_key = opaque_history_key(raw_bt);
    assert!(!bt_key.contains("AA11"));
    assert!(!bt_key.contains("aa11"));
    assert_eq!(bt_key, opaque_history_key("BT:aa11bb22cc33"));
}

#[test]
fn store_persists_compactly_survives_restart_and_never_stores_clear_serials() {
    let dir = std::env::temp_dir().join(format!("ot_wb_history_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let path = dir.join("wireless-battery-history.json");

    let t0 = 1_734_700_000u64;
    let mono0 = Instant::now();
    let dev_id = "hid:046D:C547:CLEARSERIAL1234";
    let mut row = BluetoothBatteryDevice::new(
        dev_id.to_owned(),
        "Wireless Mouse".to_owned(),
        88,
        BluetoothDeviceKind::Mouse,
    );

    let mut tracker = WirelessBatteryHistoryTracker::open_at(path.clone(), t0);
    // First live poll records a sample and triggers initial flush (dirty + last_flush is None).
    assert!(tracker.record_live_rows(std::slice::from_ref(&row), t0, mono0));
    assert_eq!(tracker.write_count(), 1);

    // Repeated 30 s polls with identical values do not append or flush.
    for step in 1..=6 {
        let changed = tracker.record_live_rows(
            std::slice::from_ref(&row),
            t0 + step * 30,
            mono0 + Duration::from_secs(step * 30),
        );
        assert!(!changed, "steady 30 s poll {step} must not dirty store");
    }
    assert_eq!(tracker.write_count(), 1);

    // A level drop after 2 minutes records in memory without writing immediately.
    row.percent = 85;
    assert!(tracker.record_live_rows(
        std::slice::from_ref(&row),
        t0 + 120,
        mono0 + Duration::from_secs(120),
    ));
    assert!(tracker.is_dirty());
    assert_eq!(tracker.write_count(), 1, "must batch disk writes");

    // Flushing after FLUSH_INTERVAL writes once.
    row.percent = 82;
    assert!(tracker.record_live_rows(
        std::slice::from_ref(&row),
        t0 + 360,
        mono0 + FLUSH_INTERVAL + Duration::from_secs(1),
    ));
    assert!(!tracker.is_dirty());
    assert_eq!(tracker.write_count(), 2);

    // Raw JSON must never contain the serial number in clear text.
    let raw_json = fs::read_to_string(&path).unwrap();
    assert!(!raw_json.contains("CLEARSERIAL1234"));
    assert!(!raw_json.contains("046D"));

    // Reloading in a fresh tracker survives restarts.
    let reopened = WirelessBatteryHistoryTracker::open_at(path.clone(), t0 + 400);
    let samples = reopened.store().samples_for(dev_id);
    assert_eq!(samples.len(), 3);
    assert_eq!(samples[0].percent, 88);
    assert_eq!(samples[2].percent, 82);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn store_enforces_device_sample_and_age_bounds() {
    let mut store = WirelessBatteryHistoryStore::default();
    let t0 = 1_734_700_000u64;

    // 40 distinct devices -> capped at MAX_DEVICES (32), keeping newest.
    for i in 0..40u64 {
        store.record_sample(&format!("bt:{i:012X}"), t0 + i * 10, 80, false, false);
    }
    assert_eq!(store.devices.len(), MAX_DEVICES);
    assert_eq!(store.samples_for("bt:000000000000").len(), 0);
    assert_ne!(store.samples_for(&format!("bt:{:012X}", 39)).len(), 0);

    // 250 samples on one device -> capped at MAX_SAMPLES_PER_DEVICE (192).
    let dev = "bt:AABBCCDDEEFF";
    for i in 0..250u64 {
        store.record_sample(
            dev,
            t0 + 1_000 + i * 400,
            (100 - (i % 80)) as u8,
            false,
            false,
        );
    }
    assert!(store.samples_for(dev).len() <= MAX_SAMPLES_PER_DEVICE);

    // Aging beyond SAMPLE_RETENTION_SECS prunes old points.
    store.prune_at(t0 + 1_000 + 250 * 400 + SAMPLE_RETENTION_SECS + 60);
    assert_eq!(store.samples_for(dev).len(), 0);
}

#[test]
fn twelve_hour_buckets_preserve_off_gaps_without_interpolating() {
    let now = 1_734_750_000u64;
    let start = now - 12 * 3_600;
    // Active for 4 h (94 -> 90), then OFF for 4 h (gap), then active for 4 h (89 -> 84).
    let samples = sample_series(
        start,
        &[
            (0, 94, false, false),
            (60, 93, false, false),
            (120, 92, false, false),
            (180, 91, false, false),
            (240, 90, false, false),
            // 4-hour off gap (240 min -> 480 min)
            (480, 89, false, false),
            (540, 88, false, false),
            (600, 86, false, false),
            (660, 85, false, false),
            (720, 84, false, false),
        ],
    );
    let buckets = build_12h_history_buckets(&samples, now, false);
    assert_eq!(buckets[0], Some(94));
    assert_eq!(buckets[8], Some(90));
    // Mid-gap buckets (indices 9..16) must stay None!
    for (idx, value) in buckets.iter().enumerate().take(15).skip(10) {
        assert_eq!(*value, None, "bucket {idx} inside off gap must be None");
    }
    assert_eq!(buckets[16], Some(89));
    assert_eq!(buckets[24], Some(84));
}

#[test]
fn forecast_computes_accurate_remaining_time_from_steady_measured_discharge() {
    let now = 1_734_750_000u64;
    let start = now - 3 * 3_600;
    // Steady 10%/hour drain: 80 -> 75 -> 70 -> 65 -> 60 -> 55 -> 50 over 3 hours.
    let samples = sample_series(
        start,
        &[
            (0, 80, false, false),
            (30, 75, false, false),
            (60, 70, false, false),
            (90, 65, false, false),
            (120, 60, false, false),
            (150, 55, false, false),
            (180, 50, false, false),
        ],
    );
    let outcome = estimate_measured_discharge(&samples, now, 50, false, false, false, false);
    match outcome {
        ForecastOutcome::Ready {
            remaining_mins,
            rate_pct_per_hour,
            forecast_25,
        } => {
            assert!(
                (rate_pct_per_hour - 10.0).abs() < 0.25,
                "rate={rate_pct_per_hour}"
            );
            assert!(
                (remaining_mins as i32 - 300).abs() <= 5,
                "mins={remaining_mins}"
            );
            assert_eq!(forecast_25[0], Some(50));
            assert_eq!(forecast_25[2], Some(40));
            assert_eq!(forecast_25[10], Some(0));
            assert_eq!(forecast_25[11], None, "stops after hitting 0%");
        }
        other @ ForecastOutcome::Unavailable(_) => panic!("expected Ready forecast, got {other:?}"),
    }
}

#[test]
fn forecast_withholds_number_for_too_little_data_after_charging_coarse_or_erratic() {
    let now = 1_734_750_000u64;

    // 1. Too little data (only 2 samples / 15 min).
    let short = sample_series(now - 900, &[(0, 92, false, false), (15, 91, false, false)]);
    assert_eq!(
        estimate_measured_discharge(&short, now, 91, false, false, false, false),
        ForecastOutcome::Unavailable(ForecastUnavailableReason::NotEnoughHistory)
    );

    // 2. Currently charging -> never fabricate a discharge estimate.
    let charging = sample_series(
        now - 7200,
        &[
            (0, 40, true, false),
            (30, 55, true, false),
            (60, 70, true, false),
            (120, 85, true, false),
        ],
    );
    assert_eq!(
        estimate_measured_discharge(&charging, now, 85, true, false, false, false),
        ForecastOutcome::Unavailable(ForecastUnavailableReason::Charging)
    );

    // 3. Immediately after charging (only 10 min of post-charge discharge despite long history).
    let post_charge = sample_series(
        now - 7200,
        &[
            (0, 70, false, false),
            (30, 60, false, false),
            (60, 50, false, false),
            (105, 95, true, false),
            (110, 95, false, false),
            (120, 94, false, false),
        ],
    );
    assert_eq!(
        estimate_measured_discharge(&post_charge, now, 94, false, false, false, false),
        ForecastOutcome::Unavailable(ForecastUnavailableReason::NotEnoughHistory)
    );

    // 4. Coarse source or 25%-stepped series -> withheld.
    let coarse_steps = sample_series(
        now - 4 * 3_600,
        &[
            (0, 100, false, false),
            (60, 100, false, false),
            (120, 75, false, false),
            (180, 75, false, false),
            (240, 50, false, false),
        ],
    );
    assert_eq!(
        estimate_measured_discharge(&coarse_steps, now, 50, false, false, false, false),
        ForecastOutcome::Unavailable(ForecastUnavailableReason::CoarseLevel)
    );
    assert_eq!(
        estimate_measured_discharge(&coarse_steps, now, 50, false, false, false, true),
        ForecastOutcome::Unavailable(ForecastUnavailableReason::CoarseLevel)
    );

    // 5. Erratic bouncing readings -> withheld.
    let erratic = sample_series(
        now - 3 * 3_600,
        &[
            (0, 80, false, false),
            (30, 70, false, false),
            (60, 77, false, false),
            (90, 65, false, false),
            (120, 72, false, false),
            (180, 60, false, false),
        ],
    );
    assert_eq!(
        estimate_measured_discharge(&erratic, now, 60, false, false, false, false),
        ForecastOutcome::Unavailable(ForecastUnavailableReason::ErraticReadings)
    );

    // 6. Sleeping or disconnected -> withheld.
    assert_eq!(
        estimate_measured_discharge(&erratic, now, 60, false, true, false, false),
        ForecastOutcome::Unavailable(ForecastUnavailableReason::Sleeping)
    );
    assert_eq!(
        estimate_measured_discharge(&erratic, now, 0, false, false, true, false),
        ForecastOutcome::Unavailable(ForecastUnavailableReason::Disconnected)
    );
}

#[test]
fn earbud_grouping_merges_left_right_and_case_under_one_device() {
    let mut left = BluetoothBatteryDevice::new(
        "bt:AABBCCDDEEFF#1".to_owned(),
        "Wireless Earbuds (Left)".to_owned(),
        84,
        BluetoothDeviceKind::Headphones,
    );
    left.source_label = "BLE GATT".to_owned();
    let mut right = BluetoothBatteryDevice::new(
        "bt:AABBCCDDEEFF#2".to_owned(),
        "Wireless Earbuds (Right)".to_owned(),
        76,
        BluetoothDeviceKind::Headphones,
    );
    right.source_label = "BLE GATT".to_owned();
    let mut case = BluetoothBatteryDevice::new(
        "bt:AABBCCDDEEFF#3".to_owned(),
        "Wireless Earbuds (Case)".to_owned(),
        52,
        BluetoothDeviceKind::Headphones,
    );
    case.charging = true;
    case.source_label = "BLE GATT".to_owned();
    let mouse = BluetoothBatteryDevice::new(
        "hid:046D:C547:ABCD".to_owned(),
        "Wireless Mouse".to_owned(),
        88,
        BluetoothDeviceKind::Mouse,
    );

    let grouped = group_wireless_devices(&[left, right, case, mouse]);
    assert_eq!(grouped.len(), 2);
    let buds = &grouped[0];
    assert!(buds.is_earbuds);
    assert_eq!(buds.name, "Wireless Earbuds");
    assert_eq!(
        buds.percent, 76,
        "representative percent is min of left/right buds"
    );
    assert_eq!(buds.earbud_parts.len(), 3);
    assert_eq!(buds.earbud_parts[0].part, EarbudPartKind::Left);
    assert_eq!(buds.earbud_parts[1].part, EarbudPartKind::Right);
    assert_eq!(buds.earbud_parts[2].part, EarbudPartKind::Case);
    assert!(buds.earbud_parts[2].charging);
    assert_eq!(buds.member_ids.len(), 3);
}

#[test]
fn earbud_grouping_supports_bare_primary_numeric_hints_and_razer_lr_suffixes() {
    // BLE GATT multi-part earbuds with bare base ID + #2/#3 numeric labels.
    let ble_l = BluetoothBatteryDevice::new(
        "bt:AABBCCDDEEFF".to_owned(),
        "Buds Pro (1)".to_owned(),
        85,
        BluetoothDeviceKind::Headphones,
    );
    let ble_r = BluetoothBatteryDevice::new(
        "bt:AABBCCDDEEFF#2".to_owned(),
        "Buds Pro (2)".to_owned(),
        80,
        BluetoothDeviceKind::Headphones,
    );
    let ble_c = BluetoothBatteryDevice::new(
        "bt:AABBCCDDEEFF#3".to_owned(),
        "Buds Pro (3)".to_owned(),
        60,
        BluetoothDeviceKind::Headphones,
    );

    // Razer Hammerhead V3 X with non-BT logical ID + #2 and (L)/(R) suffixes.
    let rz_r = BluetoothBatteryDevice::new(
        "razer_audio:1532:0A64:1#2".to_owned(),
        "Razer Hammerhead V3 X (R)".to_owned(),
        72,
        BluetoothDeviceKind::Headphones,
    );
    let rz_l = BluetoothBatteryDevice::new(
        "razer_audio:1532:0A64:1".to_owned(),
        "Razer Hammerhead V3 X (L)".to_owned(),
        78,
        BluetoothDeviceKind::Headphones,
    );

    // Non-headphone #2 component (e.g., mouse + charging dock) must NOT be grouped as earbuds.
    let mouse = BluetoothBatteryDevice::new(
        "bt:112233445566".to_owned(),
        "Pro Mouse".to_owned(),
        90,
        BluetoothDeviceKind::Mouse,
    );
    let dock = BluetoothBatteryDevice::new(
        "bt:112233445566#2".to_owned(),
        "Pro Mouse (2)".to_owned(),
        100,
        BluetoothDeviceKind::Mouse,
    );

    // Headset with spare battery keeps secondary_level intact.
    let mut nova = BluetoothBatteryDevice::new(
        "steelseries:1038:12E0:1".to_owned(),
        "Arctis Nova Pro Wireless".to_owned(),
        0,
        BluetoothDeviceKind::Headphones,
    );
    nova.connected = false;
    nova.stale = false;
    nova.secondary_level = Some(87);

    let grouped = group_wireless_devices(&[ble_l, ble_r, ble_c, rz_r, rz_l, mouse, dock, nova]);
    assert_eq!(grouped.len(), 5);

    let buds = grouped
        .iter()
        .find(|g| g.id == "bt:AABBCCDDEEFF")
        .expect("BLE buds group");
    assert!(buds.is_earbuds);
    assert_eq!(buds.name, "Buds Pro");
    assert_eq!(buds.percent, 80);
    assert_eq!(buds.earbud_parts.len(), 3);
    assert_eq!(buds.earbud_parts[0].part, EarbudPartKind::Left);
    assert_eq!(buds.earbud_parts[1].part, EarbudPartKind::Right);
    assert_eq!(buds.earbud_parts[2].part, EarbudPartKind::Case);

    let hammerhead = grouped
        .iter()
        .find(|g| g.id == "razer_audio:1532:0A64:1")
        .expect("Razer Hammerhead group uses canonical base id");
    assert!(hammerhead.is_earbuds);
    assert_eq!(hammerhead.name, "Razer Hammerhead V3 X");
    assert_eq!(hammerhead.percent, 72);
    assert_eq!(hammerhead.earbud_parts.len(), 2);
    assert_eq!(hammerhead.earbud_parts[0].part, EarbudPartKind::Left);
    assert_eq!(hammerhead.earbud_parts[1].part, EarbudPartKind::Right);

    let headset = grouped
        .iter()
        .find(|g| g.id == "steelseries:1038:12E0:1")
        .expect("Nova Pro row");
    assert!(!headset.connected && !headset.stale);
    assert_eq!(headset.secondary_level, Some(87));
}
