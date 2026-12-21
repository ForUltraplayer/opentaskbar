use super::*;

#[test]
fn hyperx_all_three_verified_families_parse_cleanly() {
    // 1. HpCloudHeadset64 (Stinger 2 / Mini / II Core)
    let profile = hyperx_profile(HP_HYPERX_VID, 0x0D93).expect("Stinger 2 profile");
    assert_eq!(profile.protocol, HyperXDeviceProtocol::HpCloudHeadset64);
    assert_eq!(profile.device_kind, WirelessDeviceKind::Headphones);
    let req = build_hyperx_protocol_request(profile.protocol, 64);
    assert_eq!(&req[..2], &[0x66, 0x89]);
    let mut reply = vec![0u8; 64];
    reply[0] = 0x66;
    reply[1] = 0x89;
    reply[4] = 84;
    reply[5] = 1;
    let parsed = parse_hyperx_protocol(profile.protocol, &reply, "hx:1", "", profile.device_kind)
        .expect("HpCloudHeadset64 reply");
    assert_eq!(parsed.level, 84);
    assert!(parsed.charging);
    assert_eq!(parsed.device_kind, WirelessDeviceKind::Headphones);
    assert_eq!(parsed.source, BatterySource::HyperXHid);

    // 2. KingstonCloud20 (Kingston Cloud II 0x0951:0x1718)
    let k_profile = hyperx_profile(KINGSTON_HYPERX_VID, 0x1718).expect("Kingston Cloud II");
    assert_eq!(k_profile.protocol, HyperXDeviceProtocol::KingstonCloud20);
    let k_req = build_hyperx_protocol_request(k_profile.protocol, 20);
    assert_eq!(&k_req[..3], &[0x21, 0xFF, 0x05]);
    let mut k_reply = vec![0u8; 20];
    k_reply[0] = 0x21;
    k_reply[1] = 0xFF;
    k_reply[2] = 0x05;
    k_reply[4] = 0;
    k_reply[7] = 63;
    let k_parsed = parse_hyperx_protocol(
        k_profile.protocol,
        &k_reply,
        "hx:2",
        "HyperX Cloud II Wireless",
        k_profile.device_kind,
    )
    .expect("KingstonCloud20 reply");
    assert_eq!(k_parsed.level, 63);
    assert!(!k_parsed.charging);

    // Fallback to byte 3 when byte 7 is 0
    k_reply[7] = 0;
    k_reply[3] = 48;
    k_reply[4] = 1;
    let k_fallback = parse_hyperx_protocol(
        k_profile.protocol,
        &k_reply,
        "hx:2b",
        "HyperX Cloud II",
        k_profile.device_kind,
    )
    .expect("KingstonCloud20 byte 3 fallback");
    assert_eq!(k_fallback.level, 48);
    assert!(k_fallback.charging);

    // 3. PulsefireMouse64 (Haste 2 / Dart) with leading 0x00 report ID framing
    let m_profile = hyperx_profile(HP_HYPERX_VID, 0x02B8).expect("Pulsefire Haste 2");
    assert_eq!(m_profile.protocol, HyperXDeviceProtocol::PulsefireMouse64);
    assert_eq!(m_profile.device_kind, WirelessDeviceKind::Mouse);
    let m_req = build_hyperx_protocol_request(m_profile.protocol, 64);
    assert_eq!(&m_req[..2], &[0x04, 0x03]);
    let mut m_reply = vec![0u8; 65];
    m_reply[0] = 0x00;
    m_reply[1] = 0x04;
    m_reply[2] = 0x03;
    m_reply[5] = 91;
    m_reply[6] = 0;
    let m_parsed = parse_hyperx_protocol(
        m_profile.protocol,
        &m_reply,
        "hx:3",
        "Pulsefire Haste 2",
        m_profile.device_kind,
    )
    .expect("PulsefireMouse64 reply");
    assert_eq!(m_parsed.level, 91);
    assert_eq!(m_parsed.device_kind, WirelessDeviceKind::Mouse);

    // Reject invalid >100% or sleeping 0% non-charging
    m_reply[5] = 0;
    assert!(
        parse_hyperx_protocol(
            m_profile.protocol,
            &m_reply,
            "hx:3",
            "",
            m_profile.device_kind
        )
        .is_none()
    );
}

