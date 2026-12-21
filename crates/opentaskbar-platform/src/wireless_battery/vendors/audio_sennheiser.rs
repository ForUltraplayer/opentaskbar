#![allow(clippy::undocumented_unsafe_blocks)]
//! Sennheiser GSP 370 & EPOS H3PRO Hybrid (`VID 0x1395`) wireless headset battery readers.
//!
//! - Sennheiser GSP 370 (`1395:009A`): USB CDC ACM serial port (interface 4, `921600 8N1`),
//!   HCI vendor command `01 9C FC 00`, skipped when in use, closed immediately after poll.
//! - EPOS H3PRO Hybrid (`1395:0303` dongle & `1395:0101` USB cable): interface 3
//!   `0xFFFF:0x0001`, 107-byte Report `0x01`, `EB FE` framing with 16-bit little-endian words
//!   and MSB-first CRC-8 (`poly = 0x07`, `init = 0xFF`).
//!
//! Neither protocol reports a charging flag; charging is always reported as `false`.

use crate::wireless_battery::vendors::*;

pub const SENNHEISER_VID: u16 = 0x1395;
pub const SENNHEISER_GSP370_PID: u16 = 0x009A;
pub const EPOS_H3PRO_DONGLE_PID: u16 = 0x0303;
pub const EPOS_H3PRO_CABLE_PID: u16 = 0x0101;

const EPOS_REPORT_ID: u8 = 0x01;
const EPOS_REPORT_LEN: usize = 107;
const EPOS_USAGE_PAGE: u16 = 0xFFFF;
const EPOS_USAGE: u16 = 0x0001;
const EPOS_VERSION: u16 = 0x0001;
const EPOS_TYPE_REQ_REP: u16 = 0x0004;
const EPOS_TARGET_LOCAL: u16 = 0x0001;
const EPOS_TARGET_DONGLE_PEER: u16 = 0x0005;
const EPOS_GROUP_CONN: u16 = 0x0001;
const EPOS_CMD_CONN: u16 = 0x0009;
const EPOS_GROUP_BATTERY: u16 = 0x0012;
const EPOS_CMD_BATTERY: u16 = 0x0003;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SennheiserProtocol {
    Gsp370CdcSerial,
    EposH3ProDongle,
    EposH3ProCable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SennheiserAudioProfile {
    pub pid: u16,
    pub protocol: SennheiserProtocol,
    pub default_name: &'static str,
}

const SENNHEISER_PROFILES: &[SennheiserAudioProfile] = &[
    SennheiserAudioProfile {
        pid: SENNHEISER_GSP370_PID,
        protocol: SennheiserProtocol::Gsp370CdcSerial,
        default_name: "Sennheiser GSP 370",
    },
    SennheiserAudioProfile {
        pid: EPOS_H3PRO_CABLE_PID,
        protocol: SennheiserProtocol::EposH3ProCable,
        default_name: "EPOS H3PRO Hybrid",
    },
    SennheiserAudioProfile {
        pid: EPOS_H3PRO_DONGLE_PID,
        protocol: SennheiserProtocol::EposH3ProDongle,
        default_name: "EPOS H3PRO Hybrid",
    },
];

pub fn sennheiser_audio_profile(vid: u16, pid: u16) -> Option<SennheiserAudioProfile> {
    if vid != SENNHEISER_VID {
        return None;
    }
    SENNHEISER_PROFILES.iter().copied().find(|p| p.pid == pid)
}

/// Exact collection gate shared between runtime probing and `--dump-wireless-hid`.
pub fn sennheiser_audio_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    let Some(profile) = sennheiser_audio_profile(d.vid, d.pid) else {
        return Err("pid");
    };
    match profile.protocol {
        SennheiserProtocol::Gsp370CdcSerial => Err("cdc_serial_transport"),
        SennheiserProtocol::EposH3ProDongle | SennheiserProtocol::EposH3ProCable => {
            if hid_interface_number(&d.path).is_some_and(|mi| mi != 3) {
                return Err("interface");
            }
            if d.usage_page != EPOS_USAGE_PAGE || d.usage != EPOS_USAGE {
                return Err("usage_page_or_usage");
            }
            if usize::from(d.input_len) != EPOS_REPORT_LEN
                || usize::from(d.output_len) != EPOS_REPORT_LEN
            {
                return Err("report_length");
            }
            Ok("epos_h3pro_107")
        }
    }
}

