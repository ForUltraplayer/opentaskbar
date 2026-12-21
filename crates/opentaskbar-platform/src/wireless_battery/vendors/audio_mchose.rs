//! MCHOSE wireless headset battery readers (`VID 0x0D8C`, `0x291D`, `0x3837`).
//!
//! Covers 8 explicitly listed headset PIDs across two protocols:
//! - Protocol A (`55 65 01` on `0xFF90:0x0001`, optional `0xFF82:0x0001` fallback on
//!   `6009`/`600A`/`600D`): V9 Pro (`0D8C:0343` wired USB with strict product-string guard
//!   `"MCHOSE V9 PRO HEADSET"`, deduplicated onto `291D:385D`), V9 Turbo (`3837:6009`/`600D`),
//!   V9 Turbo+ (`3837:600A`), and X9 (`3837:6045`). Dock `3837:6008` is never opened.
//! - Protocol B (`55 AA 01` with XOR checksum on `0xFF07:0x0222`): V9 Pro 2 (`3837:6011`)
//!   and R9 (`3837:6013`).

use crate::wireless_battery::vendors::*;

pub const MCHOSE_CMEDIA_VID: u16 = 0x0D8C;
pub const MCHOSE_V9_PRO_WIRED_PID: u16 = 0x0343;
pub const MCHOSE_V9_PRO_RX_VID: u16 = 0x291D;
pub const MCHOSE_V9_PRO_RX_PID: u16 = 0x385D;
pub const MCHOSE_AUDIO_VID: u16 = 0x3837;