#[test]
fn hyperx_exact_pid_protocols_are_separated() {
    let pid = |vid, pid| hyperx_profile(vid, pid).map(|p| p.protocol);
    assert_eq!(
        pid(HP_HYPERX_VID, 0x018B),
        Some(HyperXDeviceProtocol::HpCloudII)
    );
    assert_eq!(
        pid(KINGSTON_HYPERX_VID, 0x1718),
        Some(HyperXDeviceProtocol::KingstonCloud20)
    );
    assert_eq!(
        pid(HP_HYPERX_VID, 0x098D),
        Some(HyperXDeviceProtocol::CloudAlpha)
    );
    assert_eq!(
        pid(KINGSTON_HYPERX_VID, 0x16C4),
        Some(HyperXDeviceProtocol::CloudFlightVoltage)
    );
    assert_eq!(
        pid(HP_HYPERX_VID, 0x05B7),
        Some(HyperXDeviceProtocol::HpCloudIII)
    );
    for p in [0x02CC, 0x06BE, 0x0D97, 0x0F98] {
        assert_eq!(
            pid(HP_HYPERX_VID, p),
            Some(HyperXDeviceProtocol::HpVendor50)
        );
    }

    // HP Cloud II: 06 FF BB 02 level (byte 7) + 06 FF BB 03 charge state (byte 4).
    let cloud2 = HyperXDeviceProtocol::HpCloudII;
    assert_eq!(
        &build_hyperx_protocol_request(cloud2, 20)[..4],
        &[0x06, 0xFF, 0xBB, 0x02]
    );
    assert_eq!(
        &build_hyperx_charging_request(cloud2, 20).unwrap()[..4],
        &[0x06, 0xFF, 0xBB, 0x03]
    );
    let mut reply = vec![0u8; 20];
    reply[..4].copy_from_slice(&[0x06, 0xFF, 0xBB, 0x02]);
    reply[7] = 66;
    let r = parse_hyperx_protocol(cloud2, &reply, "hx", "", WirelessDeviceKind::Headphones)
        .expect("HP Cloud II level");
    assert_eq!(r.level, 66);
    let mut charge = vec![0u8; 20];
    charge[..4].copy_from_slice(&[0x06, 0xFF, 0xBB, 0x03]);
    charge[4] = 1;
    assert_eq!(parse_hyperx_charging_reply(cloud2, &charge), Some(true));
    assert!(
        parse_hyperx_protocol(cloud2, &charge, "hx", "", WirelessDeviceKind::Headphones).is_none(),
        "a charge-state reply is never a level"
    );

    // Cloud Alpha: 21 BB 0B -> level byte 3; 21 BB 0C -> charge byte 3.
    let alpha = HyperXDeviceProtocol::CloudAlpha;
    let mut a = vec![0u8; 20];
    a[..3].copy_from_slice(&[0x21, 0xBB, 0x0B]);
    a[3] = 37;
    assert_eq!(
        parse_hyperx_protocol(alpha, &a, "hx", "", WirelessDeviceKind::Headphones)
            .unwrap()
            .level,
        37
    );
    a[2] = 0x0C;
    a[3] = 1;
    assert_eq!(parse_hyperx_charging_reply(alpha, &a), Some(true));

    // Cloud III: 66 0D <level>; charge state 66 8A / 66 0C <state>.
    let cloud3 = HyperXDeviceProtocol::HpCloudIII;
    let mut c3 = vec![0u8; 64];
    c3[..3].copy_from_slice(&[0x66, 0x0D, 58]);
    assert_eq!(
        parse_hyperx_protocol(cloud3, &c3, "hx", "", WirelessDeviceKind::Headphones)
            .unwrap()
            .level,
        58
    );
    c3[..3].copy_from_slice(&[0x66, 0x0C, 0x01]);
    assert_eq!(parse_hyperx_charging_reply(cloud3, &c3), Some(true));

    // Cloud III S / Haste 2: 50 02 -> 51 02 <level> <charging>.
    let v50 = HyperXDeviceProtocol::HpVendor50;
    assert_eq!(&build_hyperx_protocol_request(v50, 64)[..2], &[0x50, 0x02]);
    let mut h2 = vec![0u8; 64];
    h2[..4].copy_from_slice(&[0x51, 0x02, 0, 0]);
    let empty = parse_hyperx_protocol(v50, &h2, "hx", "", WirelessDeviceKind::Mouse)
        .expect("0% is a valid level");
    assert_eq!(empty.level, 0);
    h2[0] = 0x50; // our own request echoed back is not an answer
    assert!(!is_valid_hyperx_protocol_reply(v50, &h2));
}

