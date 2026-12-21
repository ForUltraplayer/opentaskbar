//! Poly / Plantronics BT600 & BT700 (`VID 0x047F`) wireless headset battery reader.
//!
//! Covers 3 explicitly listed PIDs on interface 3 `0xFFA2:0x0003`:
//! - BT600 (`047F:02EE`, `047F:02F7`): 64-byte Output Report `0x07` + optional 2-byte `06 01` nudge.
//! - BT700 (`047F:02E6`): 504-byte Output Report `0x07`, strictly skipping `06 01`.
//!
//! Read-only HELLO + GET `0A/1A` exchange with a 64-packet skip budget so multi-fragment
//! catalogue reports and concurrent Poly Studio traffic do not hide replies.

use crate::wireless_battery::vendors::*;

pub const POLY_VID: u16 = 0x047F;
pub const POLY_BT700_PID: u16 = 0x02E6;
pub const POLY_BT600_02EE_PID: u16 = 0x02EE;
pub const POLY_BT600_02F7_PID: u16 = 0x02F7;

const POLY_USAGE_PAGE: u16 = 0xFFA2;
const POLY_USAGE: u16 = 0x0003;
const POLY_REPORT_ID: u8 = 0x07;
const POLY_HEADER: [u8; 4] = [0x07, 0x01, 0x01, 0x10];
const POLY_SKIP_BUDGET: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolyModelKind {
    Bt600,
    Bt700,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PolyAudioProfile {
    pub pid: u16,
    pub kind: PolyModelKind,
    pub default_name: &'static str,
}

const POLY_AUDIO_PROFILES: &[PolyAudioProfile] = &[
    PolyAudioProfile {
        pid: POLY_BT600_02EE_PID,
        kind: PolyModelKind::Bt600,
        default_name: "Plantronics BT600",
    },
    PolyAudioProfile {
        pid: POLY_BT600_02F7_PID,
        kind: PolyModelKind::Bt600,
        default_name: "Plantronics BT600",
    },
    PolyAudioProfile {
        pid: POLY_BT700_PID,
        kind: PolyModelKind::Bt700,
        default_name: "Poly BT700",
    },
];

pub fn poly_audio_profile(vid: u16, pid: u16) -> Option<PolyAudioProfile> {
    if vid != POLY_VID {
        return None;
    }
    POLY_AUDIO_PROFILES.iter().copied().find(|p| p.pid == pid)
}

/// Exact collection gate shared between runtime probing and `--dump-wireless-hid`.
pub fn poly_audio_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    let Some(profile) = poly_audio_profile(d.vid, d.pid) else {
        return Err("pid");
    };
    if hid_interface_number(&d.path).is_some_and(|mi| mi != 3) {
        return Err("interface");
    }
    if d.usage_page != POLY_USAGE_PAGE || d.usage != POLY_USAGE {
        return Err("usage_page_or_usage");
    }
    if d.input_len < 64 || d.output_len < 64 {
        return Err("report_length");
    }
    match profile.kind {
        PolyModelKind::Bt600 => Ok("poly_bt600_ffa2"),
        PolyModelKind::Bt700 => Ok("poly_bt700_ffa2"),
    }
}

pub fn poly_output_report_len(profile: PolyAudioProfile, declared_out_len: u16) -> usize {
    let min_len = match profile.kind {
        PolyModelKind::Bt600 => 64,
        PolyModelKind::Bt700 => 504,
    };
    usize::from(declared_out_len).max(min_len)
}

pub fn build_poly_dongle_hello(out_len: usize) -> Vec<u8> {
    let mut frame = vec![0u8; out_len.max(64)];
    frame[..11].copy_from_slice(&[
        POLY_REPORT_ID,
        0x01,
        0x01,
        0x10,
        0x07,
        0x00,
        0x00,
        0x00,
        0x01,
        0x01,
        0x02,
    ]);
    frame
}

pub fn build_poly_headset_hello(out_len: usize) -> Vec<u8> {
    let mut frame = vec![0u8; out_len.max(64)];
    frame[..11].copy_from_slice(&[
        POLY_REPORT_ID,
        0x01,
        0x01,
        0x10,
        0x07,
        0x20,
        0x00,
        0x00,
        0x01,
        0x01,
        0x02,
    ]);
    frame
}

pub fn build_poly_battery_request(out_len: usize) -> Vec<u8> {
    let mut frame = vec![0u8; out_len.max(64)];
    frame[..11].copy_from_slice(&[
        POLY_REPORT_ID,
        0x01,
        0x01,
        0x10,
        0x06,
        0x20,
        0x00,
        0x00,
        0x02,
        0x0A,
        0x1A,
    ]);
    frame
}