const MCHOSE_V9_PRO_WIRED_PRODUCT: &str = "MCHOSE V9 PRO HEADSET";
const MCHOSE_REPORT_LEN: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MchoseAudioProtocol {
    ProtoAV9ProWired,
    ProtoAV9ProRx,
    ProtoA3837WithFf82Fallback,
    ProtoA3837Ff90Only,
    ProtoBMhubXor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MchoseAudioProfile {
    pub vid: u16,
    pub pid: u16,
    pub logical_vid: u16,
    pub logical_pid: u16,
    pub paired_dedup: bool,
    pub protocol: MchoseAudioProtocol,
    pub default_name: &'static str,
}

const MCHOSE_AUDIO_PROFILES: &[MchoseAudioProfile] = &[
    MchoseAudioProfile {
        vid: MCHOSE_CMEDIA_VID,
        pid: MCHOSE_V9_PRO_WIRED_PID,
        logical_vid: MCHOSE_V9_PRO_RX_VID,
        logical_pid: MCHOSE_V9_PRO_RX_PID,
        paired_dedup: true,
        protocol: MchoseAudioProtocol::ProtoAV9ProWired,
        default_name: "MCHOSE V9 Pro",
    },
    MchoseAudioProfile {
        vid: MCHOSE_V9_PRO_RX_VID,
        pid: MCHOSE_V9_PRO_RX_PID,
        logical_vid: MCHOSE_V9_PRO_RX_VID,
        logical_pid: MCHOSE_V9_PRO_RX_PID,
        paired_dedup: true,
        protocol: MchoseAudioProtocol::ProtoAV9ProRx,
        default_name: "MCHOSE V9 Pro",
    },
    MchoseAudioProfile {
        vid: MCHOSE_AUDIO_VID,
        pid: 0x6009,
        logical_vid: MCHOSE_AUDIO_VID,
        logical_pid: 0x6009,
        paired_dedup: false,
        protocol: MchoseAudioProtocol::ProtoA3837WithFf82Fallback,
        default_name: "MCHOSE V9 Turbo",
    },
    MchoseAudioProfile {
        vid: MCHOSE_AUDIO_VID,
        pid: 0x600D,
        logical_vid: MCHOSE_AUDIO_VID,
        logical_pid: 0x600D,
        paired_dedup: false,
        protocol: MchoseAudioProtocol::ProtoA3837WithFf82Fallback,
        default_name: "MCHOSE V9 Turbo",
    },
    MchoseAudioProfile {
        vid: MCHOSE_AUDIO_VID,
        pid: 0x600A,
        logical_vid: MCHOSE_AUDIO_VID,
        logical_pid: 0x600A,
        paired_dedup: false,
        protocol: MchoseAudioProtocol::ProtoA3837WithFf82Fallback,
        default_name: "MCHOSE V9 Turbo+",
    },
    MchoseAudioProfile {
        vid: MCHOSE_AUDIO_VID,
        pid: 0x6045,
        logical_vid: MCHOSE_AUDIO_VID,
        logical_pid: 0x6045,
        paired_dedup: false,
        protocol: MchoseAudioProtocol::ProtoA3837Ff90Only,
        default_name: "MCHOSE X9",
    },
    MchoseAudioProfile {
        vid: MCHOSE_AUDIO_VID,
        pid: 0x6011,
        logical_vid: MCHOSE_AUDIO_VID,
        logical_pid: 0x6011,
        paired_dedup: false,
        protocol: MchoseAudioProtocol::ProtoBMhubXor,
        default_name: "MCHOSE V9 Pro 2",
    },
    MchoseAudioProfile {
        vid: MCHOSE_AUDIO_VID,
        pid: 0x6013,
        logical_vid: MCHOSE_AUDIO_VID,
        logical_pid: 0x6013,
        paired_dedup: false,
        protocol: MchoseAudioProtocol::ProtoBMhubXor,
        default_name: "MCHOSE R9",
    },
];

pub fn mchose_audio_profile(vid: u16, pid: u16) -> Option<MchoseAudioProfile> {
    MCHOSE_AUDIO_PROFILES
        .iter()
        .copied()
        .find(|p| p.vid == vid && p.pid == pid)
}

/// Exact collection gate shared between runtime probing and `--dump-wireless-hid`.
pub fn mchose_audio_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    let Some(profile) = mchose_audio_profile(d.vid, d.pid) else {
        return Err("pid");
    };
    if usize::from(d.input_len) < MCHOSE_REPORT_LEN || usize::from(d.output_len) < MCHOSE_REPORT_LEN
    {
        return Err("report_length");
    }
    match profile.protocol {
        MchoseAudioProtocol::ProtoAV9ProWired => {
            // Mandatory product-string guard prevents probing unrelated C-Media 0D8C audio devices.
            if d.product.trim() != MCHOSE_V9_PRO_WIRED_PRODUCT {
                return Err("product_string");
            }
            if d.usage_page != 0xFF90 || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            Ok("mchose_v9pro_wired_ff90")
        }
        MchoseAudioProtocol::ProtoAV9ProRx | MchoseAudioProtocol::ProtoA3837Ff90Only => {
            if d.usage_page != 0xFF90 || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            Ok("mchose_55_ff90")
        }
        MchoseAudioProtocol::ProtoA3837WithFf82Fallback => {
            if d.usage != 0x0001 || !matches!(d.usage_page, 0xFF90 | 0xFF82) {
                return Err("usage_page_or_usage");
            }
            if d.usage_page == 0xFF90 {
                Ok("mchose_55_ff90")
            } else {
                Ok("mchose_55_ff82")
            }
        }
        MchoseAudioProtocol::ProtoBMhubXor => {
            if d.usage_page != 0xFF07 || d.usage != 0x0222 {
                return Err("usage_page_or_usage");
            }
            Ok("mchose_mhub_ff07")
        }
    }
}

// ---------------------------------------------------------------------------
// Protocol A: 55 65 01
// ---------------------------------------------------------------------------

