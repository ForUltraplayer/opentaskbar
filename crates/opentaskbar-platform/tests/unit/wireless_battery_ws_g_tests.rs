#![allow(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::decimal_bitwise_operands)]
use super::*;

#[test]
fn ws4_loopback_endpoints_are_strictly_local() {
    assert_eq!(
        parse_loopback_endpoint("ws://127.0.0.1:9010", 9010, true).as_deref(),
        Some("127.0.0.1:9010")
    );
    assert_eq!(
        parse_loopback_endpoint("http://localhost:57342", 57342, false).as_deref(),
        Some("localhost:57342")
    );
    assert!(parse_loopback_endpoint("ws://evil.example.com:9010", 9010, true).is_none());
    assert!(parse_loopback_endpoint("http://127.0.0.1:9011", 9010, false).is_none());
    assert_eq!(url_port("http://127.0.0.1:57342/battery"), Some(57342));
}

#[test]
fn ws4_ghub_and_steelseries_parsers_feed_aggregator_shape() {
    let ghub = r#"{"devices":[{"name":"G Pro","id":"mouse-1","battery":75,"charging":true}]}"#;
    let parsed = parse_ghub_json(ghub);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].level, 75);
    let wireless = reading(
        format!("ghub:{}", parsed[0].id),
        parsed[0].name.clone(),
        percent_01(parsed[0].level),
        parsed[0].connected,
        parsed[0].charging,
        parsed[0].source,
    );
    assert_eq!(wireless.level_percent(), 75);
    assert_eq!(wireless.source, BatterySource::LogitechGHub);

    let gg = r#"{"batteryLevel":42,"deviceName":"Arctis"}"#;
    let parsed = parse_steelseries_gg_json(gg);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].level, 42);
}

#[test]
fn ws4_aggregator_converts_live_readings_and_honours_poll_interval() {
    let dock = opentaskbar_core::settings::DockSettings {
        wireless_battery_poll_seconds: 15,
        ..Default::default()
    };
    let agg = AggregatorSettings::from(&dock);
    let live = reading(
        "bt-pnp:1".into(),
        "Headset".into(),
        0.8,
        true,
        false,
        BatterySource::Bluetooth,
    );
    let battery = to_battery_reading(&live);
    assert_eq!(battery.level, 80);
    let restored = to_wireless_reading(battery);
    assert_eq!(restored.level_percent(), 80);
    assert_eq!(restored.source, BatterySource::Bluetooth);
    assert_eq!(agg.poll_seconds_clamped(), 15);
    // The cache gate is keyed by the setting; no hardware is needed here.
    assert!(cached_aggregate().is_none_or(|items| items.len() <= 64));
}

fn desc(vid: u16, pid: u16, page: u16, len: u16) -> HidInterfaceDescriptor {
    HidInterfaceDescriptor {
        vendor_id: vid,
        product_id: pid,
        usage_page: page,
        usage: 0,
        input_report_length: len,
        output_report_length: len,
        feature_report_length: len,
        product_name: "Test Device".into(),
        path: String::new(),
    }
}

#[test]
fn asus_rog_vendor() {
    let mut report = vec![0u8; 64];
    report[0] = 0x12;
    report[1] = 0x07;
    report[4] = 68;
    report[5] = 1;
    let r = parse_asus_rog(&report, "asus", "ROG Harpe").unwrap();
    assert_eq!(r.level, 68);
    assert!(r.charging);
    assert_eq!(r.source, BatterySource::AsusRogHid);
    assert!(is_asus_interface(&desc(0x0B05, 0x1234, 0xFF00, 64)));
}

/// Replies captured from a ROG Azoth Extreme on its cable and a Harpe Ace Extreme on an OMNI
/// receiver; the levels match what Armoury Crate shows.
#[test]
fn asus_rog_queries_follow_the_device_connection() {
    let mouse = AsusRogQuery::Mouse { report_id: 0x03 };
    let keyboard = AsusRogQuery::Keyboard { report_id: 0x02 };
    let omni = r"\?\hid#vid_0b05&pid_1ace&mi_02&col03#d&25cd057a&0&0002#{4d1e55b2}";
    assert_eq!(asus_rog_query(0x1ACE, omni), Some(mouse));
    assert_eq!(
        asus_rog_query(0x1ACE, &omni.replace("col03", "col02")),
        Some(keyboard)
    );
    assert_eq!(
        asus_rog_query(0x1ACE, &omni.replace("col03", "col01")),
        None
    );
    // Bug A4: cabled wireless ROG keyboards and mice are unblocked so charging is reported.
    assert_eq!(
        asus_rog_query(0x1B3F, ""),
        Some(AsusRogQuery::Keyboard { report_id: 0 })
    );
    assert_eq!(
        asus_rog_query(0x1B67, ""),
        Some(AsusRogQuery::Mouse { report_id: 0 })
    );
    assert_eq!(
        asus_rog_query(0x1A85, ""),
        Some(AsusRogQuery::Keyboard { report_id: 0 })
    );
    assert_eq!(
        asus_rog_query(0x1A94, ""),
        Some(AsusRogQuery::Mouse { report_id: 0 })
    );

    assert_eq!(&build_asus_request(mouse, 64)[..3], &[0x03, 0x12, 0x07]);
    assert_eq!(&build_asus_request(keyboard, 64)[..3], &[0x02, 0x12, 0x01]);
    assert_eq!(
        build_asus_request(AsusRogQuery::Keyboard { report_id: 0 }, 65).len(),
        65
    );

    let mut harpe = vec![0u8; 64];
    harpe[..13].copy_from_slice(&[3, 0x12, 7, 0, 0, 0x64, 2, 0x14, 0x46, 0x10, 0, 0, 1]);
    assert_eq!(parse_asus_rog_reply(mouse, &harpe), Some((100, false)));
    harpe[5] = 42;
    harpe[10] = 1;
    assert_eq!(parse_asus_rog_reply(mouse, &harpe), Some((42, true)));

    let mut azoth = vec![0u8; 65];
    azoth[..12].copy_from_slice(&[0, 0x12, 1, 0, 0, 0, 0x64, 2, 1, 1, 0x14, 0x64]);
    let wired = AsusRogQuery::Keyboard { report_id: 0 };
    assert_eq!(parse_asus_rog_reply(wired, &azoth), Some((100, true)));
    // The keyboard reply is not a mouse battery answer, and the other way round.
    assert_eq!(
        parse_asus_rog_reply(AsusRogQuery::Mouse { report_id: 0 }, &azoth),
        None
    );
}

#[test]
fn asus_rog_reply_rejects_errors_and_sleeping_peripherals() {
    let keyboard = AsusRogQuery::Keyboard { report_id: 0x02 };
    let mut error = vec![0u8; 64];
    error[..3].copy_from_slice(&[2, 0xFF, 0xAA]);
    assert!(!is_asus_reply(keyboard, &error));
    assert_eq!(parse_asus_rog_reply(keyboard, &error), None);

    let mouse = AsusRogQuery::Mouse { report_id: 0x03 };
    let mut asleep = vec![0u8; 64];
    asleep[..3].copy_from_slice(&[3, 0x12, 7]);
    assert_eq!(parse_asus_rog_reply(mouse, &asleep), None);
    asleep[5] = 101;
    assert_eq!(parse_asus_rog_reply(mouse, &asleep), None);
    assert_eq!(parse_asus_rog_reply(mouse, &asleep[..8]), None);
}

