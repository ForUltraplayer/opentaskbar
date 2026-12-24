use super::*;

#[test]
fn unique_catalog_and_strict_shapes() {
    assert!(DEVICES.windows(2).all(|w| w[0].0 < w[1].0));
    let mut d = HidDevice {
        vid: 0x3554,
        pid: 0xfa09,
        path: "&MI_01".into(),
        usage_page: 0xff02,
        usage: 2,
        input_len: 17,
        output_len: 17,
        feature_len: 0,
        serial: String::new(),
        container: "a".into(),
        product: String::new(),
        battery_caps: vec![],
    };
    for pid in [0xfa09, 0xfb40, 0xf515, 0xffff] {
        d.pid = pid;
        assert!(profile(&d).is_none() && compx_shape(&d).is_err());
    }
    d.vid = 0x373b;
    d.pid = 0x1278;
    assert_eq!(profile(&d), Some(C17));
    for (page, u, i, o) in [
        (0xff04, 2, 17, 17),
        (0xff02, 1, 17, 17),
        (0xff02, 2, 19, 19),
        (0xff02, 2, 64, 64),
    ] {
        (d.usage_page, d.usage, d.input_len, d.output_len) = (page, u, i, o);
        assert!(profile(&d).is_none() && compx_shape(&d).is_err());
    }
}
#[test]
fn silent_devices_share_deadline() {
    let mut remaining = Duration::from_secs(1);
    for count in (1..=5).rev() {
        let slice = share(remaining, count);
        assert_eq!(slice, Duration::from_millis(200));
        remaining -= slice;
    }
    assert!(remaining.is_zero());
}
fn checksum(b: &mut [u8; 17]) {
    b[16] = 0x55u8.wrapping_sub(sum(&b[..16]));
}
#[test]
fn compx_and_endgame() {
    let mut b = [8, 4, 0, 0, 0, 2, 60, 1, 15, 160, 0, 0, 0, 0, 0, 0, 0x5b];
    assert_eq!(c17(&b, false), Some((60, true)));
    b[7] = 2;
    b[16] = 0x5a;
    assert_eq!(c17(&b, true), Some((60, true)));
    for n in [0, 100, 101] {
        for id in [8, 9] {
            b[0] = id;
            b[6] = n;
            checksum(&mut b);
            for strict in [false, true] {
                let parse = |x: &[u8]| {
                    if id == 8 {
                        c17(x, strict)
                    } else {
                        we(x, 4, strict)
                    }
                };
                assert_eq!(parse(&b), level(n, true));
                assert_eq!(parse(&b[..16]), None);
                let mut bad = b;
                bad[1] = 3;
                checksum(&mut bad);
                assert_eq!(parse(&bad), None);
                bad = b;
                bad[16] ^= 1;
                assert_eq!(
                    parse(&bad),
                    if id == 9 && !strict {
                        level(n, true)
                    } else {
                        None
                    }
                );
            }
        }
    }
    b = [0; 17];
    b[..2].copy_from_slice(&[8, 4]);
    checksum(&mut b);
    assert!(c17(&b, false).is_none());
}
#[test]
fn nano_link_and_packed_levels() {
    for mad in [true, false] {
        let mut b = [0, 0x82, 0, 0, 0, 0, 0, 0, 0, 0xc2, 1];
        assert_eq!(nano(&b, mad), Some((66, true)));
        assert_eq!(nano(&b[..10], mad), None);
        for n in [0, 100, 101] {
            b[9] = n;
            assert_eq!(nano(&b, mad), level(n, false).filter(|_| mad || n != 0));
        }
        b[9] = 44;
        b[10] = 0;
        assert_eq!(nano(&b, mad), None);
        b[10] = 1;
        b[1] = 0;
        assert_eq!(nano(&b, mad), None);
    }
}
#[test]
fn awake_features() {
    for (p, id, status, offset) in [(G83, 0, 0xa1, 8), (EG4, 0xa1, 1, 16)] {
        let mut b = [0; 65];
        b[0] = id;
        b[1] = status;
        b[6] = 0x83;
        b[7] = 1;
        for n in [0, 56, 70, 100, 101] {
            b[offset] = n;
            assert_eq!(feature(p, &b), level(n, p == G83));
        }
        b[offset] = 55;
        assert_eq!(feature(p, &b[..offset]), None);
        b[0] ^= 1;
        assert_eq!(feature(p, &b), None);
        b[0] = id;
        for state in [0xa2, 0xa4, 8, 0x11] {
            b[1] = state;
            assert_eq!(feature(p, &b), None);
        }
    }
}
#[test]
fn framed_finalmouse() {
    assert_eq!(fm(&[5, 4, 5, 2, 0x28, 15], false), Some((5, 50)));
    for star in [false, true] {
        let mut b = [if star { 2 } else { 5 }, 5, 0x26, 3, 55, 0, 0];
        for n in [0, 55, 100, 101] {
            b[4] = n;
            assert_eq!(fm(&b, star), (n <= 100).then_some((0x26, n)));
        }
        b[4] = 55;
        assert_eq!(fm(&b[..6], star), None);
        b[2] = 0x27;
        assert_eq!(fm(&b, star), None);
        b[2] = 0x24;
        b[4] = 0;
        assert_eq!(fm(&b, star), Some((0x24, 0)));
    }
}
#[test]
fn zowie_voltage_and_body() {
    let mut b = [0; 16];
    b[..5].copy_from_slice(&[9, 1, 0x90, 0, 0xc8]);
    assert_eq!(zowie(&b, true, false), Some((75, false)));
    assert_eq!(zowie(&b[..5], true, false), None);
    b[4] = 0;
    assert_eq!(zowie(&b, true, false), None);
    b[4] = 0xc8;
    for (v, n) in [
        (0u16, None),
        (350, Some(0)),
        (420, Some(100)),
        (450, Some(100)),
    ] {
        b[1..3].copy_from_slice(&v.to_be_bytes());
        assert_eq!(zowie(&b, true, false).map(|x| x.0), n);
    }
    let mut ec = [0; 65];
    assert_eq!(zowie(&ec, false, true), None);
    ec[1..3].copy_from_slice(&4000u16.to_le_bytes());
    for (n, pct) in [(0, 75), (100, 100), (101, 75)] {
        ec[3] = n;
        assert_eq!(zowie(&ec, false, true), Some((pct, true)));
    }
    assert_eq!(zowie(&ec[..63], false, true), None);
}