pub fn build_mchose_proto_a_request(out_len: usize) -> Vec<u8> {
    let mut frame = vec![0u8; out_len.max(MCHOSE_REPORT_LEN)];
    frame[0] = 0x55;
    frame[1] = 0x65;
    frame[2] = 0x01;
    frame
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MchoseBatteryReply {
    Battery { level: u8, charging: bool },
    Asleep,
    Ignore,
}

/// Parses a Protocol A (`55 65`) reply. Status `0x00` is accepted as external power/charging
/// ONLY on V9 Pro (`0D8C:0343` & `291D:385D`), and rejected on `3837:*` PIDs.
pub fn parse_mchose_proto_a_reply(raw: &[u8], allow_status_zero: bool) -> MchoseBatteryReply {
    if raw.len() < 2 || raw[0] != 0x55 {
        return MchoseBatteryReply::Ignore;
    }
    if raw[1] == 0x0A {
        return MchoseBatteryReply::Asleep;
    }
    if raw.len() < 4 || raw[1] != 0x65 {
        return MchoseBatteryReply::Ignore;
    }
    if raw[3] == 0x1A {
        return MchoseBatteryReply::Asleep;
    }
    let level = raw[2];
    if level > 100 {
        return MchoseBatteryReply::Ignore;
    }
    let charging = match raw[3] {
        0x02 => false,
        0x03 | 0x04 => true,
        0x00 if allow_status_zero => true,
        _ => return MchoseBatteryReply::Ignore,
    };
    MchoseBatteryReply::Battery { level, charging }
}

// ---------------------------------------------------------------------------
// Protocol B: M HUB 55 AA 01 with XOR checksum
// ---------------------------------------------------------------------------

pub fn build_mchose_proto_b_request(out_len: usize) -> Vec<u8> {
    let mut frame = vec![0u8; out_len.max(MCHOSE_REPORT_LEN)];
    frame[..9].copy_from_slice(&[0x55, 0xAA, 0x01, 0x00, 0x01, 0x00, 0x01, 0x0B, 0x00]);
    frame
}

/// Parses a Protocol B (`55 AA 01`) framed reply (`01/0B` response or `04/22` notification)
/// with XOR checksum validation.
pub fn parse_mchose_proto_b_reply(raw: &[u8]) -> MchoseBatteryReply {
    if raw.len() < 11 || raw[0] != 0x55 {
        return MchoseBatteryReply::Ignore;
    }
    let f = &raw[1..];
    if f[0] != 0xAA || f[1] != 0x01 || f[4] != 0x00 {
        return MchoseBatteryReply::Ignore;
    }
    let msg_ok = (f[5] == 0x01 && f[6] == 0x0B) || (f[5] == 0x04 && f[6] == 0x22);
    if !msg_ok {
        return MchoseBatteryReply::Ignore;
    }
    let len = usize::from(f[3]);
    if len < 3 || 6 + len >= f.len() {
        return MchoseBatteryReply::Ignore;
    }
    let expected_ck = match f[2] {
        0x01 => f[2..6 + len].iter().fold(0u8, |acc, &b| acc ^ b),
        0x00 => 0x00,
        _ => return MchoseBatteryReply::Ignore,
    };
    if f[6 + len] != expected_ck {
        return MchoseBatteryReply::Ignore;
    }
    if f[7] == 0x00 {
        return MchoseBatteryReply::Asleep;
    }
    let packed = f[8];
    let level = packed & 0x7F;
    if level > 100 {
        return MchoseBatteryReply::Ignore;
    }
    let charging = (packed & 0x80) != 0;
    MchoseBatteryReply::Battery { level, charging }
}

// ---------------------------------------------------------------------------
// Live probing
// ---------------------------------------------------------------------------

fn drain_input_reports(session: &HidSession, buf_len: usize) {
    let mut scratch = vec![0u8; buf_len];
    for _ in 0..4 {
        if session.read_report(&mut scratch, 20).is_none() {
            break;
        }
    }
}

fn logical_id(d: &HidDevice, profile: MchoseAudioProfile) -> String {
    if profile.paired_dedup {
        let serial = d.serial.trim();
        if !serial.is_empty() {
            return build_device_id(
                "mchose",
                profile.logical_vid,
                profile.logical_pid,
                serial,
                "",
            );
        }
        return format!(
            "mchose:{:04X}:{:04X}:paired",
            profile.logical_vid, profile.logical_pid
        );
    }
    d.id("mchose")
}

fn query_mchose(
    d: &HidDevice,
    profile: MchoseAudioProfile,
    budget: &Budget,
    cancel: &AtomicBool,
) -> MchoseBatteryReply {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return MchoseBatteryReply::Ignore;
    }
    let Some(session) = HidSession::open(&d.path, false) else {
        return MchoseBatteryReply::Ignore;
    };
    let in_len = usize::from(d.input_len).max(MCHOSE_REPORT_LEN);
    let out_len = usize::from(d.output_len).max(MCHOSE_REPORT_LEN);
    drain_input_reports(&session, in_len);

    let (req, allow_zero, is_proto_b) = match profile.protocol {
        MchoseAudioProtocol::ProtoAV9ProWired | MchoseAudioProtocol::ProtoAV9ProRx => {
            (build_mchose_proto_a_request(out_len), true, false)
        }
        MchoseAudioProtocol::ProtoA3837WithFf82Fallback
        | MchoseAudioProtocol::ProtoA3837Ff90Only => {
            (build_mchose_proto_a_request(out_len), false, false)
        }
        MchoseAudioProtocol::ProtoBMhubXor => (build_mchose_proto_b_request(out_len), false, true),
    };
    let mut resp = vec![0u8; in_len];
    let wait_ms = budget.remaining_ms().min(450);
    if wait_ms < 40 {
        return MchoseBatteryReply::Ignore;
    }
    let parse = |pkt: &[u8]| {
        if is_proto_b {
            parse_mchose_proto_b_reply(pkt)
        } else {
            parse_mchose_proto_a_reply(pkt, allow_zero)
        }
    };
    let Some(n) = session.transact_bounded(
        &req,
        &mut resp,
        wait_ms,
        24,
        |pkt| !matches!(parse(pkt), MchoseBatteryReply::Ignore),
        cancel,
    ) else {
        return MchoseBatteryReply::Ignore;
    };
    parse(&resp[..n])
}