#[test]
fn corsair_bragi_and_legacy() {
    let mut level = vec![0u8; 64];
    level[0] = 0x09;
    level[1] = 0x02;
    level[2] = 0;
    level[3] = 0xE8;
    level[4] = 0x03; // 1000 permille = 100%
    assert_eq!(parse_corsair_bragi_level(&level), Some(100));
    let mut status = level.clone();
    status[3] = 1;
    status[4] = 0;
    assert_eq!(parse_corsair_bragi_charging(&status), Some(true));
    status[3] = 2;
    assert_eq!(parse_corsair_bragi_charging(&status), Some(false));
    let mut legacy = vec![0u8; 64];
    legacy[0] = 0x64;
    legacy[1] = 0x00;
    legacy[2] = 0x80 | 78; // bit 7 = mic boom flag, not battery
    legacy[3] = 0xB1; // linked status byte
    legacy[4] = 0x01;
    let r = parse_corsair_legacy(&legacy, "corsair", "Void Elite").unwrap();
    assert_eq!(r.level, 78);
    assert!(!r.charging);
    assert!(is_corsair_interface(&desc(0x1B1C, 1, 0xFF42, 64)));
    assert!(is_corsair_interface(&desc(0x1B1C, 0x0A55, 0xFFC5, 5)));
    assert!(!is_corsair_interface(&desc(0x1B1C, 0x0A55, 0xFFC2, 64)));
}

#[test]
fn hyperx_four_families() {
    for (page, _prefix) in [
        (0xFF00, 0x03),
        (0xFF13, 0x05),
        (0xFF90, 0x06),
        (0xFFC0, 0xC0),
    ] {
        let family = hyperx_family(page, 0x03F0).unwrap();
        let mut report = build_hyperx_request(family, 64);
        report[3] = 77;
        let parsed = parse_hyperx(family, &report, "hyperx", "Cloud").unwrap();
        assert_eq!(parsed.level, 77);
        assert!(hyperx_family(page, 0x0951).is_some());
    }
    assert!(hyperx_family(0xFF00, 0x0951).is_some());
    assert!(hyperx_family(0xFF00, 0x1234).is_none());
}

#[test]
fn compx_checksum_and_reports() {
    let request = build_compx_request();
    assert_eq!(compx_checksum(&request), 0x49);
    let mut reply = request;
    reply[6] = 55;
    reply[7] = 1;
    reply[8] = 0x0E;
    reply[9] = 0x74; // 3700 mV
    reply[16] = compx_checksum(&reply);
    assert!(parse_compx17(&reply, "atk", "ATK A9").is_some());
    let mut corrupt = build_compx_request();
    corrupt[6] = 42;
    corrupt[16] = 0; // wrong checksum -> reject (full 17-byte report)
    assert!(parse_compx17(&corrupt, "atk", "mouse").is_none());
    let mut atk9 = [0u8; 9];
    atk9[..6].copy_from_slice(&[0x82, 0x08, 0x02, 0, 0xFF, 0x03]);
    atk9[8] = 0x80 | 42;
    assert_eq!(parse_atk1k(&atk9, "atk1k", "ATK 1K").unwrap().level, 42);
    assert!(is_compx_vendor(0x3434) && is_compx_vendor(0x373B));
}

#[test]
fn keyboard_24g_protocol() {
    assert!(is_keyboard_24g(0x258A, 0x0001));
    assert!(is_keyboard_24g(0x3554, 0xFA09));
    let mut report = build_compx_request();
    report[6] = 60;
    report[16] = compx_checksum(&report);
    let r = parse_keyboard_24g(&report, 17, "kb", "AULA").unwrap();
    assert_eq!(r.source, BatterySource::Keyboard24gHid);
    assert_eq!(r.level, 60);
}

#[test]
fn gamepad_vendor_reports() {
    // USB report 0x01 is exactly 64 bytes; sticks rest at 0x80.
    let mut ds = vec![0u8; 64];
    ds[0] = 0x01;
    ds[1..5].fill(0x80);
    ds[53] = 0x05; // step 5 -> midpoint 55%, discharging
    assert_eq!(parse_dualsense(&ds, "ds", "DualSense").unwrap().level, 55);
    ds[53] = 0x1A; // charging (0x1), step 10 -> min(105, 100)
    let charged = parse_dualsense(&ds, "ds", "DualSense").unwrap();
    assert_eq!(charged.level, 100);
    assert!(charged.charging);
    ds[53] = 0x23; // full state overrides the step and stays charging (PS1)
    let full = parse_dualsense(&ds, "ds", "DualSense").unwrap();
    assert_eq!(full.level, 100);
    assert!(full.charging);
    ds[53] = 0xA0; // voltage error state
    assert!(parse_dualsense(&ds, "ds", "DualSense").is_none());
    // A zero-padded buffer (BT simple 0x01 report) is not "5%" / "0%".
    let mut padded = vec![0u8; 64];
    padded[0] = 0x01;
    assert!(parse_dualsense(&padded, "ds", "DualSense").is_none());
    // BT simple report read into a 78-byte buffer is not USB framing.
    let mut bt_simple = vec![0u8; 78];
    bt_simple[0] = 0x01;
    bt_simple[1] = 0x80;
    assert!(parse_dualsense(&bt_simple, "ds", "DualSense").is_none());

    let mut ds4 = vec![0u8; 64];
    ds4[0] = 0x01;
    ds4[1..5].fill(0x80);
    ds4[30] = 0x1A; // cable + step 10 -> 100% charging
    let r = parse_dualshock4(&ds4, "ds4", "DualShock 4").unwrap();
    assert_eq!(r.level, 100);
    assert!(r.charging);
    ds4[30] = 0x1B; // cable + full -> 100% charging (PS1)
    let r = parse_dualshock4(&ds4, "ds4", "DualShock 4").unwrap();
    assert_eq!(r.level, 100);
    assert!(r.charging);
    // Direct USB DS4 without cable bit is rejected (spoofed dongle guard); 0BA0 adapter accepts it.
    ds4[30] = 0x03;
    assert!(parse_dualshock4(&ds4, "ds4", "DS4").is_none());
    assert_eq!(
        parse_dualshock4_for_pid(DS4_DONGLE_PID, &ds4, "ds4", "DS4")
            .unwrap()
            .level,
        35
    );

    let mut sw = vec![0u8; 13];
    sw[0] = 0x30;
    sw[1] = 0x81;
    sw[2] = 0x70; // charging (0x10) + state 3 -> 75% (NT1 0/25/50/75/100 scale)
    let r = parse_switch_pro(&sw, "sw", "Switch Pro").unwrap();
    assert_eq!(r.level, 75);
    assert!(r.charging);
    sw[2] = 0x20; // state 1 -> 25%
    assert_eq!(parse_switch_pro(&sw, "sw", "Switch Pro").unwrap().level, 25);
    sw[2] = 0x00; // state 0 = empty, preserved as 0%
    assert_eq!(parse_switch_pro(&sw, "sw", "Switch Pro").unwrap().level, 0);
    sw[2] = 0xA0; // state 5 = reserved
    assert!(parse_switch_pro(&sw, "sw", "Switch Pro").is_none());
    ds[53] = 0x05;
    assert!(parse_gamepad(0x054C, 0x0CE6, &ds, "x", "x").is_some());
}

#[test]
fn logitech_ghub_loopback_json() {
    assert!(is_valid_ghub_uri("http://127.0.0.1:9010"));
    assert!(!is_valid_ghub_uri("https://evil.example.com"));
    let json = r#"{"devices":[{"name":"G Pro X","batteryLevel":73,"charging":false,"id":"1"}]}"#;
    let readings = parse_ghub_json(json);
    assert_eq!(readings.len(), 1);
    assert_eq!(readings[0].level, 73);
    assert_eq!(readings[0].source, BatterySource::LogitechGHub);
    let mut hidpp = [0u8; 7];
    hidpp[0] = 0x10;
    hidpp[2] = 60;
    hidpp[3] = 1;
    assert_eq!(parse_hidpp_battery_status(&hidpp), Some((60, true)));
}