// ---------------------------------------------------------------------------
// 1. Sennheiser GSP 370 (1395:009A, USB CDC ACM Serial 921600 8N1)
// ---------------------------------------------------------------------------

pub const GSP370_BATTERY_REQUEST: [u8; 4] = [0x01, 0x9C, 0xFC, 0x00];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gsp370Reply {
    Level(u8),
    Offline,
}

/// Scans a Sennheiser GSP 370 serial HCI event stream for `04 0E <len> 01 9C FC <status> [pct]`,
/// skipping unrelated dongle events such as `04 E9 00` / `04 E8 00`.
pub fn parse_gsp370_stream(stream: &[u8]) -> Option<Gsp370Reply> {
    let mut i = 0usize;
    while i + 6 <= stream.len() {
        if stream[i] == 0x04
            && stream[i + 1] == 0x0E
            && stream[i + 3] == 0x01
            && stream[i + 4] == 0x9C
            && stream[i + 5] == 0xFC
        {
            let plen = usize::from(stream[i + 2]);
            let end = i + 3 + plen;
            if plen >= 4 && end <= stream.len() {
                let status = stream[i + 6];
                if status == 0x0C {
                    return Some(Gsp370Reply::Offline);
                }
                if status == 0x00 && plen == 5 && stream[i + 7] <= 100 {
                    return Some(Gsp370Reply::Level(stream[i + 7]));
                }
            }
        }
        i += 1;
    }
    None
}

// ---------------------------------------------------------------------------
// 2. EPOS H3PRO Hybrid (1395:0303 dongle & 1395:0101 USB cable, 107 B HID)
// ---------------------------------------------------------------------------