#[test]
fn hyperx_cloud_flight_big_endian_millivolt_curve() {
    let flight = HyperXDeviceProtocol::CloudFlightVoltage;
    let mut reply = vec![0u8; 20];
    reply[..3].copy_from_slice(&[0x21, 0xFF, 0x05]);
    reply[3..5].copy_from_slice(&3800u16.to_be_bytes());
    let r = parse_hyperx_protocol(flight, &reply, "hx", "", WirelessDeviceKind::Headphones)
        .expect("Flight mV");
    assert_eq!(r.level, 60);
    assert_eq!(r.voltage_mv, Some(3800));
    assert!(!r.charging);
    reply[3..5].copy_from_slice(&4150u16.to_be_bytes()); // 0x1036: charger-raised
    let r =
        parse_hyperx_protocol(flight, &reply, "hx", "", WirelessDeviceKind::Headphones).unwrap();
    assert_eq!(r.level, 100);
    assert!(r.charging);
    assert_eq!(hyperx_flight_percent_from_mv(3200), 0);
    assert_eq!(hyperx_flight_percent_from_mv(3650), 20);
    reply[3..5].copy_from_slice(&5000u16.to_be_bytes());
    assert!(
        parse_hyperx_protocol(flight, &reply, "hx", "", WirelessDeviceKind::Headphones).is_none()
    );
}

#[test]
fn glorious_mouse_and_gmmk_feature_reports_parse() {
    assert!(is_glorious_device(GLORIOUS_VID_SINOWEALTH, 0x2016, ""));
    assert!(!is_glorious_device(
        GLORIOUS_VID_SINOWEALTH,
        0x010C,
        "AULA F75"
    ));
    assert_eq!(
        glorious_model_name(GLORIOUS_VID_SINOWEALTH, 0x2022),
        Some("Glorious Model O Wireless")
    );
    let req = build_glorious_request(65);
    assert_eq!(req.len(), 65);
    assert_eq!(&req[..7], &[0x00, 0x00, 0x00, 0x02, 0x02, 0x00, 0x83]);

    let mut reply = vec![0u8; 65];
    reply[3] = 0x02;
    reply[4] = 0x02;
    reply[6] = 0x83; // battery function echo
    reply[7] = 0x01; // charging
    reply[8] = 74;
    let parsed = parse_glorious_reply(&reply, GLORIOUS_VID_SINOWEALTH, 0x2016, "gl:1", "")
        .expect("Glorious Model O 2 reply");
    assert_eq!(parsed.name, "Glorious Model O 2 Wireless");
    assert_eq!(parsed.level, 74);
    assert!(parsed.charging);
    assert_eq!(parsed.device_kind, WirelessDeviceKind::Mouse);

    // Asleep mouse (0xA1) and a reply to another function must be rejected.
    reply[1] = 0xA1;
    assert!(parse_glorious_reply(&reply, GLORIOUS_VID_SINOWEALTH, 0x2016, "gl:1", "").is_none());
    reply[1] = 0x00;
    reply[6] = 0x82;
    assert!(parse_glorious_reply(&reply, GLORIOUS_VID_SINOWEALTH, 0x2016, "gl:1", "").is_none());

    // GMMK Wireless keyboard reply
    let mut gmmk = vec![0u8; 65];
    gmmk[1] = 0x04;
    gmmk[2] = 0x02;
    gmmk[3] = 88;
    gmmk[4] = 0;
    let kbd =
        parse_glorious_reply(&gmmk, GLORIOUS_VID_GMMK, 0x5088, "gl:kbd", "").expect("GMMK 3 reply");
    assert_eq!(kbd.device_kind, WirelessDeviceKind::Keyboard);
    assert_eq!(kbd.source, BatterySource::Keyboard24gHid);
    assert_eq!(kbd.level, 88);
}