#[test]
fn only_unambiguous_pairs_share_receiver_identity() {
    let mut rx = HidDevice {
        vid: 0x258a,
        pid: 0x2031,
        path: "rx".into(),
        usage_page: 0xffff,
        usage: 0,
        input_len: 0,
        output_len: 0,
        feature_len: 65,
        serial: "same".into(),
        container: "a".into(),
        product: String::new(),
        battery_caps: vec![],
    };
    let mut cable = rx.clone();
    cable.pid = 0x2018;
    cable.path = "usb".into();
    cable.container = "b".into();
    let pair = [rx.clone(), cable.clone()];
    assert_eq!(receiver_for(&cable, &pair).map(key), Some(key(&rx)));
    assert!(receiver_for(&cable, std::slice::from_ref(&cable)).is_none());
    rx.container = "other".into();
    rx.path = "other".into();
    assert!(receiver_for(&cable, &[pair[0].clone(), rx.clone(), cable.clone()]).is_none());
    rx.serial = "different".into();
    assert!(receiver_for(&cable, &[rx, cable.clone()]).is_none());
}

#[test]
fn split_reports_require_one_physical_sibling() {
    let mut d = HidDevice {
        vid: 0x04a5,
        pid: 0x8008,
        path: "out".into(),
        usage_page: 0xff03,
        usage: 0,
        input_len: 0,
        output_len: 16,
        feature_len: 0,
        serial: String::new(),
        container: "a".into(),
        product: String::new(),
        battery_caps: vec![],
    };
    assert_eq!(profile(&d), Some(Dw));
    let mut input = d.clone();
    input.path = "in".into();
    input.usage_page = 0xff04;
    input.input_len = 16;
    assert!(sibling(&d, std::slice::from_ref(&input), 0xff04, 16).is_some());
    assert!(sibling(&d, &[input.clone(), input.clone()], 0xff04, 16).is_none());
    d.container = "b".into();
    assert!(sibling(&d, &[input], 0xff04, 16).is_none());
}
fn split_device(id: u32) -> HidDevice {
    HidDevice {
        vid: (id >> 16) as u16,
        pid: id as u16,
        path: "&mi_01&col03".into(),
        usage_page: 0xff02,
        usage: 2,
        input_len: 0,
        output_len: 0,
        feature_len: 17,
        serial: String::new(),
        container: "a".into(),
        product: String::new(),
        battery_caps: vec![],
    }
}
#[test]
fn split_receivers_match_only_their_feature_collection() {
    for (id, expected) in [
        (0x25A7_FA7B, SplitPct),
        (0x25A7_FA7C, SplitPct),
        (0x25A7_FA07, SplitTen),
        (0x25A7_FA7E, SplitTen),
        (0x260D_1026, SplitTen),
        (0x14A5_C009, SplitPct),
    ] {
        let mut d = split_device(id);
        assert_eq!(profile(&d), Some(expected));
        // Every collection of a listed receiver stays reserved, whatever its shape.
        (d.input_len, d.output_len, d.feature_len) = (17, 17, 0);
        assert!(profile(&d).is_none() && reserved(&d));
    }
    // Headset receivers and an ID without a descriptor dump are not queried.
    for id in [0x3554_FD01, 0x3554_FD13, 0x292B_F112, 0x25A7_FA08] {
        assert!(profile(&split_device(id)).is_none());
    }
}
#[test]
fn split_levels_follow_their_documented_scale() {
    let frame = |level: u8, charging: u8| {
        let mut b = [9, 4, 0, 0, 0, 2, level, charging, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        checksum(&mut b);
        b
    };
    assert_eq!(frame(8, 0)[16], 0x3e);
    let read = |p, b: &[u8]| we(b, 4, true).and_then(|power| split_level(p, power));
    assert_eq!(read(SplitTen, &frame(8, 0)), Some((80, false)));
    assert_eq!(read(SplitTen, &frame(10, 1)), Some((100, true)));
    assert_eq!(read(SplitTen, &frame(15, 0)), None);
    assert_eq!(read(SplitPct, &frame(8, 0)), Some((8, false)));
    assert_eq!(read(SplitPct, &frame(15, 0)), Some((15, false)));
    let mut bad = frame(15, 0);
    bad[16] ^= 1;
    assert_eq!(read(SplitPct, &bad), None);
}
#[test]
fn documented_direct_ids_keep_their_transport_and_collection() {
    for (id, transport) in [
        (0x3710_3414, Cable),
        (0x373B_11D9, Transport::Rx),
        (0x373B_11E4, Cable),
        (0x3554_F503, Transport::Rx),
        (0x3554_F511, Cable),
        (0x3554_F523, Transport::Rx),
        (0x3554_F535, Transport::Rx),
        (0x3554_FB08, Transport::Rx),
        (0x3710_5502, Transport::Rx),
        (0x373B_104B, Cable),
        (0x373B_111A, Transport::Rx),
        (0x373B_11D8, Transport::Rx),
        (0x373B_12CC, Transport::Rx),
    ] {
        let mut d = split_device(id);
        (d.input_len, d.output_len, d.feature_len) = (17, 17, 0);
        assert_eq!(profile(&d), Some(C17));
        assert!(entry(&d).is_some_and(|(_, t)| t == transport));
        d.usage_page ^= 0x40;
        assert!(profile(&d).is_none());
    }
}
#[test]
fn receiver_captures_keep_their_level() {
    let direct = [8, 4, 0, 0, 0, 2, 0x46, 0, 0x0f, 0x81, 0, 0, 0, 0, 0, 0];
    let mut frame = [0; 17];
    frame[..16].copy_from_slice(&direct);
    checksum(&mut frame);
    assert_eq!(c17(&frame, false), Some((70, false)));
    frame[6..10].copy_from_slice(&[0x5f, 1, 0x0f, 0xec]);
    frame[16] = 0xec;
    assert_eq!(c17(&frame, false), Some((95, true)));
    let split = |level, charging| {
        let mut b = [9, 4, 0, 0, 0, 2, level, charging, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        checksum(&mut b);
        we(&b, 4, true).and_then(|power| split_level(SplitPct, power))
    };
    assert_eq!(split(0x37, 0), Some((55, false)));
    assert_eq!(split(0x4b, 1), Some((75, true)));
}
#[test]
fn nearlink_receivers_match_only_their_own_collection() {
    for (id, expected, page, usage) in [
        (0x7768_6425, Press, 0xffb2, 1),
        (0x7768_6426, Press, 0xffb2, 1),
        (0x7768_642E, Press, 0xffb2, 1),
        (0x363C_ED00, Ahub, 0xffa0, 2),
    ] {
        let mut d = split_device(id);
        (d.input_len, d.output_len, d.feature_len) = (64, 64, 0);
        (d.usage_page, d.usage) = (page, usage);
        assert_eq!(profile(&d), Some(expected));
        d.usage_page = 0xffaa;
        assert!(profile(&d).is_none() && reserved(&d));
    }
}
#[test]
fn darmoshark_4k_receiver_matches_only_its_feature_collection() {
    let mut d = split_device(0x2023_F006);
    (d.usage_page, d.usage, d.feature_len) = (0xffff, 0, 65);
    assert_eq!(profile(&d), Some(A5));
    let captured = [0, 0xa1, 0, 2, 2, 0, 0x83, 0, 0x64, 0];
    assert_eq!(feature00::parse(A5, &captured), Some((100, false)));
    d.feature_len = 17;
    assert!(profile(&d).is_none() && reserved(&d));
    // The same maker's firmware update devices.
    for id in [0x2023_F005, 0x2023_F007] {
        assert!(entry(&split_device(id)).is_none());
    }
}
/// IDs known only from a descriptor, their vendor family or an incomplete capture. No request may
/// be sent to them, whatever collection they expose, until their own protocol is documented.
/// Many of them are split receivers whose level scale is unknown as well.
const HELD: &[u32] = &[
    0x047D_80D6,
    0x12D1_10D8,
    0x2022_2865,
    0x2022_2869,
    0x2023_F024,
    0x25A7_FA09,
    0x25A7_FA0A,
    0x25A7_FA34,
    0x25A7_FA48,
    0x25A7_FA49,
    0x25A7_FA55,
    0x25A7_FA99,
    0x25AA_400F,
    0x260D_1062,
    0x260D_1079,
    0x260D_1112,
    0x260D_1118,
    0x260D_1125,
    0x3299_5406,
    0x3554_F501,
    0x3554_F5B9,
    0x3554_FB1A,
    0x3554_FB45,
    0x35AB_0004,
    0x35BB_D011,
    0x363C_FF9F,
    0x3662_2004,
    0x3662_2006,
    0x369B_0184,
    0x3710_3507,
    0x3710_3524,
    0x3710_7503,
    0x3738_00AE,
    0x379A_3331,
    0x379A_3906,
    0x379A_3907,
    0x379A_3930,
    0x7768_642D,
    0x7768_6D26,
];
#[test]
fn ids_without_protocol_evidence_are_never_queried() {
    assert_eq!(HELD.len(), 39);
    for &id in HELD {
        let mut d = split_device(id);
        assert!(entry(&d).is_none() && !reserved(&d), "{id:08X}");
        for shape in [
            (0xff02, 2, 0, 0, 17),
            (0xff02, 2, 17, 17, 0),
            (0xffff, 0, 0, 0, 65),
            (0xffb2, 1, 64, 64, 0),
            (0xffa0, 2, 64, 64, 0),
        ] {
            (
                d.usage_page,
                d.usage,
                d.input_len,
                d.output_len,
                d.feature_len,
            ) = shape;
            assert!(profile(&d).is_none(), "{id:08X}");
        }
    }
}