/// MSB-first non-reflected CRC-8 (`poly = 0x07`, `init = 0xFF`) used by EPOS H3PRO Hybrid.
pub fn epos_h3pro_crc8(data: &[u8]) -> u8 {
    let mut crc = 0xFFu8;
    for &byte in data {
        crc ^= byte;
        for _ in 0..8 {
            if (crc & 0x80) != 0 {
                crc = (crc << 1) ^ 0x07;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

/// Builds a 107-byte EPOS H3PRO Hybrid HID Output Report `0x01` with 16-bit LE words.
pub fn build_epos_h3pro_request(target: u16, group: u16, cmd: u16) -> [u8; EPOS_REPORT_LEN] {
    let mut frame = [0u8; EPOS_REPORT_LEN];
    let mut payload = [0u8; 4];
    payload[0..2].copy_from_slice(&group.to_le_bytes());
    payload[2..4].copy_from_slice(&cmd.to_le_bytes());
    let crc = epos_h3pro_crc8(&payload);

    frame[0] = EPOS_REPORT_ID;
    frame[1] = 0xEB;
    frame[2] = 0xFE;
    frame[3..5].copy_from_slice(&EPOS_VERSION.to_le_bytes());
    frame[5..7].copy_from_slice(&EPOS_TYPE_REQ_REP.to_le_bytes());
    frame[7..9].copy_from_slice(&target.to_le_bytes());
    frame[9..11].copy_from_slice(&4u16.to_le_bytes());
    frame[11] = crc;
    frame[12] = 0x00;
    frame[13..17].copy_from_slice(&payload);
    frame
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EposH3ProReply {
    Value(u16),
    OfflineBounced,
    Ignore,
}

/// Validates and decodes an EPOS H3PRO Hybrid 107-byte Input Report `0x01` for
/// `(sent_target, expected_group, expected_cmd)`.
pub fn classify_epos_h3pro_reply(
    raw: &[u8],
    sent_target: u16,
    expected_group: u16,
    expected_cmd: u16,
) -> EposH3ProReply {
    if raw.len() < 13 || raw[0] != EPOS_REPORT_ID || raw[1] != 0xEB || raw[2] != 0xFE {
        return EposH3ProReply::Ignore;
    }
    let msg_type = u16::from_le_bytes([raw[5], raw[6]]);
    if msg_type != EPOS_TYPE_REQ_REP {
        return EposH3ProReply::Ignore;
    }
    let reply_target = u16::from_le_bytes([raw[7], raw[8]]);
    let payload_len = usize::from(u16::from_le_bytes([raw[9], raw[10]]));
    if payload_len < 4 || !payload_len.is_multiple_of(2) || 13 + payload_len > raw.len() {
        return EposH3ProReply::Ignore;
    }
    let expected_crc = u16::from(epos_h3pro_crc8(&raw[13..13 + payload_len]));
    let frame_crc = u16::from_le_bytes([raw[11], raw[12]]);
    if frame_crc != expected_crc {
        return EposH3ProReply::Ignore;
    }
    let group = u16::from_le_bytes([raw[13], raw[14]]);
    let cmd = u16::from_le_bytes([raw[15], raw[16]]);
    if group != expected_group || cmd != expected_cmd {
        return EposH3ProReply::Ignore;
    }
    if sent_target == EPOS_TARGET_DONGLE_PEER && reply_target == EPOS_TARGET_LOCAL {
        return EposH3ProReply::OfflineBounced;
    }
    if reply_target != sent_target.saturating_sub(1) || payload_len < 6 {
        return EposH3ProReply::Ignore;
    }
    let value = u16::from_le_bytes([raw[17], raw[18]]);
    EposH3ProReply::Value(value)
}

// ---------------------------------------------------------------------------
// Live probing
// ---------------------------------------------------------------------------

fn sleep_cancellable(ms: u64, cancel: &AtomicBool, budget: &Budget) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if budget.expired(cancel) {
            return false;
        }
        let step = end
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(20) as u32;
        if step > 0 {
            unsafe { Sleep(step) };
        }
    }
    !budget.expired(cancel)
}

fn drain_input_reports(session: &HidSession, buf_len: usize) {
    let mut scratch = vec![0u8; buf_len];
    for _ in 0..8 {
        if session.read_report(&mut scratch, 1).is_none() {
            break;
        }
    }
}

fn probe_gsp370_serial(budget: &Budget, cancel: &AtomicBool, emit: &dyn Fn(WirelessReading)) {
    if budget.expired(cancel) || budget.remaining_ms() < 200 {
        return;
    }
    let ports = find_usb_com_ports(SENNHEISER_VID, SENNHEISER_GSP370_PID, Some(4));
    if ports.is_empty() {
        return;
    }
    for (instance_id, com_path) in ports {
        if budget.expired(cancel) || budget.remaining_ms() < 200 {
            break;
        }
        let Some(handle) = open_usb_com_port(&com_path, 921_600) else {
            continue;
        };
        // Settle pacing bounded within the shared poll budget so we never starve other families.
        let settle_ms = u64::from(budget.remaining_ms().saturating_sub(320).min(250));
        if settle_ms > 0 && !sleep_cancellable(settle_ms, cancel, budget) {
            return;
        }
        let write_ms = budget.remaining_ms().min(100);
        if write_ms < 25
            || overlapped_io(handle.raw(), true, write_ms, &GSP370_BATTERY_REQUEST, None)
                .is_none_or(|n| n == 0)
        {
            continue;
        }
        let read_deadline =
            Instant::now() + Duration::from_millis(u64::from(budget.remaining_ms().min(350)));
        let mut acc = Vec::with_capacity(64);
        let mut chunk = [0u8; 64];
        while Instant::now() < read_deadline && !budget.expired(cancel) && acc.len() < 512 {
            let slice_ms = read_deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(120) as u32;
            if slice_ms < 20 {
                break;
            }
            if let Some(n) = overlapped_io(handle.raw(), false, slice_ms, &[], Some(&mut chunk))
                && n > 0
            {
                acc.extend_from_slice(&chunk[..n]);
                match parse_gsp370_stream(&acc) {
                    Some(Gsp370Reply::Level(level)) => {
                        let id = build_device_id(
                            "sennheiser",
                            SENNHEISER_VID,
                            SENNHEISER_GSP370_PID,
                            "",
                            &instance_id,
                        );
                        emit(reading_with_meta(
                            id,
                            "Sennheiser GSP 370".to_owned(),
                            percent_01(i32::from(level)),
                            true,
                            false,
                            BatterySource::StandardHid,
                            WirelessDeviceKind::Headphones,
                            None,
                        ));
                        return;
                    }
                    Some(Gsp370Reply::Offline) => return,
                    None => {}
                }
            }
        }
    }
}

fn epos_exchange(
    session: &HidSession,
    target: u16,
    group: u16,
    cmd: u16,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<EposH3ProReply> {
    let wait_ms = budget.remaining_ms().min(380);
    if wait_ms < 40 {
        return None;
    }
    let req = build_epos_h3pro_request(target, group, cmd);
    let mut resp = [0u8; EPOS_REPORT_LEN];
    let n = session.transact_bounded(
        &req,
        &mut resp,
        wait_ms,
        24,
        |pkt| {
            !matches!(
                classify_epos_h3pro_reply(pkt, target, group, cmd),
                EposH3ProReply::Ignore
            )
        },
        cancel,
    )?;
    Some(classify_epos_h3pro_reply(&resp[..n], target, group, cmd))
}

enum EposH3ProProbe {
    Battery(u8),
    Offline,
    NoResponse,
}

fn probe_epos_h3pro(
    d: &HidDevice,
    is_dongle: bool,
    budget: &Budget,
    cancel: &AtomicBool,
) -> EposH3ProProbe {
    if budget.expired(cancel) || budget.remaining_ms() < 80 {
        return EposH3ProProbe::NoResponse;
    }
    let Some(session) = HidSession::open(&d.path, false) else {
        return EposH3ProProbe::NoResponse;
    };
    drain_input_reports(&session, EPOS_REPORT_LEN);

    if is_dongle {
        let Some(conn) = epos_exchange(
            &session,
            EPOS_TARGET_LOCAL,
            EPOS_GROUP_CONN,
            EPOS_CMD_CONN,
            budget,
            cancel,
        ) else {
            return EposH3ProProbe::NoResponse;
        };
        match conn {
            EposH3ProReply::Value(0) => return EposH3ProProbe::Offline,
            EposH3ProReply::Value(_) => {}
            EposH3ProReply::OfflineBounced | EposH3ProReply::Ignore => {
                return EposH3ProProbe::NoResponse;
            }
        }
    }

    let bat_target = if is_dongle {
        EPOS_TARGET_DONGLE_PEER
    } else {
        EPOS_TARGET_LOCAL
    };
    let Some(bat) = epos_exchange(
        &session,
        bat_target,
        EPOS_GROUP_BATTERY,
        EPOS_CMD_BATTERY,
        budget,
        cancel,
    ) else {
        return EposH3ProProbe::NoResponse;
    };
    match bat {
        EposH3ProReply::Value(val) if val <= 100 => EposH3ProProbe::Battery(val as u8),
        EposH3ProReply::OfflineBounced => EposH3ProProbe::Offline,
        _ => EposH3ProProbe::NoResponse,
    }
}

/// Probes connected Sennheiser GSP 370 (serial) & EPOS H3PRO Hybrid (HID) headsets.
/// Zero I/O when absent, when `policy.listen_only` is set, or when `"sennheiser"` / `"epos"`
/// is disabled. Prefers USB cable (`0101`) over dongle (`0303`) when deduplicating H3PRO.
pub fn probe_sennheiser_audio_with_emit(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    if policy.listen_only
        || budget.expired(cancel)
        || policy.is_vid_disabled(SENNHEISER_VID, "Sennheiser")
        || policy.has_disabled_token("epos")
    {
        return;
    }

    // EPOS H3PRO Hybrid: sort USB cable (0101) ahead of dongle (0303) and deduplicate.
    let mut epos_candidates: Vec<(&HidDevice, SennheiserAudioProfile)> = devices
        .iter()
        .filter_map(|d| {
            let profile = sennheiser_audio_profile(d.vid, d.pid)?;
            sennheiser_audio_collection_match(d).ok()?;
            Some((d, profile))
        })
        .collect();
    epos_candidates.sort_by_key(|(_, p)| match p.protocol {
        SennheiserProtocol::EposH3ProCable => 0u8,
        SennheiserProtocol::EposH3ProDongle => 1u8,
        SennheiserProtocol::Gsp370CdcSerial => 2u8,
    });

    let mut resolved_epos: HashSet<String> = HashSet::new();
    for (d, profile) in epos_candidates {
        if budget.expired(cancel) {
            break;
        }
        let serial = d.serial.trim();
        let id = if serial.is_empty() {
            format!("sennheiser:{SENNHEISER_VID:04X}:{EPOS_H3PRO_DONGLE_PID:04X}:paired")
        } else {
            build_device_id(
                "sennheiser",
                SENNHEISER_VID,
                EPOS_H3PRO_DONGLE_PID,
                serial,
                "",
            )
        };
        if resolved_epos.contains(&id) {
            continue;
        }
        let is_dongle = profile.protocol == SennheiserProtocol::EposH3ProDongle;
        match probe_epos_h3pro(d, is_dongle, budget, cancel) {
            EposH3ProProbe::Battery(level) => {
                resolved_epos.insert(id.clone());
                let name = if d.product.trim().is_empty() {
                    profile.default_name.to_owned()
                } else {
                    d.product.trim().to_owned()
                };
                emit(reading_with_meta(
                    id,
                    name,
                    percent_01(i32::from(level)),
                    true,
                    false,
                    BatterySource::StandardHid,
                    WirelessDeviceKind::Headphones,
                    None,
                ));
            }
            EposH3ProProbe::Offline => {
                resolved_epos.insert(id);
            }
            EposH3ProProbe::NoResponse => {}
        }
    }

    probe_gsp370_serial(budget, cancel, emit);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hid(pid: u16, page: u16, usage: u16, in_len: u16, out_len: u16, path: &str) -> HidDevice {
        HidDevice {
            path: path.to_owned(),
            vid: SENNHEISER_VID,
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
    fn sennheiser_and_epos_collection_gates() {
        // GSP 370 is CDC serial only (HID iface 3 carries media keys only)
        assert_eq!(
            sennheiser_audio_collection_match(&hid(
                SENNHEISER_GSP370_PID,
                0xFFFF,
                0x0001,
                107,
                107,
                r"\\?\HID#VID_1395&PID_009A&MI_03#1"
            )),
            Err("cdc_serial_transport")
        );

        // EPOS H3PRO Hybrid (dongle 0303 & cable 0101): iface 3, FFFF:0001, exact 107/107
        for pid in [EPOS_H3PRO_DONGLE_PID, EPOS_H3PRO_CABLE_PID] {
            assert_eq!(
                sennheiser_audio_collection_match(&hid(
                    pid,
                    0xFFFF,
                    0x0001,
                    107,
                    107,
                    r"\\?\HID#VID_1395&PID_0303&MI_03#1"
                )),
                Ok("epos_h3pro_107")
            );
            assert_eq!(
                sennheiser_audio_collection_match(&hid(
                    pid,
                    0xFFFF,
                    0x0001,
                    106,
                    106,
                    r"\\?\HID#VID_1395&PID_0303&MI_03#1"
                )),
                Err("report_length")
            );
            assert_eq!(
                sennheiser_audio_collection_match(&hid(
                    pid,
                    0xFFFF,
                    0x0001,
                    107,
                    107,
                    r"\\?\HID#VID_1395&PID_0303&MI_02#1"
                )),
                Err("interface")
            );
        }
    }

    #[test]
    fn gsp370_serial_and_epos_h3pro_vectors() {
        // GSP 370 Vector 1: online 75% preceded by unrelated dongle event 04 E9 00
        assert_eq!(GSP370_BATTERY_REQUEST, [0x01, 0x9C, 0xFC, 0x00]);
        let stream1 = [
            0x04, 0xE9, 0x00, 0x04, 0x0E, 0x05, 0x01, 0x9C, 0xFC, 0x00, 0x4B,
        ];
        assert_eq!(parse_gsp370_stream(&stream1), Some(Gsp370Reply::Level(75)));

        // GSP 370 Vector 2: powered off (status 0x0C)
        let stream2 = [0x04, 0x0E, 0x04, 0x01, 0x9C, 0xFC, 0x0C];
        assert_eq!(parse_gsp370_stream(&stream2), Some(Gsp370Reply::Offline));

        // EPOS H3PRO CRC-8 verification against all spec values
        assert_eq!(epos_h3pro_crc8(&[0x01, 0x00, 0x09, 0x00]), 0x7A);
        assert_eq!(epos_h3pro_crc8(&[0x01, 0x00, 0x09, 0x00, 0x01, 0x00]), 0x35);
        assert_eq!(epos_h3pro_crc8(&[0x12, 0x00, 0x03, 0x00]), 0xA5);
        assert_eq!(epos_h3pro_crc8(&[0x12, 0x00, 0x03, 0x00, 0x50, 0x00]), 0x55);
        assert_eq!(epos_h3pro_crc8(&[0x12, 0x00, 0x03, 0x00, 0x3C, 0x00]), 0x5C);

        // EPOS Vector 1: Dongle 0303 Connected Check + Battery GET (80%)
        let conn_req = build_epos_h3pro_request(EPOS_TARGET_LOCAL, EPOS_GROUP_CONN, EPOS_CMD_CONN);
        assert_eq!(
            &conn_req[..17],
            &[
                0x01, 0xEB, 0xFE, 0x01, 0x00, 0x04, 0x00, 0x01, 0x00, 0x04, 0x00, 0x7A, 0x00, 0x01,
                0x00, 0x09, 0x00
            ]
        );
        let mut conn_rep = [0u8; 107];
        conn_rep[..19].copy_from_slice(&[
            0x01, 0xEB, 0xFE, 0x01, 0x00, 0x04, 0x00, 0x00, 0x00, 0x06, 0x00, 0x35, 0x00, 0x01,
            0x00, 0x09, 0x00, 0x01, 0x00,
        ]);
        assert_eq!(
            classify_epos_h3pro_reply(&conn_rep, EPOS_TARGET_LOCAL, EPOS_GROUP_CONN, EPOS_CMD_CONN),
            EposH3ProReply::Value(1)
        );

        let bat_req = build_epos_h3pro_request(
            EPOS_TARGET_DONGLE_PEER,
            EPOS_GROUP_BATTERY,
            EPOS_CMD_BATTERY,
        );
        assert_eq!(
            &bat_req[..17],
            &[
                0x01, 0xEB, 0xFE, 0x01, 0x00, 0x04, 0x00, 0x05, 0x00, 0x04, 0x00, 0xA5, 0x00, 0x12,
                0x00, 0x03, 0x00
            ]
        );
        let mut bat_rep = [0u8; 107];
        bat_rep[..19].copy_from_slice(&[
            0x01, 0xEB, 0xFE, 0x01, 0x00, 0x04, 0x00, 0x04, 0x00, 0x06, 0x00, 0x55, 0x00, 0x12,
            0x00, 0x03, 0x00, 0x50, 0x00,
        ]);
        assert_eq!(
            classify_epos_h3pro_reply(
                &bat_rep,
                EPOS_TARGET_DONGLE_PEER,
                EPOS_GROUP_BATTERY,
                EPOS_CMD_BATTERY
            ),
            EposH3ProReply::Value(80)
        );

        // Bounced reply (sent target 0x0005, reply target 0x0001) => offline
        let mut bounced = bat_rep;
        bounced[7] = 0x01;
        assert_eq!(
            classify_epos_h3pro_reply(
                &bounced,
                EPOS_TARGET_DONGLE_PEER,
                EPOS_GROUP_BATTERY,
                EPOS_CMD_BATTERY
            ),
            EposH3ProReply::OfflineBounced
        );

        // Bad CRC rejected
        let mut bad_crc = bat_rep;
        bad_crc[11] ^= 0xFF;
        assert_eq!(
            classify_epos_h3pro_reply(
                &bad_crc,
                EPOS_TARGET_DONGLE_PEER,
                EPOS_GROUP_BATTERY,
                EPOS_CMD_BATTERY
            ),
            EposH3ProReply::Ignore
        );

        // EPOS Vector 2: USB cable 0101 Battery GET (60%)
        let cable_req =
            build_epos_h3pro_request(EPOS_TARGET_LOCAL, EPOS_GROUP_BATTERY, EPOS_CMD_BATTERY);
        assert_eq!(&cable_req[7..9], &[0x01, 0x00]);
        let mut cable_rep = [0u8; 107];
        cable_rep[..19].copy_from_slice(&[
            0x01, 0xEB, 0xFE, 0x01, 0x00, 0x04, 0x00, 0x00, 0x00, 0x06, 0x00, 0x5C, 0x00, 0x12,
            0x00, 0x03, 0x00, 0x3C, 0x00,
        ]);
        assert_eq!(
            classify_epos_h3pro_reply(
                &cable_rep,
                EPOS_TARGET_LOCAL,
                EPOS_GROUP_BATTERY,
                EPOS_CMD_BATTERY
            ),
            EposH3ProReply::Value(60)
        );
    }
}