#[test]
fn endgame_gear_finalmouse_and_zowie_parsers() {
    // Endgame Gear native reply + model lookup
    assert_eq!(endgame_gear_model_name(0x1954), "Endgame Gear OP1we");
    assert_eq!(endgame_gear_model_name(0x1964), "Endgame Gear XM2w 4k");
    let mut egg = vec![0u8; 65];
    egg[1] = 0x04;
    egg[2] = 0x02;
    egg[3] = 0x01; // charging
    egg[4] = 66;
    egg[5] = 0x0F;
    egg[6] = 0x3C; // 3900 mV
    let egg_r = parse_endgame_gear_reply(&egg, 0x1964, "egg:1", "").expect("EGG reply");
    assert_eq!(egg_r.name, "Endgame Gear XM2w 4k");
    assert_eq!(egg_r.level, 66);
    assert!(egg_r.charging);
    assert_eq!(egg_r.voltage_mv, Some(3900));
    assert_eq!(egg_r.device_kind, WirelessDeviceKind::Mouse);

    // Finalmouse ULX receiver: 04 command -> 05 answer
    assert_eq!(finalmouse_model_name(0x0100), "Finalmouse UltralightX");
    let req = build_finalmouse_request(64);
    assert_eq!(&req[..2], &[0x04, 0x02]);
    assert!(
        !is_valid_finalmouse_reply(&req),
        "bare request echo is not an answer"
    );
    let mut fm = vec![0u8; 64];
    fm[0] = 0x05;
    fm[1] = 0x02;
    fm[2] = 92;
    fm[3] = 0;
    fm[4] = 0x10;
    fm[5] = 0x04; // 4100 mV
    let fm_r = parse_finalmouse_reply(&fm, 0x0100, "fm:1", "").expect("Finalmouse reply");
    assert_eq!(fm_r.name, "Finalmouse UltralightX");
    assert_eq!(fm_r.level, 92);
    assert!(!fm_r.charging);
    assert_eq!(fm_r.voltage_mv, Some(4100));
    assert_eq!(fm_r.device_kind, WirelessDeviceKind::Mouse);

    // Zowie / BenQ percentage + 4-step enhanced receiver replies
    assert!(is_zowie_device(ZOWIE_BENQ_VID, 0x0210, ""));
    assert!(is_zowie_device(ZOWIE_ENHANCED_RX_VID, 0x0907, ""));
    assert!(!is_zowie_device(
        ZOWIE_ENHANCED_RX_VID,
        0x1234,
        "Generic Mouse"
    ));
    let mut zowie = vec![0u8; 64];
    zowie[0] = 0x05;
    zowie[1] = 0x01;
    zowie[2] = 0x02;
    zowie[3] = 79;
    zowie[4] = 0;
    let z_r = parse_zowie_reply(&zowie, ZOWIE_BENQ_VID, 0x0212, "zw:1", "").expect("Zowie pct");
    assert_eq!(z_r.name, "ZOWIE FK2-DW");
    assert_eq!(z_r.level, 79);
    assert_eq!(z_r.device_kind, WirelessDeviceKind::Mouse);

    let zowie_step = [0x00, 0x05, 0x02, 3, 1, 0];
    let z_step = parse_zowie_reply(&zowie_step, ZOWIE_ENHANCED_RX_VID, 0x0907, "zw:2", "")
        .expect("Zowie 4-step");
    assert_eq!(z_step.level, 75);
    assert!(z_step.charging);
}

#[test]
fn endgame_gear_xm2we_pairs_feature_08_with_input_09() {
    let request = build_endgame_gear_feature_request(0x04, 17);
    assert_eq!(&request[..2], &[0x08, 0x04]);
    assert_eq!(request[16], 0x49, "Compx checksum 0x4D - 0x04");
    let mut answer = [0u8; 17];
    answer[0] = 0x09;
    answer[1] = 0x04;
    answer[6] = 70;
    answer[7] = 0;
    answer[8..10].copy_from_slice(&3850u16.to_be_bytes());
    answer[16] = compx_checksum(&answer);
    assert!(is_endgame_gear_input_frame(&answer, 0x04));
    assert!(!is_endgame_gear_input_frame(&answer, 0x03));
    let r = parse_endgame_gear_battery_input(&answer, 0x194C, "egg", "").expect("XM2we");
    assert_eq!(r.level, 70);
    assert_eq!(r.name, "Endgame Gear XM2we");
    assert_eq!(r.voltage_mv, Some(3850));
    answer[16] ^= 0xFF;
    assert!(parse_endgame_gear_battery_input(&answer, 0x194C, "egg", "").is_none());

    let mut link = [0u8; 17];
    link[0] = 0x09;
    link[1] = 0x03;
    link[16] = compx_checksum(&link);
    assert_eq!(parse_endgame_gear_link_input(&link), Some(false));
    link[6] = 1;
    link[16] = compx_checksum(&link);
    assert_eq!(parse_endgame_gear_link_input(&link), Some(true));
}