pub fn is_poly_hello_ack(raw: &[u8], expected_addr: u8) -> bool {
    raw.len() >= 11
        && raw[..4] == POLY_HEADER
        && raw[5] == expected_addr
        && raw[8] == 0x08
        && raw[9] == 0x01
        && raw[10] == 0x02
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PolyBatteryReading {
    pub percent: u8,
    pub charging: bool,
    pub time_to_empty_min: u16,
}

/// Validates and decodes a Poly GET `0A/1A` reply (`r.len() >= 16`).
pub fn parse_poly_battery_reply(raw: &[u8]) -> Option<PolyBatteryReading> {
    if raw.len() < 16
        || raw[..4] != POLY_HEADER
        || raw[5] != 0x02
        || raw[8] != 0x03
        || raw[9] != 0x0A
        || raw[10] != 0x1A
    {
        return None;
    }
    let level = raw[11];
    let level_count = raw[12];
    if level_count < 2 || level >= level_count {
        return None;
    }
    let percent = ((u16::from(level) * 100) / u16::from(level_count - 1)).min(100) as u8;
    let charging = raw[13] != 0;
    let time_to_empty_min = u16::from_be_bytes([raw[14], raw[15]]);
    Some(PolyBatteryReading {
        percent,
        charging,
        time_to_empty_min,
    })
}

// ---------------------------------------------------------------------------
// Live probing
// ---------------------------------------------------------------------------

fn drain_input_reports(session: &HidSession, buf_len: usize) {
    let mut scratch = vec![0u8; buf_len];
    for _ in 0..12 {
        if session.read_report(&mut scratch, 1).is_none() {
            break;
        }
    }
}

fn probe_poly_device(
    d: &HidDevice,
    profile: PolyAudioProfile,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<PolyBatteryReading> {
    if budget.expired(cancel) || budget.remaining_ms() < 120 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    let in_len = usize::from(d.input_len).max(64);
    let out_len = poly_output_report_len(profile, d.output_len);
    drain_input_reports(&session, in_len);

    // BT600 only: optional 2-byte attach nudge; MUST be skipped on BT700 (02E6).
    if profile.kind == PolyModelKind::Bt600 {
        let nudge = [0x06u8, 0x01u8];
        let _ = session.write_report(&nudge, budget.remaining_ms().min(50));
    }

    let mut resp = vec![0u8; in_len];

    // Step 1: Dongle HELLO (addr 0x00 -> ACK addr 0x00)
    let dongle_hello = build_poly_dongle_hello(out_len);
    let wait1 = budget.remaining_ms().min(280);
    if wait1 < 40 {
        return None;
    }
    session.transact_bounded(
        &dongle_hello,
        &mut resp,
        wait1,
        POLY_SKIP_BUDGET,
        |pkt| is_poly_hello_ack(pkt, 0x00),
        cancel,
    )?;

    // Step 2: Headset HELLO (addr 0x20 -> ACK addr 0x02); timeout means headset offline
    let headset_hello = build_poly_headset_hello(out_len);
    let wait2 = budget.remaining_ms().min(280);
    if wait2 < 40 {
        return None;
    }
    session.transact_bounded(
        &headset_hello,
        &mut resp,
        wait2,
        POLY_SKIP_BUDGET,
        |pkt| is_poly_hello_ack(pkt, 0x02),
        cancel,
    )?;

    // Step 3: Battery GET (0A/1A)
    let bat_req = build_poly_battery_request(out_len);
    let wait3 = budget.remaining_ms().min(320);
    if wait3 < 40 {
        return None;
    }
    let n = session.transact_bounded(
        &bat_req,
        &mut resp,
        wait3,
        POLY_SKIP_BUDGET,
        |pkt| parse_poly_battery_reply(pkt).is_some(),
        cancel,
    )?;
    parse_poly_battery_reply(&resp[..n])
}

/// Probes connected Poly / Plantronics BT600 & BT700 dongles. Zero I/O when absent, when
/// `policy.listen_only` is set, or when `"poly"` / `"plantronics"` is disabled.
pub fn probe_poly_audio_with_emit(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    if policy.listen_only
        || budget.expired(cancel)
        || policy.is_vid_disabled(POLY_VID, "Poly")
        || policy.has_disabled_token("plantronics")
    {
        return;
    }
    let mut seen: HashSet<String> = HashSet::new();
    for d in devices {
        if budget.expired(cancel) {
            break;
        }
        let Some(profile) = poly_audio_profile(d.vid, d.pid) else {
            continue;
        };
        if poly_audio_collection_match(d).is_err() {
            continue;
        }
        let id = d.id("poly");
        if seen.contains(&id) {
            continue;
        }
        if let Some(bat) = probe_poly_device(d, profile, budget, cancel) {
            seen.insert(id.clone());
            let name = if d.product.trim().is_empty() {
                profile.default_name.to_owned()
            } else {
                d.product.trim().to_owned()
            };
            emit(reading_with_meta(
                id,
                name,
                percent_01(i32::from(bat.percent)),
                true,
                bat.charging,
                BatterySource::StandardHid,
                WirelessDeviceKind::Headphones,
                None,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hid(pid: u16, page: u16, usage: u16, in_len: u16, out_len: u16, path: &str) -> HidDevice {
        HidDevice {
            path: path.to_owned(),
            vid: POLY_VID,
            pid,
            usage_page: page,
            usage,
            input_len: in_len,
            output_len: out_len,
            feature_len: 0,
            product: String::new(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn poly_collections_and_bt700_padding() {
        let bt600 = hid(
            POLY_BT600_02EE_PID,
            0xFFA2,
            0x0003,
            64,
            64,
            r"\\?\HID#VID_047F&PID_02EE&MI_03#1",
        );
        let bt700 = hid(
            POLY_BT700_PID,
            0xFFA2,
            0x0003,
            64,
            504,
            r"\\?\HID#VID_047F&PID_02E6&MI_03#1",
        );
        assert_eq!(poly_audio_collection_match(&bt600), Ok("poly_bt600_ffa2"));
        assert_eq!(poly_audio_collection_match(&bt700), Ok("poly_bt700_ffa2"));
        assert_eq!(
            poly_output_report_len(
                poly_audio_profile(POLY_VID, POLY_BT600_02EE_PID).unwrap(),
                64
            ),
            64
        );
        assert_eq!(
            poly_output_report_len(poly_audio_profile(POLY_VID, POLY_BT700_PID).unwrap(), 64),
            504
        );

        // Wrong interface or BT700 sibling 0xFFA0 rejected
        let bt700_ffa0 = hid(
            POLY_BT700_PID,
            0xFFA0,
            0x0001,
            64,
            64,
            r"\\?\HID#VID_047F&PID_02E6&MI_03#1",
        );
        assert_eq!(
            poly_audio_collection_match(&bt700_ffa0),
            Err("usage_page_or_usage")
        );
        let wrong_mi = hid(
            POLY_BT600_02F7_PID,
            0xFFA2,
            0x0003,
            64,
            64,
            r"\\?\HID#VID_047F&PID_02F7&MI_02#1",
        );
        assert_eq!(poly_audio_collection_match(&wrong_mi), Err("interface"));
    }

    #[test]
    fn poly_bt600_and_bt700_vectors() {
        // Vector 1: BT600 (64 B out, level 7 of 11, discharging, 750 min)
        let req1 = build_poly_battery_request(64);
        assert_eq!(req1.len(), 64);
        assert_eq!(
            &req1[..11],
            &[
                0x07, 0x01, 0x01, 0x10, 0x06, 0x20, 0x00, 0x00, 0x02, 0x0A, 0x1A
            ]
        );
        let mut rep1 = [0u8; 64];
        rep1[..17].copy_from_slice(&[
            0x07, 0x01, 0x01, 0x10, 0x0B, 0x02, 0x00, 0x00, 0x03, 0x0A, 0x1A, 0x07, 0x0B, 0x00,
            0x02, 0xEE, 0x01,
        ]);
        assert_eq!(
            parse_poly_battery_reply(&rep1),
            Some(PolyBatteryReading {
                percent: 70,
                charging: false,
                time_to_empty_min: 750,
            })
        );

        // Vector 2: BT700 (504 B out, level 3 of 6, charging, 360 min)
        let req2 = build_poly_battery_request(504);
        assert_eq!(req2.len(), 504);
        assert_eq!(
            &req2[..11],
            &[
                0x07, 0x01, 0x01, 0x10, 0x06, 0x20, 0x00, 0x00, 0x02, 0x0A, 0x1A
            ]
        );
        let mut rep2 = [0u8; 64];
        rep2[..17].copy_from_slice(&[
            0x07, 0x01, 0x01, 0x10, 0x0B, 0x02, 0x00, 0x00, 0x03, 0x0A, 0x1A, 0x03, 0x06, 0x01,
            0x01, 0x68, 0x01,
        ]);
        assert_eq!(
            parse_poly_battery_reply(&rep2),
            Some(PolyBatteryReading {
                percent: 60,
                charging: true,
                time_to_empty_min: 360,
            })
        );

        // Boundary 0% valid; invalid level_count (<2) or level >= level_count rejected
        let mut rep_zero = rep2;
        rep_zero[11] = 0x00;
        rep_zero[13] = 0x00;
        assert_eq!(
            parse_poly_battery_reply(&rep_zero).map(|r| r.percent),
            Some(0)
        );
        let mut bad_cnt = rep2;
        bad_cnt[12] = 0x01;
        assert_eq!(parse_poly_battery_reply(&bad_cnt), None);
        let mut oob = rep2;
        oob[11] = 0x06;
        assert_eq!(parse_poly_battery_reply(&oob), None);

        // HELLO ACKs and unsolicited/catalogue packets
        let dongle_ack = [
            0x07, 0x01, 0x01, 0x10, 0x07, 0x00, 0x00, 0x00, 0x08, 0x01, 0x02,
        ];
        let headset_ack = [
            0x07, 0x01, 0x01, 0x10, 0x07, 0x02, 0x00, 0x00, 0x08, 0x01, 0x02,
        ];
        assert!(is_poly_hello_ack(&dongle_ack, 0x00));
        assert!(!is_poly_hello_ack(&dongle_ack, 0x02));
        assert!(is_poly_hello_ack(&headset_ack, 0x02));
    }
}