/// Probes connected MCHOSE wireless headsets. Zero I/O when absent, when `policy.listen_only`
/// is set, or when `"mchose"` is disabled. Polls `0D8C:0343` wired USB before `291D:385D` rx.
pub fn probe_mchose_audio_with_emit(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    if policy.listen_only
        || budget.expired(cancel)
        || policy.is_vid_disabled(MCHOSE_AUDIO_VID, "MCHOSE")
    {
        return;
    }

    let mut candidates: Vec<(&HidDevice, MchoseAudioProfile)> = devices
        .iter()
        .filter_map(|d| {
            let profile = mchose_audio_profile(d.vid, d.pid)?;
            mchose_audio_collection_match(d).ok()?;
            Some((d, profile))
        })
        .collect();
    if candidates.is_empty() {
        return;
    }
    // Wired V9 Pro (0D8C:0343) before dongle (291D:385D); FF90 before FF82 fallback.
    candidates.sort_by_key(|(d, p)| {
        let link_rank = match p.protocol {
            MchoseAudioProtocol::ProtoAV9ProWired => 0u8,
            _ => 1u8,
        };
        let page_rank = if d.usage_page == 0xFF90 { 0u8 } else { 1u8 };
        (link_rank, page_rank)
    });

    let mut resolved: HashSet<String> = HashSet::new();
    for (d, profile) in candidates {
        if budget.expired(cancel) {
            break;
        }
        let id = logical_id(d, profile);
        if resolved.contains(&id) {
            continue;
        }
        match query_mchose(d, profile, budget, cancel) {
            MchoseBatteryReply::Battery { level, charging } => {
                resolved.insert(id.clone());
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
                    charging,
                    BatterySource::StandardHid,
                    WirelessDeviceKind::Headphones,
                    None,
                ));
            }
            MchoseBatteryReply::Asleep => {
                // If wired 0D8C:0343 returns 0x1A asleep, fall through to 291D:385D dongle.
                if profile.protocol != MchoseAudioProtocol::ProtoAV9ProWired {
                    resolved.insert(id);
                }
            }
            MchoseBatteryReply::Ignore => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hid(vid: u16, pid: u16, page: u16, usage: u16, product: &str) -> HidDevice {
        HidDevice {
            path: format!(r"\\?\HID#VID_{vid:04X}&PID_{pid:04X}&MI_00#1"),
            vid,
            pid,
            usage_page: page,
            usage,
            input_len: 64,
            output_len: 64,
            feature_len: 0,
            product: product.to_owned(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn mchose_cmedia_product_guard_and_collections() {
        // 0D8C:0343 requires exact "MCHOSE V9 PRO HEADSET" and FF90:0001 only
        assert_eq!(
            mchose_audio_collection_match(&hid(
                MCHOSE_CMEDIA_VID,
                MCHOSE_V9_PRO_WIRED_PID,
                0xFF90,
                0x0001,
                "MCHOSE V9 PRO HEADSET"
            )),
            Ok("mchose_v9pro_wired_ff90")
        );
        assert_eq!(
            mchose_audio_collection_match(&hid(
                MCHOSE_CMEDIA_VID,
                MCHOSE_V9_PRO_WIRED_PID,
                0xFF90,
                0x0001,
                "Generic C-Media USB Audio"
            )),
            Err("product_string")
        );
        assert_eq!(
            mchose_audio_collection_match(&hid(
                MCHOSE_CMEDIA_VID,
                MCHOSE_V9_PRO_WIRED_PID,
                0xFF82,
                0x0001,
                "MCHOSE V9 PRO HEADSET"
            )),
            Err("usage_page_or_usage")
        );

        // 3837:6009 allows FF90 and FF82; 3837:6045 requires FF90 only; dock 3837:6008 excluded
        assert!(mchose_audio_collection_match(&hid(0x3837, 0x6009, 0xFF82, 0x0001, "")).is_ok());
        assert_eq!(
            mchose_audio_collection_match(&hid(0x3837, 0x6045, 0xFF82, 0x0001, "")),
            Err("usage_page_or_usage")
        );
        assert_eq!(
            mchose_audio_collection_match(&hid(0x3837, 0x6008, 0xFF90, 0x0001, "")),
            Err("pid")
        );
        assert_eq!(
            mchose_audio_collection_match(&hid(0x3837, 0x6011, 0xFF07, 0x0222, "")),
            Ok("mchose_mhub_ff07")
        );
    }

    #[test]
    fn mchose_proto_a_and_proto_b_vectors() {
        // Protocol A vectors
        let req_a = build_mchose_proto_a_request(64);
        assert_eq!(&req_a[..3], &[0x55, 0x65, 0x01]);
        assert_eq!(
            parse_mchose_proto_a_reply(&[0x55, 0x65, 0x4C, 0x02], false),
            MchoseBatteryReply::Battery {
                level: 76,
                charging: false
            }
        );
        assert_eq!(
            parse_mchose_proto_a_reply(&[0x55, 0x65, 0x3C, 0x03], false),
            MchoseBatteryReply::Battery {
                level: 60,
                charging: true
            }
        );
        assert_eq!(
            parse_mchose_proto_a_reply(&[0x55, 0x65, 0x00, 0x1A], false),
            MchoseBatteryReply::Asleep
        );
        assert_eq!(
            parse_mchose_proto_a_reply(&[0x55, 0x0A, 0x00, 0x00], false),
            MchoseBatteryReply::Asleep
        );
        // Status 0x00 allowed on V9 Pro only, rejected on 3837:*
        assert_eq!(
            parse_mchose_proto_a_reply(&[0x55, 0x65, 0x50, 0x00], true),
            MchoseBatteryReply::Battery {
                level: 80,
                charging: true
            }
        );
        assert_eq!(
            parse_mchose_proto_a_reply(&[0x55, 0x65, 0x50, 0x00], false),
            MchoseBatteryReply::Ignore
        );

        // Protocol B vectors (XOR checksum)
        let req_b = build_mchose_proto_b_request(64);
        assert_eq!(
            &req_b[..9],
            &[0x55, 0xAA, 0x01, 0x00, 0x01, 0x00, 0x01, 0x0B, 0x00]
        );
        let mut r1 = [0u8; 64];
        r1[..11].copy_from_slice(&[
            0x55, 0xAA, 0x01, 0x01, 0x03, 0x00, 0x01, 0x0B, 0x01, 0x1E, 0x17,
        ]);
        assert_eq!(
            parse_mchose_proto_b_reply(&r1),
            MchoseBatteryReply::Battery {
                level: 30,
                charging: false
            }
        );
        let mut r2 = [0u8; 64];
        r2[..12].copy_from_slice(&[
            0x55, 0xAA, 0x01, 0x01, 0x04, 0x00, 0x01, 0x0B, 0x01, 0xB7, 0x00, 0xB9,
        ]);
        assert_eq!(
            parse_mchose_proto_b_reply(&r2),
            MchoseBatteryReply::Battery {
                level: 55,
                charging: true
            }
        );
        let mut r3 = [0u8; 64];
        r3[..12].copy_from_slice(&[
            0x55, 0xAA, 0x01, 0x00, 0x04, 0x00, 0x01, 0x0B, 0x00, 0x00, 0x00, 0x00,
        ]);
        assert_eq!(parse_mchose_proto_b_reply(&r3), MchoseBatteryReply::Asleep);
        // Corrupted XOR checksum rejected
        let mut bad = r1;
        bad[10] ^= 0x01;
        assert_eq!(parse_mchose_proto_b_reply(&bad), MchoseBatteryReply::Ignore);
    }
}