#[test]
fn zowie_04a5_receivers_use_their_documented_exchanges() {
    assert!(!is_zowie_device(ZOWIE_BENQ_RX_VID, 0x0001, "USB Hub"));
    assert_eq!(zowie_protocol(ZOWIE_BENQ_RX_VID, 0x0001, "USB Hub"), None);
    assert!(
        !is_zowie_device(ZOWIE_BENQ_RX_VID, 0x1001, "BenQ ScreenBar Halo"),
        "BenQ ScreenBar must never be probed as ZOWIE"
    );
    assert!(
        !is_zowie_device(ZOWIE_BENQ_RX_VID, 0x1002, "BenQ PD2705U"),
        "BenQ monitors must never be probed as ZOWIE"
    );
    assert!(
        !is_zowie_device(ZOWIE_BENQ_RX_VID, 0x1003, "BenQ GW2480U2"),
        "substring 'U2' inside monitor model must never match ZOWIE U2"
    );
    assert!(is_zowie_device(ZOWIE_BENQ_RX_VID, 0x0002, "ZOWIE U2"));
    assert!(is_zowie_device(ZOWIE_BENQ_RX_VID, 0x0001, "ZOWIE EC2-CW"));
    assert!(is_zowie_device(
        ZOWIE_BENQ_RX_VID,
        0x0003,
        "BenQ ZOWIE FK2-DW"
    ));
    assert!(is_zowie_device(ZOWIE_BENQ_RX_VID, 0x0004, "EC1-DW"));
    assert!(is_zowie_device(ZOWIE_BENQ_RX_VID, 0x0005, "U2-DW Receiver"));
    assert_eq!(
        zowie_protocol(ZOWIE_BENQ_RX_VID, 0x0001, "ZOWIE EC2-CW Receiver"),
        Some(ZowieProtocol::EcCw)
    );
    assert_eq!(
        zowie_protocol(ZOWIE_BENQ_RX_VID, 0x0002, "ZOWIE U2 Receiver"),
        Some(ZowieProtocol::U2Dw)
    );
    assert_eq!(&build_zowie_ec_cw_request(64)[..3], &[0x00, 0xA5, 0x03]);
    assert_eq!(&build_zowie_dw_feature_request(9)[..3], &[0x08, 0xB4, 0x15]);

    let ec = [0x00, 0xA5, 0x03, 64, 0, 0];
    let r = parse_zowie_reply(&ec, ZOWIE_BENQ_RX_VID, 0x0001, "zw", "").expect("EC-CW");
    assert_eq!(r.level, 64);
    let dw = [0x09, 0xB4, 0x15, 41, 1, 0];
    let r = parse_zowie_reply(&dw, ZOWIE_BENQ_RX_VID, 0x0002, "zw", "").expect("U2/DW");
    assert_eq!(r.level, 41);
    assert!(r.charging);
}

#[test]
fn keychron_via_raw_hid_probe_is_removed() {
    assert!(is_keychron_keyboard(
        KEYCHRON_VID,
        0x0720,
        "Keychron Q1 Max",
        0xFF60
    ));
    assert!(!is_keychron_keyboard(
        KEYCHRON_VID,
        0xD001,
        "Keychron M3 Mouse",
        0xFFC1
    ));
    // `07 01` is VIA's custom set-value command: never decoded as a battery answer.
    let mut via = vec![0u8; 33];
    via[1] = 0x07;
    via[2] = 0x01;
    via[3] = 1;
    via[4] = 81;
    assert!(parse_keychron_raw_hid_reply(&via, 0x0720, "kc:1", "Keychron Q1 Max").is_none());

    // The Compx/Nordic frame a Keychron receiver reports is still decoded.
    let mut nordic = vec![0u8; 64];
    nordic[0] = COMPX_QUERY;
    nordic[5] = 81;
    nordic[6] = 1;
    let parsed = parse_keychron_raw_hid_reply(&nordic, 0x0720, "kc:1", "Keychron Q1 Max")
        .expect("Keychron Nordic frame");
    assert_eq!(parsed.level, 81);
    assert!(parsed.charging);
    assert_eq!(parsed.source, BatterySource::Keyboard24gHid);
    assert_eq!(parsed.device_kind, WirelessDeviceKind::Keyboard);
}

const COMPX_QUERY: u8 = 0x04;