#[test]
fn steelseries_coreprops_and_gg() {
    let json = r#"{"gcEndpoint":"http://127.0.0.1:8256/","other":1}"#;
    assert_eq!(
        parse_coreprops_endpoint(json).as_deref(),
        Some("http://127.0.0.1:8256/")
    );
    assert!(parse_coreprops_endpoint(r#"{"gcEndpoint":"https://evil.com"}"#).is_none());
    let gg = r#"{"headsets":[{"deviceName":"Arctis 7","battery":88,"charging":true}]}"#;
    let readings = parse_steelseries_gg_json(gg);
    assert_eq!(readings.len(), 1);
    assert_eq!(readings[0].level, 88);
    let mut hid = [0u8; 4];
    hid[1] = 0x02;
    hid[2] = 40;
    assert_eq!(parse_steelseries_hid(&hid, "ss", "Nova").unwrap().level, 40);
}

#[test]
fn ble_gatt_battery() {
    assert!(is_ble_aep_id("BTHENUM#{180F}_aep_1234"));
    // GATT BatteryLevel is a valid 0..100 byte; 0% is a genuine reading.
    assert_eq!(parse_ble_gatt(&[0], "ble", "Device").unwrap().level, 0);
    assert!(parse_ble_gatt(&[101], "ble", "Device").is_none());
    let r = parse_ble_gatt(&[92], "ble", "Device").unwrap();
    assert_eq!(r.level, 92);
    assert_eq!(r.source, BatterySource::BluetoothGatt);
}

#[test]
fn aggregator_outlier_guard() {
    let mut guard = OutlierGuard::default();
    let (level, guarded) = guard.check("dev", 90, 60);
    assert_eq!(level, 90);
    assert!(guarded);
    let (level, guarded) = guard.check("dev", 90, 55);
    assert_eq!(level, 55);
    assert!(!guarded);
    let (level, guarded) = guard.check("dev", 90, 89);
    assert_eq!(level, 89);
    assert!(!guarded);
}

#[test]
fn outlier_guard_survives_a_fresh_aggregator() {
    let key = "ws4-persistent-guard";
    persistent_guard().pending.remove(key);
    let (level, guarded) = persistent_guard().check(key, 90, 60);
    assert_eq!(level, 90);
    assert!(guarded, "first implausible drop must be held");

    // A new aggregator (as built on every poll) must inherit the doubt.
    let mut aggregator = WirelessBatteryAggregator::new(AggregatorSettings::default());
    aggregator.guard = persistent_guard().clone();
    let (level, guarded) = aggregator.guard.check(key, 90, 55);
    assert_eq!(level, 55);
    assert!(!guarded, "second consecutive drop must be accepted");
    *persistent_guard() = aggregator.guard;
    persistent_guard().pending.remove(key);
}

#[test]
fn disk_cache_handles_future_skew_and_minus_one_override() {
    let dir = std::env::temp_dir().join(format!("otb-wb-cache-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("cache.json");
    let wall_now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let document = serde_json::json!({
        "unknown": {
            "id": "unknown", "name": "Unknown", "level": -1,
            "charging": false, "source": 0, "age_secs": 0,
            "written_at": wall_now + 600
        },
        "fresh": {
            "id": "fresh", "name": "Headset", "level": 80,
            "charging": true, "source": 2, "age_secs": 0,
            "written_at": wall_now
        }
    });
    std::fs::write(&path, document.to_string()).unwrap();
    let mut aggregator =
        WirelessBatteryAggregator::new(AggregatorSettings::default()).with_cache_path(path.clone());
    aggregator.ensure_loaded(Instant::now());
    let unknown = &aggregator.cache["unknown"];
    assert_eq!(unknown.level, -1);
    assert_eq!(unknown.level_override.as_deref(), Some("-1"));
    assert!(unknown.stale);
    assert_eq!(aggregator.cache["fresh"].level, 80);

    aggregator.save(Instant::now());
    assert!(path.is_file());
    assert!(!path.with_extension("json.tmp").exists());
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("\"SampledAt\""));
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

#[test]
fn aggregator_settings_privacy_and_merge() {
    let mut settings = AggregatorSettings {
        poll_seconds: 999,
        ..Default::default()
    };
    settings.aliases.insert("id1".into(), "My Mouse".into());
    settings.ignored_devices.push("hidden".into());
    assert_eq!(settings.poll_seconds_clamped(), 300);
    let mut hidden = BatteryReading::new("hidden", "Hidden", 50, false, BatterySource::Bluetooth);
    let mut good = BatteryReading::new("id1", "Mouse", 80, false, BatterySource::AsusRogHid);
    assert!(settings.is_ignored(&hidden));
    assert_eq!(settings.display_name(&good), "My Mouse");
    hidden.name = "Hidden".into();
    let desc = [
        desc(0x2E3C, 0xC368, 0xFF00, 64),
        desc(0x0B05, 1, 0xFF00, 64),
    ];
    let summary = privacy_diagnostic_summary(&desc);
    assert!(!summary.contains("2E3C"));
    assert!(summary.contains("0B05"));
    let cache_path = std::env::temp_dir().join("otb-wireless-battery-test-cache.json");
    let _ = std::fs::remove_file(&cache_path);
    let mut agg = WirelessBatteryAggregator::new(settings).with_cache_path(cache_path.clone());
    good.name = "My Mouse".into();
    let result = agg.merge(vec![hidden, good]);
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].name, "My Mouse");
    let _ = std::fs::remove_file(cache_path);
}

#[test]
fn aggregator_settings_from_dock_settings() {
    let mut dock = opentaskbar_core::settings::DockSettings {
        wireless_battery_poll_seconds: 45,
        wireless_battery_low_threshold: 30,
        ..Default::default()
    };
    dock.ignored_wireless_devices.push("hidden".into());
    dock.wireless_device_aliases
        .insert("ID1".into(), "My Headset".into());
    dock.wireless_battery_listen_only = true;

    let agg = super::AggregatorSettings::from(&dock);
    assert_eq!(agg.poll_seconds, 45);
    assert_eq!(agg.poll_seconds_clamped(), 45);
    assert_eq!(agg.low_threshold, 30);
    assert!(agg.listen_only);
    let active = super::WirelessReading {
        id: "id1".into(),
        name: "Headset".into(),
        level_01: 0.5,
        sampled_at: Instant::now(),
        is_connected: true,
        is_charging: false,
        source: BatterySource::AsusRogHid,
        stale: false,
        device_kind: WirelessDeviceKind::Headphones,
        secondary_level: None,
    };
    assert!(!agg.allows_reading(&active)); // listen-only excludes active HID probes
    assert_eq!(agg.display_name_of(&active), "My Headset");
    let hidden = super::WirelessReading {
        name: "Hidden Device".into(),
        ..active.clone()
    };
    assert!(!agg.allows_reading(&hidden));
    let passive = super::WirelessReading {
        source: BatterySource::Bluetooth,
        ..active
    };
    assert!(agg.allows_reading(&passive));
}

#[test]
fn keyboard_24g_sinowealth_0x83_and_checksum_validation() {
    // Sinowealth 64-byte response: [0x83, charging=1, level=77]
    let mut sino = vec![0u8; 64];
    sino[0] = 0x83;
    sino[1] = 1;
    sino[2] = 77;
    let r = parse_keyboard_24g(&sino, 64, "kbd:aula", "AULA F75").expect("Sinowealth 0x83");
    assert_eq!(r.level, 77);
    assert!(r.charging);
    assert_eq!(r.source, BatterySource::Keyboard24gHid);
    assert_eq!(r.device_kind, WirelessDeviceKind::Keyboard);

    // Leading 0x00 framed Sinowealth 0x83
    let mut framed = vec![0u8; 65];
    framed[1] = 0x83;
    framed[2] = 0;
    framed[3] = 52;
    let r2 =
        parse_keyboard_24g(&framed, 64, "kbd:rk", "Royal Kludge").expect("framed Sinowealth 0x83");
    assert_eq!(r2.level, 52);
    assert!(!r2.charging);

    // Invalid Sinowealth (0% or >100% or invalid charging flag)
    sino[2] = 0;
    assert!(parse_keyboard_24g(&sino, 64, "kbd:bad", "AULA").is_none());
    sino[2] = 101;
    assert!(parse_keyboard_24g(&sino, 64, "kbd:bad", "AULA").is_none());
    sino[1] = 2;
    sino[2] = 50;
    assert!(parse_keyboard_24g(&sino, 64, "kbd:bad", "AULA").is_none());

    // Glorious mouse PIDs on 0x258A must NOT be classified as 2.4G keyboards
    assert!(!is_keyboard_24g(0x258A, 0x2016));
    assert!(is_keyboard_24g(0x258A, 0x010C));
}

#[test]
fn steelseries_expanded_pids_and_spare_dock_battery_roundtrip() {
    assert_eq!(ss_protocol_for_pid(0x12E2), Some(SsProtocol::NovaPro));
    assert_eq!(ss_protocol_for_pid(0x12E6), Some(SsProtocol::NovaPro));
    assert_eq!(ss_protocol_for_pid(0x2240), Some(SsProtocol::Nova5));
    assert_eq!(ss_protocol_for_pid(0x162C), Some(SsProtocol::Keyboard));
    assert_eq!(ss_protocol_for_pid(0x1854), Some(SsProtocol::Mouse));
    assert_eq!(
        ss_device_kind(SsProtocol::Keyboard),
        WirelessDeviceKind::Keyboard
    );
    assert_eq!(
        ss_device_kind(SsProtocol::NovaPro),
        WirelessDeviceKind::Headphones
    );

    let live = reading_with_meta(
        "steelseries:1038:12E0:ABC".into(),
        "Arctis Nova Pro Wireless".into(),
        0.75,
        true,
        false,
        BatterySource::SteelSeriesHid,
        WirelessDeviceKind::Headphones,
        Some(0.20),
    );
    let br = to_battery_reading(&live);
    assert_eq!(br.secondary_level, Some(20));
    assert_eq!(br.device_kind, WirelessDeviceKind::Headphones);

    let cache_path = std::env::temp_dir().join(format!("otb-ss-spare-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&cache_path);
    let mut agg = WirelessBatteryAggregator::new(AggregatorSettings::default())
        .with_cache_path(cache_path.clone());
    let merged = agg.merge(vec![br]);
    assert_eq!(merged.len(), 1);
    let restored = to_wireless_reading(merged[0].clone());
    assert_eq!(restored.secondary_level, Some(0.20));
    assert_eq!(restored.device_kind, WirelessDeviceKind::Headphones);
    let _ = std::fs::remove_file(cache_path);
}

#[test]
fn dualsense_and_ds4_bluetooth_reports_parse() {
    // DualSense BT 0x31 report (battery at byte 54)
    let mut ds_bt = vec![0u8; 78];
    ds_bt[0] = 0x31;
    ds_bt[54] = 0x07; // discharging, step 7 -> midpoint 75%
    let parsed = parse_gamepad(0x054C, 0x0DF2, &ds_bt, "gp:edge", "DualSense Edge")
        .expect("DualSense BT 0x31");
    assert_eq!(parsed.level, 75);
    assert!(!parsed.charging);
    assert_eq!(parsed.device_kind, WirelessDeviceKind::Gamepad);

    // DualShock 4 BT 0x11 report (battery at byte 32)
    let mut ds4_bt = vec![0u8; 78];
    ds4_bt[0] = 0x11;
    ds4_bt[32] = 0x16; // cable + step 6 -> midpoint 65% charging
    let parsed4 = parse_gamepad(0x054C, 0x09CC, &ds4_bt, "gp:ds4", "DualShock 4")
        .expect("DualShock 4 BT 0x11");
    assert_eq!(parsed4.level, 65);
    assert!(parsed4.charging);
    assert_eq!(parsed4.device_kind, WirelessDeviceKind::Gamepad);
}

#[test]
fn corsair_bragi_both_endpoints_and_probe_policy_gating() {
    let req08 = build_bragi_request(0x08, BRAGI_PROPERTY_LEVEL, 64);
    assert_eq!(req08[0], 0x08);
    assert_eq!(&req08[1..4], &[0x02, 0x0F, 0x00]);
    let req09 = build_bragi_request(0x09, BRAGI_PROPERTY_STATUS, 65);
    assert_eq!(req09[0], 0x00);
    assert_eq!(req09[1], 0x09);
    assert_eq!(&req09[2..5], &[0x02, 0x10, 0x00]);

    let listen_only_policy = ProbePolicy {
        listen_only: true,
        multi_brand_enabled: true,
        disabled_vendors: Vec::new(),
    };
    assert!(!listen_only_policy.allows_source(BatterySource::AsusRogHid));
    assert!(!listen_only_policy.allows_source(BatterySource::CorsairHid));
    assert!(!listen_only_policy.allows_source(BatterySource::HyperXHid));
    assert!(!listen_only_policy.allows_source(BatterySource::CompxAtkVxe));
    assert!(!listen_only_policy.allows_source(BatterySource::Keyboard24gHid));
    assert!(!listen_only_policy.allows_source(BatterySource::RazerHid));
    assert!(listen_only_policy.allows_source(BatterySource::GamepadHid));
    assert!(listen_only_policy.allows_source(BatterySource::Bluetooth));

    let no_multi_brand = ProbePolicy {
        listen_only: false,
        multi_brand_enabled: false,
        disabled_vendors: Vec::new(),
    };
    assert!(!no_multi_brand.allows_source(BatterySource::AsusRogHid));
    assert!(!no_multi_brand.allows_source(BatterySource::CompxAtkVxe));
    assert!(no_multi_brand.allows_source(BatterySource::LogitechHidPlusPlus));

    let disabled_vendor = ProbePolicy {
        listen_only: false,
        multi_brand_enabled: true,
        disabled_vendors: vec!["Corsair".into(), "glorious".into(), "zowie".into()],
    };
    assert!(!disabled_vendor.allows_source(BatterySource::CorsairHid));
    assert!(disabled_vendor.allows_source(BatterySource::AsusRogHid));
    assert!(disabled_vendor.is_vid_disabled(0x258A, "Glorious Model O 2"));
    assert!(disabled_vendor.is_vid_disabled(0x3057, "ZOWIE U2"));
    assert!(!disabled_vendor.is_vid_disabled(0x372E, "Lamzu Maya"));
}

#[test]
fn razer_reply_tx_id_distinguishes_hyperspeed_slots() {
    let mut reply_a = vec![0u8; RAZER_BUFFER_LEN];
    reply_a[1] = RAZER_STATUS_SUCCESS;
    reply_a[2] = 0x1F;
    reply_a[7] = RAZER_COMMAND_CLASS_POWER;
    reply_a[8] = RAZER_CMD_BATTERY;
    reply_a[10] = 180;
    reply_a[89] = razer_xor_crc(&reply_a);
    assert_eq!(razer_reply_tx_id(&reply_a), Some(0x1F));
    assert_eq!(razer_parse_reply(&reply_a, RAZER_CMD_BATTERY), Some(180));

    let mut reply_b = reply_a.clone();
    reply_b[2] = 0x3F;
    reply_b[10] = 90;
    reply_b[89] = razer_xor_crc(&reply_b);
    assert_eq!(razer_reply_tx_id(&reply_b), Some(0x3F));
    assert_eq!(razer_parse_reply(&reply_b, RAZER_CMD_BATTERY), Some(90));
}

fn temp_cache(tag: &str) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!("otb-wb-{tag}-{}-{unique}.json", std::process::id()))
}

#[test]
fn accuracy_live_gatt_beats_windows_pnp_for_same_physical_device() {
    let gatt = reading_with_meta(
        bt_physical_id(0xA0B1_C2D3_E4F5),
        "Buds".into(),
        0.42,
        true,
        false,
        BatterySource::BluetoothGatt,
        WirelessDeviceKind::Headphones,
        None,
    );
    let pnp = reading_with_meta(
        bt_physical_id(0xA0B1_C2D3_E4F5),
        "Buds".into(),
        0.80,
        true,
        false,
        BatterySource::Bluetooth,
        WirelessDeviceKind::Headphones,
        None,
    );
    assert!(prefer(&gatt, &pnp));
    assert!(!prefer(&pnp, &gatt));
    let path = temp_cache("gatt-vs-pnp");
    let mut agg =
        WirelessBatteryAggregator::new(AggregatorSettings::default()).with_cache_path(path.clone());
    let merged = agg.merge(vec![to_battery_reading(&pnp), to_battery_reading(&gatt)]);
    assert_eq!(merged.len(), 1, "one physical battery -> one row");
    assert_eq!(merged[0].level, 42);
    assert_eq!(merged[0].source, BatterySource::BluetoothGatt);
    let _ = std::fs::remove_file(path);
}

#[test]
fn accuracy_disconnected_device_expires_after_31_minutes_without_renewal() {
    let path = temp_cache("expiry31");
    let id = "hid:046D:C52B:EXPIRY31";
    let now = Instant::now();
    let wall0 = wall_clock_secs();
    let mut live = BatteryReading::new(id, "Mouse", 70, false, BatterySource::LogitechHidPlusPlus);
    live.sampled_unix = Some(wall0);
    let mut agg =
        WirelessBatteryAggregator::new(AggregatorSettings::default()).with_cache_path(path.clone());
    let first = agg.merge_at(vec![live], now, wall0);
    assert_eq!(first.len(), 1);
    assert!(first[0].connected && !first[0].stale);
    for minute in 1..=31u64 {
        let wall = wall0 + minute * 60;
        // The device keeps being "seen" as a last-known value (registry / cached PnP).
        let mut echo =
            BatteryReading::new(id, "Mouse", 70, false, BatterySource::LogitechHidPlusPlus);
        echo.connected = false;
        echo.stale = true;
        echo.sampled_unix = Some(wall);
        // Production rebuilds the aggregator (and reloads the disk cache) every poll.
        let mut agg = WirelessBatteryAggregator::new(AggregatorSettings::default())
            .with_cache_path(path.clone());
        let rows = agg.merge_at(vec![echo], now, wall);
        if minute <= 30 {
            assert_eq!(rows.len(), 1, "minute {minute}: retained as last-known");
            assert!(rows[0].stale && !rows[0].connected);
            assert_eq!(
                rows[0].sampled_unix,
                Some(wall0),
                "minute {minute}: sample time must never renew"
            );
        } else {
            assert!(rows.is_empty(), "minute {minute}: must have expired");
        }
    }
    let mut echo = BatteryReading::new(id, "Mouse", 70, false, BatterySource::LogitechHidPlusPlus);
    echo.connected = false;
    echo.stale = true;
    let mut agg =
        WirelessBatteryAggregator::new(AggregatorSettings::default()).with_cache_path(path.clone());
    assert!(
        agg.merge_at(vec![echo], now, wall0 + 40 * 60).is_empty(),
        "a stale re-report must not resurrect an expired device"
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn accuracy_identical_name_peripherals_stay_separate_rows() {
    let path = temp_cache("same-name");
    let a = BatteryReading::new(
        "logitech:046D:C548:AAAA1111:01",
        "MX Master 3",
        30,
        false,
        BatterySource::LogitechHidPlusPlus,
    );
    let b = BatteryReading::new(
        "logitech:046D:C548:BBBB2222:01",
        "MX Master 3",
        90,
        false,
        BatterySource::LogitechHidPlusPlus,
    );
    let mut agg =
        WirelessBatteryAggregator::new(AggregatorSettings::default()).with_cache_path(path.clone());
    let rows = agg.merge(vec![a, b]);
    assert_eq!(rows.len(), 2);
    let mut levels: Vec<i32> = rows.iter().map(|r| r.level).collect();
    levels.sort_unstable();
    assert_eq!(levels, vec![30, 90]);
    let _ = std::fs::remove_file(path);
}

#[test]
fn forced_refresh_bypasses_the_aggregate_reuse_window() {
    let just_now = Instant::now();
    assert!(aggregate_is_reusable(
        just_now,
        Duration::from_secs(30),
        false
    ));
    assert!(!aggregate_is_reusable(
        just_now,
        Duration::from_secs(30),
        true
    ));
}

#[test]
fn unknown_charge_is_preserved_not_clamped_to_zero() {
    let mut unknown = BatteryReading::new("hid:1:2", "Pad", 0, false, BatterySource::StandardHid);
    unknown.level = -1;
    let wireless = to_wireless_reading(unknown);
    assert_eq!(wireless.level_percent_opt(), None);
    let back = to_battery_reading(&wireless);
    assert_eq!(back.level, -1);
}

#[test]
fn large_drop_guard_holds_only_uncertain_sources() {
    let path = temp_cache("drop-guard");
    let now = Instant::now();
    let wall = wall_clock_secs();
    let mk = |source, level| {
        let mut r = BatteryReading::new("bt:0000000000AB", "Buds", level, false, source);
        r.sampled_unix = Some(wall);
        r
    };
    let mut agg =
        WirelessBatteryAggregator::new(AggregatorSettings::default()).with_cache_path(path.clone());
    agg.merge_at(vec![mk(BatterySource::BluetoothGatt, 90)], now, wall);
    let rows = agg.merge_at(vec![mk(BatterySource::BluetoothGatt, 40)], now, wall + 30);
    assert_eq!(rows[0].level, 40, "verified live GATT drop is taken as-is");

    let pnp_key = "bt:0000000000ac";
    let mk_pnp = |level| {
        let mut r = BatteryReading::new(pnp_key, "Head", level, false, BatterySource::Bluetooth);
        r.sampled_unix = Some(wall);
        r
    };
    agg.merge_at(vec![mk_pnp(90)], now, wall);
    let held = agg.merge_at(vec![mk_pnp(40)], now, wall + 30);
    let row = held.iter().find(|r| r.id == pnp_key).unwrap();
    assert_eq!(row.level, 90, "one implausible cached PnP drop is held");
    assert_eq!(
        row.sampled_unix,
        Some(wall),
        "held sample keeps its sample time"
    );
    agg.guard.pending.remove(&physical_key(pnp_key));
    let _ = std::fs::remove_file(path);
}

#[test]
fn asus_rog_chakram_x_65_byte_layout_reports_57_percent() {
    let mut reply = vec![0u8; 65];
    reply[0] = 0x00;
    reply[1] = ASUS_CMD_CATEGORY;
    reply[2] = ASUS_CMD_GET_BATTERY;
    reply[5] = 0x39;
    reply[6] = 0xFF; // not a charge state on this layout
    reply[10] = 0x00;
    let parsed = parse_asus_rog(&reply, "rog", "ROG Chakram X").expect("Chakram X");
    assert_eq!(parsed.level, 57);
    assert!(!parsed.charging);
}

#[test]
fn ghub_battery_state_integer_one_is_one_percent() {
    let state = |pct: &str| {
        format!(
            r#"{{"msgId":"ot-b0","path":"/battery/dev00000001/state","result":{{"code":"SUCCESS"}},"payload":{{"percentage":{pct},"charging":true}}}}"#
        )
    };
    assert_eq!(parse_ghub_battery_state(&state("1")), Some((1, true)));
    assert_eq!(parse_ghub_battery_state(&state("1.0")), Some((1, true)));
    assert_eq!(parse_ghub_battery_state(&state("0.5")), Some((50, true)));
    assert_eq!(parse_ghub_battery_state(&state("100")), Some((100, true)));
    assert_eq!(parse_ghub_battery_state(&state("101")), None);
    assert_eq!(
        parse_ghub_battery_state(r#"{"result":{"code":"NO_SUCH_PATH"},"payload":{}}"#),
        None
    );
    let list = r#"{"path":"/devices/list","payload":{"deviceInfos":[{"id":"dev00000001","extendedDisplayName":"PRO X SUPERLIGHT 2","capabilities":{"hasBatteryStatus":true}},{"id":"dev00000002","displayName":"G915","capabilities":{"hasBatteryStatus":false}}]}}"#;
    assert_eq!(
        parse_ghub_device_list(list),
        vec![("dev00000001".to_owned(), "PRO X SUPERLIGHT 2".to_owned())]
    );
    // Integer 1 inside loopback JSON is 1%, and a nameless SteelSeries device is not
    // labelled "Logitech".
    let gg = parse_steelseries_gg_json(r#"{"devices":[{"battery":1}]}"#);
    assert_eq!(gg[0].level, 1);
    assert_eq!(gg[0].name, "SteelSeries Wireless");
}

#[test]
fn steelseries_nova7_direct_vs_discrete_and_nova5_offsets() {
    assert_eq!(ss_protocol_for_pid(0x227E), Some(SsProtocol::NovaDirect));
    assert_eq!(ss_protocol_for_pid(0x2258), Some(SsProtocol::NovaDirect));
    assert_eq!(ss_protocol_for_pid(0x2202), Some(SsProtocol::Nova7));
    assert_eq!(ss_protocol_for_pid(0x2236), Some(SsProtocol::Arctis7Plus));
    assert_eq!(ss_protocol_for_pid(0x12C2), Some(SsProtocol::Arctis9));

    let req = ss_build_request(SsProtocol::Nova7, 65, true);
    assert_eq!(&req[..2], &[0x00, 0xB0], "Nova 7 uses report id 0 + B0");
    let req = ss_build_request(SsProtocol::NovaPro, 64, false);
    assert_eq!(&req[..2], &[0x06, 0xB0], "Nova Pro uses report id 6");
    let req = ss_build_request(SsProtocol::Arctis9, 65, false);
    assert_eq!(&req[..2], &[0x00, 0x20]);

    let mut frame = vec![0u8; 65];
    frame[1] = 0xB0;
    frame[2] = 0x00; // r[1] == 0x00 must NOT be rejected
    frame[3] = 2; // discrete step 2 of 4 -> 50%
    frame[4] = 0x03; // r[3] == 0x03 discharging (online)
    let discrete = ss_parse(SsProtocol::Nova7, &frame).expect("Nova 7 discrete");
    assert!((discrete.level - 0.5).abs() < f32::EPSILON);
    assert!(discrete.connected && !discrete.charging);
    // Gen 1 firmware reporting >4 in r[2] uses direct percent (5..=100%).
    frame[3] = 42;
    let direct_gen1 = ss_parse(SsProtocol::Nova7, &frame).expect("Nova 7 direct % > 4");
    assert!((direct_gen1.level - 0.42).abs() < 1e-6);
    let direct = ss_parse(SsProtocol::NovaDirect, &frame).expect("Gen 2 direct %");
    assert!((direct.level - 0.42).abs() < 1e-6);
    // r[3] == 0x00 is offline on Nova 7 / Gen 2.
    frame[4] = 0x00;
    assert!(!ss_parse(SsProtocol::NovaDirect, &frame).unwrap().connected);
    // r[3] == 0x02 is charging on Nova 7 (spec vector: B0 00 03 02 00 00 00 -> 75% charging).
    frame[3] = 3;
    frame[4] = 0x02;
    let chg = ss_parse(SsProtocol::Nova7, &frame).expect("Nova 7 charging r[3]==02");
    assert!((chg.level - 0.75).abs() < f32::EPSILON);
    assert!(chg.connected && chg.charging);

    let mut arctis7p = vec![0u8; 65];
    arctis7p[1] = 0xB0;
    arctis7p[2] = 0x03; // online
    arctis7p[3] = 3; // 75%
    arctis7p[4] = 0x01; // charging
    let a7p = ss_parse(SsProtocol::Arctis7Plus, &arctis7p).expect("Arctis 7+ online");
    assert!((a7p.level - 0.75).abs() < f32::EPSILON);
    assert!(a7p.connected && a7p.charging);
    arctis7p[2] = 0x01; // offline
    assert!(
        !ss_parse(SsProtocol::Arctis7Plus, &arctis7p)
            .unwrap()
            .connected
    );
    // Zero-filled echoed request buffer must be rejected, never reported as connected 0%.
    let mut echoed = vec![0u8; 65];
    echoed[1] = 0xB0;
    assert!(ss_parse(SsProtocol::Arctis7Plus, &echoed).is_none());
    assert!(ss_parse(SsProtocol::Nova5, &echoed).is_none());

    let mut nova5 = vec![0u8; 65];
    nova5[1] = 0xB0;
    nova5[2] = 0x01; // byte 1: online
    nova5[4] = 63; // byte 3: level
    nova5[5] = 0x01; // byte 4: charging
    let parsed = ss_parse(SsProtocol::Nova5, &nova5).expect("Nova 5");
    assert!((parsed.level - 0.63).abs() < 1e-6);
    assert!(parsed.charging && parsed.connected);
    nova5[2] = 0x02; // offline
    assert!(!ss_parse(SsProtocol::Nova5, &nova5).unwrap().connected);

    let mut arctis9 = vec![0u8; 65];
    arctis9[1] = 0xAA; // Arctis 9 response header
    arctis9[2] = 0x01; // online
    arctis9[4] = 0x9A;
    arctis9[5] = 0x01;
    let parsed = ss_parse(SsProtocol::Arctis9, &arctis9).expect("Arctis 9");
    assert!((parsed.level - 1.0).abs() < f32::EPSILON);
    assert!(parsed.connected && parsed.charging);
    arctis9[2] = 0x00; // offline
    assert!(!ss_parse(SsProtocol::Arctis9, &arctis9).unwrap().connected);
    // Raw values outside 0x64..=0x9A clamp into 0..=100% instead of being rejected.
    arctis9[2] = 0x01;
    arctis9[4] = 0x50;
    let low = ss_parse(SsProtocol::Arctis9, &arctis9).expect("Arctis 9 clamps below 0x64");
    assert!((low.level - 0.0).abs() < f32::EPSILON);
    arctis9[4] = 0xA0;
    let high = ss_parse(SsProtocol::Arctis9, &arctis9).expect("Arctis 9 clamps above 0x9A");
    assert!((high.level - 1.0).abs() < f32::EPSILON);
    arctis9[1] = 0x00; // missing 0xAA header must be rejected
    arctis9[4] = 0x9A;
    assert!(ss_parse(SsProtocol::Arctis9, &arctis9).is_none());
}

fn value_caps(page: u16, usage: u16) -> HidpValueCaps {
    let mut caps: HidpValueCaps = unsafe { std::mem::zeroed() };
    caps.usage_page = page;
    caps.usage_or_usage_min = usage;
    caps
}

#[test]
fn standard_hid_rejects_overload_and_preserves_zero_percent() {
    assert_eq!(match_battery_usage(&value_caps(0x0084, 0x0065)), None);
    assert_eq!(match_battery_usage(&value_caps(0x0085, 0x0066)), None);
    assert_eq!(
        match_battery_usage(&value_caps(0x0085, 0x0065)),
        Some((0x0085, 0x0065))
    );
    assert_eq!(
        match_battery_usage(&value_caps(0x0006, 0x0020)),
        Some((0x0006, 0x0020))
    );
    let cap = BatteryValueCap {
        is_feature: true,
        report_id: 1,
        usage_page: 0x0085,
        usage: 0x0065,
        link_collection: 0,
        logical_min: 0,
        logical_max: 100,
        bit_size: 8,
    };
    assert_eq!(direct_byte_report(0, &cap), Some((0, false)), "0% is real");
    assert_eq!(direct_byte_report(101, &cap), None);
    let signed = BatteryValueCap {
        logical_min: -128,
        logical_max: 127,
        ..cap.clone()
    };
    assert_eq!(signed_usage_value(0xFF, &signed), -1);
    assert_eq!(direct_byte_report(0x80, &signed), Some((0, false)));
    let signed32 = BatteryValueCap {
        logical_min: -100,
        logical_max: 100,
        bit_size: 32,
        ..cap.clone()
    };
    assert_eq!(signed_usage_value(0xFFFF_FFFF, &signed32), -1);
    assert_eq!(signed_usage_value((-100i32) as u32, &signed32), -100);
    assert_eq!(
        direct_byte_report((-100i32) as u32, &signed32),
        Some((0, false))
    );
    assert_eq!(direct_byte_report(0, &signed32), Some((50, false)));
    assert_eq!(direct_byte_report(100, &signed32), Some((100, false)));
    assert_eq!(
        normalize_logical_to_percent(i64::from(u32::MAX), 0, 100),
        -1
    );
}

#[test]
fn bragi_status_reply_is_never_a_level() {
    assert_eq!(bragi_charging_state(1), Some(true));
    assert_eq!(bragi_charging_state(2), Some(false));
    assert_eq!(bragi_charging_state(500), None);
    // A `1` here is 0.1% -> 0%, never "1%" from a misrouted status answer.
    assert_eq!(bragi_level_percent(1), Some(0));
    assert_eq!(bragi_level_percent(550), Some(55));
    assert_eq!(bragi_level_percent(1001), None);
    let mut reply = vec![0u8; 64];
    reply[0] = 0x01; // channel 1 = route 0x09
    reply[1] = 0x02;
    reply[2] = 0x00;
    reply[3] = 0x26;
    reply[4] = 0x02;
    assert!(is_bragi_reply_for(&reply, 0x09));
    assert!(!is_bragi_reply_for(&reply, 0x08));
    assert_eq!(parse_bragi_value(&reply, 0x09), Some(550));
    reply[2] = 0x05; // "no such property"
    assert!(!is_bragi_reply_for(&reply, 0x09));
}

#[test]
fn compx_atk_frames_require_checksum_and_reject_levels_above_100() {
    let mut padded = vec![0u8; 64];
    let mut frame = build_compx_request();
    frame[6] = 61;
    frame[16] = compx_checksum(&frame);
    padded[..17].copy_from_slice(&frame);
    assert_eq!(parse_compx_nordic(&padded, "c", "Mouse").unwrap().level, 61);
    padded[16] ^= 0x01;
    assert!(parse_compx_nordic(&padded, "c", "Mouse").is_none());
    let mut atk = [0u8; 9];
    atk[..6].copy_from_slice(&[0x82, 0x08, 0x02, 0x00, 0xFF, 0x03]);
    atk[8] = 0x7F; // 127 in the 7-bit field
    assert!(parse_atk1k(&atk, "atk", "ATK").is_none());
}

#[test]
fn bluetooth_identity_comes_from_the_address_not_the_name() {
    assert_eq!(
        bt_address_from_instance(r"BTHLE\Dev_a0b1c2d3e4f5\8&1234&0&A0B1C2D3E4F5"),
        Some(0xA0B1_C2D3_E4F5)
    );
    assert_eq!(
        bt_address_from_instance(
            r"BTHENUM\{0000111E-0000-1000-8000-00805F9B34FB}_LOCALMFG&005D\7&2A1F6C3&0&A0B1C2D3E4F5_C00000000"
        ),
        Some(0xA0B1_C2D3_E4F5)
    );
    assert_eq!(
        bt_address_from_instance(r"BTHHFENUM\BthHFPAudio\8&3A2B&0&97"),
        None
    );
    assert_eq!(bt_physical_id(0xA0B1_C2D3_E4F5), "bt:A0B1C2D3E4F5");
    assert_eq!(physical_key("bt:A0B1C2D3E4F5"), "bt:a0b1c2d3e4f5");
    assert_eq!(
        physical_key("razer:1532:00B7:0A1B2C3D"),
        physical_key("hid:1532:00B7:0A1B2C3D")
    );
}

/// Pair list captured from an OMNI receiver with an Azoth Extreme and a Harpe Ace Extreme.
#[test]
fn asus_omni_tiles_take_the_paired_model_names() {
    let mut reply = vec![0u8; 64];
    reply[..13].copy_from_slice(&[1, 0xA0, 0, 2, 0, 0x42, 0x1B, 2, 4, 0x69, 0x1B, 3, 5]);
    let paired = parse_asus_omni_pair_list(&reply);
    assert_eq!(paired, vec![0x1B42, 0x1B69]);
    let keyboard = AsusRogQuery::Keyboard { report_id: 0x02 };
    let mouse = AsusRogQuery::Mouse { report_id: 0x03 };
    assert_eq!(
        asus_omni_model_name(keyboard, &paired),
        Some("ROG Azoth Extreme")
    );
    assert_eq!(
        asus_omni_model_name(mouse, &paired),
        Some("ROG Harpe Ace Extreme")
    );

    // An unknown model or a missing peripheral leaves the receiver's own name in place.
    assert_eq!(asus_omni_model_name(mouse, &[0x1B42, 0x9999]), None);
    assert_eq!(asus_omni_model_name(keyboard, &[]), None);
    reply[1] = 0xFF;
    assert_eq!(parse_asus_omni_pair_list(&reply), Vec::<u16>::new());
    assert_eq!(parse_asus_omni_pair_list(&[1, 0xA0]), Vec::<u16>::new());
}

#[test]
fn ble_service_instance_and_aep_address_and_vid_pid_parsing() {
    // BLE Battery Service child node: extracts the remote MAC after `}`, never the base UUID tail.
    let ble_svc = r"BTHLEDEVICE\{0000180F-0000-1000-8000-00805F9B34FB}_DEV_VID&0236A7_PID&A856_REV&0001_AABBCCDDEEFF\8&1234567&0&0010";
    assert_eq!(bt_address_from_instance(ble_svc), Some(0xAABB_CCDDEEFF));
    assert_eq!(parse_vid_pid_from_instance(ble_svc), Some((0x36A7, 0xA856)));

    // Service GUID alone with no MAC must never extract `00805F9B34FB`.
    let guid_only = r"BTHLEDEVICE\{0000180F-0000-1000-8000-00805F9B34FB}\8&1234567&0&0010";
    assert_eq!(bt_address_from_instance(guid_only), None);

    // Association Endpoint ids and colon/hyphen MAC strings.
    assert_eq!(
        bt_address_from_instance("BluetoothLE#BluetoothLE001122334455-aa:bb:cc:dd:ee:ff"),
        Some(0xAABB_CCDDEEFF)
    );
    assert_eq!(
        bt_address_from_instance("Bluetooth#Bluetooth001122334455-11:22:33:44:55:66"),
        Some(0x1122_3344_5566)
    );
    assert_eq!(
        parse_bt_address_str("aa:bb:cc:dd:ee:ff"),
        Some(0xAABB_CCDDEEFF)
    );
    assert_eq!(
        parse_bt_address_str("11-22-33-44-55-66"),
        Some(0x1122_3344_5566)
    );
    assert_eq!(parse_bt_address_str("00:00:00:00:00:00"), None);
    assert_eq!(parse_bt_address_str("not-a-mac"), None);

    // Standard HID instance id VID/PID extraction.
    assert_eq!(
        parse_vid_pid_from_instance(r"HID\VID_36A7&PID_A856&MI_01\8&1234&0&0000"),
        Some((0x36A7, 0xA856))
    );
    assert!(is_bluetooth_instance(
        r"HID\{00001812-0000-1000-8000-00805F9B34FB}_DEV_VID&0236A7_PID&A856\8&1&0"
    ));
}

#[test]
fn hid_container_metadata_resolves_sibling_mouse_usage_for_ble_device() {
    let cid = "11112222-3333-4444-5555-666677778888";
    let mouse_col = HidDevice {
        path: r"\\?\hid#mouse".to_owned(),
        vid: 0x36A7,
        pid: 0xA856,
        usage_page: 0x0001,
        usage: 0x0002,
        input_len: 8,
        output_len: 0,
        feature_len: 0,
        product: "Wireless Pointer".to_owned(),
        serial: String::new(),
        container: cid.to_owned(),
        battery_caps: Vec::new(),
    };
    let vendor_col = HidDevice {
        path: r"\\?\hid#vendor".to_owned(),
        vid: 0x36A7,
        pid: 0xA856,
        usage_page: 0xFF00,
        usage: 0x0001,
        input_len: 64,
        output_len: 64,
        feature_len: 64,
        product: "Wireless Pointer".to_owned(),
        serial: String::new(),
        container: cid.to_owned(),
        battery_caps: Vec::new(),
    };
    let meta = hid_container_metadata(&[vendor_col, mouse_col]);
    let entry = meta.get(cid).expect("container metadata indexed");
    assert_eq!(entry.usage, Some((0x0001, 0x0002)));
    assert_eq!(entry.kind, Some(WirelessDeviceKind::Mouse));
    assert_eq!((entry.vid, entry.pid), (0x36A7, 0xA856));
}

#[test]
fn vendor_ids_without_protocol_evidence_are_never_queried() {
    // Each held ID sits next to a listed sibling, which has to stay supported.
    for (held, listed) in [(0x185C, 0x185A), (0x1874, 0x185E)] {
        assert_eq!(ss_protocol_for_pid(held), None, "{held:04X}");
        assert_eq!(ss_protocol_for_pid(listed), Some(SsProtocol::Mouse));
    }
    for pid in [0x00EC, 0x01E8] {
        assert!(!cherry::is_cherry_supported_pid(pid), "{pid:04X}");
    }
    assert!(cherry::is_cherry_supported_pid(0x00EA));
    for pid in [0xE40B, 0xE453, 0xE543] {
        assert!(!sonix::is_sonix_pid(0x342D, pid), "{pid:04X}");
    }
    assert!(sonix::is_sonix_pid(0x342D, 0xE407));
    assert!(audeze_audio_profile(0x3329, 0x4BA8).is_none());
    assert!(audeze_audio_profile(0x3329, 0x4BA9).is_some());
    assert!(!is_razer_audio_pid(0x101E));
    assert!(is_razer_audio_pid(0x101B));
}

#[test]
fn steelseries_second_generation_mouse_reports_percent() {
    let device = |pid| HidDevice {
        path: format!(r"\\?\hid#vid_1038&pid_{pid:04x}&mi_03#1"),
        vid: 0x1038,
        pid,
        usage_page: 0xFFC0,
        usage: 1,
        input_len: 65,
        output_len: 65,
        feature_len: 513,
        product: String::new(),
        serial: String::new(),
        container: String::new(),
        battery_caps: Vec::new(),
    };
    let protocol = SsProtocol::MouseDirectRx;
    assert_eq!(ss_collection_match(&device(0x1890)), Ok(protocol));
    assert_eq!(ss_build_request(protocol, 65, false)[..3], [0, 0xD2, 0]);

    let read = |payload: [u8; 4]| {
        let mut raw = [0u8; 65];
        raw[1..5].copy_from_slice(&payload);
        ss_parse(protocol, &raw).map(|p| ((p.level * 100.0).round() as i32, p.charging))
    };
    assert_eq!(read([0xD2, 0, 0x61, 0]), Some((97, false)));
    assert_eq!(read([0xD2, 0, 0x02, 0]), Some((2, false)));
    assert_eq!(read([0xD2, 1, 0x32, 0]), Some((50, true)));
    assert_eq!(read([0xD2, 2, 0x64, 0]), Some((100, true)));
    // No level yet, asleep, unknown state, the cable's echo and an impossible level.
    for bad in [
        [0xD2, 0, 0xFF, 0],
        [0x40, 0xFF, 0, 0],
        [0xD2, 3, 0x32, 0],
        [0x92, 1, 0x32, 0],
        [0xD2, 0, 0, 0],
        [0xD2, 0, 101, 0],
    ] {
        assert_eq!(read(bad), None);
    }
}

#[test]
fn steelseries_step_mice_use_their_own_command_and_scale() {
    let device = |pid, interface: u8| HidDevice {
        path: format!(r"\\?\hid#vid_1038&pid_{pid:04x}&mi_{interface:02}#1"),
        vid: 0x1038,
        pid,
        usage_page: 0xFFC0,
        usage: 1,
        input_len: 65,
        output_len: 65,
        feature_len: 0,
        product: String::new(),
        serial: String::new(),
        container: String::new(),
        battery_caps: Vec::new(),
    };
    for (pid, protocol, command) in [
        (0x1840, SsProtocol::MouseStepRx, 0xD2),
        (0x1878, SsProtocol::MouseStepRx, 0xD2),
        (0x187A, SsProtocol::MouseStepCable, 0x92),
    ] {
        assert_eq!(ss_collection_match(&device(pid, 3)), Ok(protocol));
        assert_eq!(ss_collection_match(&device(pid, 0)), Err("interface"));
        let mut other = device(pid, 3);
        other.usage_page = 0xFF00;
        assert_eq!(ss_collection_match(&other), Err("usage_page_or_usage"));

        assert!(ss_uses_report_id_zero(protocol));
        let request = ss_build_request(protocol, 65, false);
        assert_eq!(request[..3], [0x00, command, 0x00]);

        let read = |echo, value| {
            let mut raw = [0u8; 65];
            raw[1..3].copy_from_slice(&[echo, value]);
            ss_parse(protocol, &raw).map(|p| ((p.level * 100.0).round() as i32, p.charging))
        };
        assert_eq!(read(command, 21), Some((100, false)));
        assert_eq!(read(command, 4), Some((15, false)));
        assert_eq!(read(command, 0x80 | 11), Some((50, true)));
        // No data, out of range, and the constant sent for a switched-off mouse.
        for value in [0, 22, 100, 0x7F, 0xFF] {
            assert_eq!(read(command, value), None);
        }
        // The other link's echo is not an answer to this request.
        assert_eq!(read(command ^ 0x40, 21), None);
    }
    // Models that were supported before keep their reader.
    let old = ss_parse(SsProtocol::Mouse, &[0xD2, 75, 0]).expect("percent reply");
    assert_eq!((old.level * 100.0).round() as i32, 75);
}