#[test]
fn wireless_device_kind_classification_covers_all_categories() {
    // Logitech Superlight (Mouse) vs G PRO X 2 (Headphones) vs MX Keys (Keyboard)
    assert_eq!(
        classify_wireless_device_kind(
            0x046D,
            0xC547,
            "Logitech G PRO X SUPERLIGHT 2",
            BatterySource::LogitechHidPlusPlus,
            ""
        ),
        WirelessDeviceKind::Mouse
    );
    assert_eq!(
        classify_wireless_device_kind(
            0x046D,
            0x0AF7,
            "Logitech G PRO X 2 LIGHTSPEED",
            BatterySource::LogitechHidPlusPlus,
            ""
        ),
        WirelessDeviceKind::Headphones
    );
    assert_eq!(
        classify_wireless_device_kind(
            0x046D,
            0xB35B,
            "MX Keys Mini",
            BatterySource::LogitechHidPlusPlus,
            ""
        ),
        WirelessDeviceKind::Keyboard
    );

    // Mainstream Bluetooth headphones
    for headset in [
        "AirPods Pro (2nd generation)",
        "WH-1000XM5",
        "WF-1000XM5",
        "Bose QuietComfort Ultra",
        "Sennheiser MOMENTUM 4",
        "Jabra Evolve2 75",
        "Soundcore Q45",
        "Galaxy Buds2 Pro",
        "Arctis Nova Pro Wireless",
        "Corsair HS80 RGB Wireless",
        "Razer BlackShark V2 Pro",
    ] {
        assert_eq!(
            classify_wireless_device_kind(0, 0, headset, BatterySource::Bluetooth, ""),
            WirelessDeviceKind::Headphones,
            "expected Headphones for {headset}"
        );
    }

    // Gamepads & Keyboards & Mice
    assert_eq!(
        classify_wireless_device_kind(0x054C, 0x0CE6, "DualSense", BatterySource::GamepadHid, ""),
        WirelessDeviceKind::Gamepad
    );
    assert_eq!(
        classify_wireless_device_kind(
            0x1038,
            0x162C,
            "Apex Pro TKL Wireless",
            BatterySource::SteelSeriesHid,
            ""
        ),
        WirelessDeviceKind::Keyboard
    );
    assert_eq!(
        classify_wireless_device_kind(
            0x372E,
            0x1001,
            "Lamzu Maya X",
            BatterySource::CompxAtkVxe,
            ""
        ),
        WirelessDeviceKind::Mouse
    );

    // Bluetooth name suffix cleanup
    assert_eq!(
        clean_bluetooth_device_name("WH-1000XM5 Hands-Free AG Audio"),
        "WH-1000XM5"
    );
    assert_eq!(
        clean_bluetooth_device_name("AirPods Pro Stereo"),
        "AirPods Pro"
    );
}

#[test]
fn wlmouse_feature_reports_and_models_parse_cleanly() {
    assert_eq!(wlmouse_model_name(0xA887), "WLMouse Beast X 8K");
    assert_eq!(wlmouse_model_name(0xA856), "WLMouse Beast X V2 8K");
    assert_eq!(wlmouse_model_name(0xA885), "WLMouse Beast X Mini");
    assert_eq!(wlmouse_model_name(0xA880), "WLMouse Beast X Max");
    assert_eq!(wlmouse_model_name(0xA874), "WLMouse YING 8K");
    assert_eq!(wlmouse_model_name(0xA866), "WLMouse Miao 8K");
    assert_eq!(wlmouse_model_name(0xA899), "WLMouse Wireless Mouse");
    assert_eq!(vendor_token_for_vid(WLMOUSE_VID), Some("wlmouse"));

    let req65 = build_wlmouse_request(65);
    assert_eq!(req65.len(), 65);
    assert_eq!(&req65[..7], &[0x00, 0x00, 0x00, 0x02, 0x02, 0x00, 0x83]);

    // 65-byte active discharging reply (status 0xA0, battery 82% at offset 8).
    let mut reply = vec![0u8; 65];
    reply[1] = 0xA0;
    reply[4] = 0x02;
    reply[5] = 0x00;
    reply[6] = 0x83;
    reply[7] = 0x00;
    reply[8] = 82;
    let parsed = parse_wlmouse_reply(&reply, 0xA887, "wl:1", "").expect("WLMouse active reply");
    assert_eq!(parsed.name, "WLMouse Beast X 8K");
    assert_eq!(parsed.level, 82);
    assert!(!parsed.charging);
    assert_eq!(parsed.device_kind, WirelessDeviceKind::Mouse);

    reply[8] = 0;
    assert!(parse_wlmouse_reply(&reply, 0xA887, "wl:1", "").is_none());

    reply[1..9].copy_from_slice(&[0xA1, 0, 2, 2, 0, 0x83, 1, 0x60]);
    let parse = |raw: &[u8]| parse_wlmouse_reply(raw, 0xA856, "wl:2", "Wireless Receiver");
    let charging = parse(&reply).unwrap();
    assert_eq!(charging.level, 96);
    assert!(charging.charging);
    reply[7..9].copy_from_slice(&[0, 0x2B]);
    let active = parse(&reply).unwrap();
    assert_eq!(active.level, 43);
    assert!(!active.charging);
    assert!(parse(&reply[..8]).is_none());
    for (index, value) in [
        (1, 0),
        (1, 0xA0),
        (1, 0xA2),
        (1, 0xA4),
        (3, 0),
        (6, 0x82),
        (7, 2),
        (8, 101),
    ] {
        let mut invalid = reply.clone();
        invalid[index] = value;
        assert!(parse(&invalid).is_none());
    }
    reply[8] = 0;
    assert_eq!(parse(&reply).unwrap().level, 0);
}

#[test]
fn nuphy_and_expanded_mouse_keyboard_support_work_cleanly() {
    assert_eq!(nuphy_model_name(0x3246), "NuPhy Air75 V2");
    assert_eq!(nuphy_model_name(0x3247), "NuPhy Halo75 V2");
    assert_eq!(vendor_token_for_vid(NUPHY_VID), Some("nuphy"));
    assert_eq!(vendor_token_for_vid(PULSAR_VID), Some("pulsar"));
    assert_eq!(vendor_token_for_vid(LAMZU_VID_V2), Some("lamzu"));
    assert_eq!(vendor_token_for_vid(MCHOSE_VID), Some("mchose"));
    assert_eq!(vendor_token_for_vid(MCHOSE_REALTEK_VID), Some("mchose"));

    let req = build_nuphy_request(65);
    assert_eq!(req.len(), 65);
    assert_eq!(&req[..7], &[0x00, 0x55, 0x05, 0x00, 0x21, 0x01, 0x20]);

    let mut reply = vec![0u8; 65];
    reply[1] = 0xAA;
    reply[2] = 0x05;
    reply[9] = 0x80 | 0x49; // 73% (0x49) + charging bit
    assert!(is_valid_nuphy_reply(&reply));
    let parsed = parse_nuphy_reply(&reply, 0x3246, "np:1", "").expect("NuPhy Air75 V2");
    assert_eq!(parsed.name, "NuPhy Air75 V2");
    assert_eq!(parsed.level, 73);
    assert!(parsed.charging);
    assert_eq!(parsed.device_kind, WirelessDeviceKind::Keyboard);
    assert_eq!(parsed.source, BatterySource::Keyboard24gHid);

    // Reject 0% non-charging and >100%.
    reply[9] = 0;
    assert!(parse_nuphy_reply(&reply, 0x3246, "np:1", "").is_none());
    reply[9] = 105;
    assert!(parse_nuphy_reply(&reply, 0x3246, "np:1", "").is_none());

    // Expanded VID/PID and name classification for mice & keyboards.
    for (vid, pid, name) in [
        (WLMOUSE_VID, 0xA887, "WLMouse Beast X 8K"),
        (PULSAR_VID, 0x3401, "Pulsar Xlite V4"),
        (LAMZU_VID_V2, 0x0001, "Lamzu Maya X 8K"),
        (MCHOSE_REALTEK_VID, 0x1020, "MCHOSE L7 Pro"),
        (0, 0, "G-Wolves HTX 4K"),
        (0, 0, "Hitscan Hyperlight"),
    ] {
        assert_eq!(
            classify_wireless_device_kind(vid, pid, name, BatterySource::Bluetooth, ""),
            WirelessDeviceKind::Mouse,
            "expected Mouse for {name}"
        );
    }
    for (vid, pid, name) in [
        (NUPHY_VID, 0x3246, "NuPhy Air75 V2"),
        (0, 0, "Epomaker TH80 Pro"),
        (0, 0, "MCHOSE G87 Wireless"),
        (0, 0, "Ajazz AK820 Pro"),
        (0, 0, "Bridge75 Plus"),
        (0, 0, "Logitech Wave Keys"),
    ] {
        assert_eq!(
            classify_wireless_device_kind(vid, pid, name, BatterySource::Bluetooth, ""),
            WirelessDeviceKind::Keyboard,
            "expected Keyboard for {name}"
        );
    }
}

#[test]
fn hardware_hints_classify_ble_appearance_classic_cod_hid_usage_and_pnp_class() {
    // BLE GAP Appearance (category << 6 | subcategory).
    assert_eq!(classify_ble_appearance(0), None);
    assert_eq!(
        classify_ble_appearance(961),
        Some(WirelessDeviceKind::Keyboard)
    );
    assert_eq!(
        classify_ble_appearance(962),
        Some(WirelessDeviceKind::Mouse)
    );
    assert_eq!(
        classify_ble_appearance(963),
        Some(WirelessDeviceKind::Gamepad)
    );
    assert_eq!(
        classify_ble_appearance(964),
        Some(WirelessDeviceKind::Gamepad)
    );
    assert_eq!(
        classify_ble_appearance(968),
        Some(WirelessDeviceKind::Mouse)
    );
    assert_eq!(
        classify_ble_appearance((33 << 6) | 1),
        Some(WirelessDeviceKind::Headphones)
    );
    assert_eq!(
        classify_ble_appearance((33 << 6) | 2),
        Some(WirelessDeviceKind::Headphones)
    );
    assert_eq!(
        classify_ble_appearance((33 << 6) | 3),
        Some(WirelessDeviceKind::Headphones)
    );

    // Classic Bluetooth Class of Device (24-bit raw CoD and split major/minor).
    assert_eq!(classify_bluetooth_cod(0), None);
    assert_eq!(
        classify_bluetooth_cod(0x0000_2580),
        Some(WirelessDeviceKind::Mouse)
    );
    assert_eq!(
        classify_bluetooth_cod(0x0000_2540),
        Some(WirelessDeviceKind::Keyboard)
    );
    assert_eq!(
        classify_bluetooth_cod(0x0000_2508),
        Some(WirelessDeviceKind::Gamepad)
    );
    assert_eq!(
        classify_bluetooth_cod(0x0024_0404),
        Some(WirelessDeviceKind::Headphones)
    );
    assert_eq!(
        classify_bluetooth_cod(0x0020_0408),
        Some(WirelessDeviceKind::Headphones)
    );
    assert_eq!(
        classify_bluetooth_cod(0x0024_0418),
        Some(WirelessDeviceKind::Headphones)
    );
    assert_eq!(
        classify_bluetooth_cod_parts(0x04, 0x06),
        Some(WirelessDeviceKind::Headphones)
    );
    assert_eq!(
        classify_bluetooth_cod_parts(0x05, 0x20),
        Some(WirelessDeviceKind::Mouse)
    );

    // HID top-level usages and PnP setup class GUIDs.
    assert_eq!(
        classify_hid_usage(0x0001, 0x0002),
        Some(WirelessDeviceKind::Mouse)
    );
    assert_eq!(
        classify_hid_usage(0x0001, 0x0006),
        Some(WirelessDeviceKind::Keyboard)
    );
    assert_eq!(
        classify_hid_usage(0x0001, 0x0005),
        Some(WirelessDeviceKind::Gamepad)
    );
    assert_eq!(
        classify_hid_usage(0x000B, 0x0005),
        Some(WirelessDeviceKind::Headphones)
    );
    assert_eq!(classify_hid_usage(0xFF00, 0x0001), None);
    assert_eq!(
        classify_pnp_class_guid("{4D36E96F-E325-11CE-BFC1-08002BE10318}"),
        Some(WirelessDeviceKind::Mouse)
    );
    assert_eq!(
        classify_pnp_class_guid("4d36e96b-e325-11ce-bfc1-08002be10318"),
        Some(WirelessDeviceKind::Keyboard)
    );

    // Generic peripheral names without vendor tokens are classified via hardware hints.
    assert_eq!(
        classify_wireless_device_kind_with_hints(
            0,
            0,
            "BT5.2 Peripheral",
            BatterySource::BluetoothGatt,
            "",
            DeviceClassificationHints {
                ble_appearance: Some(962),
                ..Default::default()
            }
        ),
        WirelessDeviceKind::Mouse
    );
    assert_eq!(
        classify_wireless_device_kind_with_hints(
            0,
            0,
            "BT Audio Device",
            BatterySource::Bluetooth,
            "",
            DeviceClassificationHints {
                bluetooth_cod_parts: Some((0x04, 0x02)),
                ..Default::default()
            }
        ),
        WirelessDeviceKind::Headphones
    );
    assert_eq!(
        classify_wireless_device_kind_with_hints(
            0,
            0,
            "Unnamed Wireless",
            BatterySource::StandardHid,
            "",
            DeviceClassificationHints {
                hid_usage: Some((0x0001, 0x0002)),
                ..Default::default()
            }
        ),
        WirelessDeviceKind::Mouse
    );
}

#[test]
fn generic_bluetooth_child_node_names_are_distinguished_from_device_names() {
    assert!(is_generic_bluetooth_node_name(""));
    assert!(is_generic_bluetooth_node_name("Battery Service"));
    assert!(is_generic_bluetooth_node_name("Bluetooth Hands-Free Audio"));
    assert!(is_generic_bluetooth_node_name(
        "Bluetooth Low Energy GATT compliant HID device"
    ));
    assert!(is_generic_bluetooth_node_name("HID-compliant mouse"));
    assert!(!is_generic_bluetooth_node_name("Wireless Pointer V2"));
    assert!(!is_generic_bluetooth_node_name("Studio Headset Pro"));
}
