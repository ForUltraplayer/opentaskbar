//! Logitech ASTRO wireless headset battery readers:
//! - ASTRO A50 Gen 5 (`046D:0B1C`) & A50 X (`046D:0B0B`) on `0xFF32:0x0074` interface 8
//! - ASTRO A50 Gen 4 (`9886:002A/002C/002D`), A50 Gen 3 (`9886:0014/0015/0018/001D/0026`),
//!   and A20 (`9886:0037/0038/0039/0043/0044/0045`) on `0xFF32`/`0xFF31:0x0074`

use crate::wireless_battery::vendors::*;

pub const ASTRO_VID: u16 = 0x9886;

const ASTRO_USAGE_PAGE_PRIMARY: u16 = 0xFF32;
const ASTRO_USAGE_PAGE_FALLBACK: u16 = 0xFF31;
const ASTRO_USAGE: u16 = 0x0074;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AstroProtocol {
    Gen5,
    LegacyBase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AstroProfile {
    pub vid: u16,
    pub pid: u16,
    pub protocol: AstroProtocol,
    pub required_interface: Option<u8>,
    pub preferred_interface: Option<u8>,
    pub default_name: &'static str,
}

pub const ASTRO_PROFILES: &[AstroProfile] = &[
    AstroProfile {
        vid: LOGITECH_VID,
        pid: 0x0B0B,
        protocol: AstroProtocol::Gen5,
        required_interface: Some(8),
        preferred_interface: Some(8),
        default_name: "Logitech ASTRO A50 X",
    },
    AstroProfile {
        vid: LOGITECH_VID,
        pid: 0x0B1C,
        protocol: AstroProtocol::Gen5,
        required_interface: Some(8),
        preferred_interface: Some(8),
        default_name: "Logitech ASTRO A50 Gen 5",
    },
    // ASTRO A50 Gen 4
    AstroProfile {
        vid: ASTRO_VID,
        pid: 0x002A,
        protocol: AstroProtocol::LegacyBase,
        required_interface: None,
        preferred_interface: None,
        default_name: "ASTRO A50 Gen 4",
    },
    AstroProfile {
        vid: ASTRO_VID,
        pid: 0x002C,
        protocol: AstroProtocol::LegacyBase,
        required_interface: None,
        preferred_interface: Some(6),
        default_name: "ASTRO A50 Gen 4",
    },
    AstroProfile {
        vid: ASTRO_VID,
        pid: 0x002D,
        protocol: AstroProtocol::LegacyBase,
        required_interface: None,
        preferred_interface: None,
        default_name: "ASTRO A50 Gen 4",
    },
    // ASTRO A50 Gen 3
    AstroProfile {
        vid: ASTRO_VID,
        pid: 0x0014,
        protocol: AstroProtocol::LegacyBase,
        required_interface: None,
        preferred_interface: None,
        default_name: "ASTRO A50 Gen 3",
    },
    AstroProfile {
        vid: ASTRO_VID,
        pid: 0x0015,
        protocol: AstroProtocol::LegacyBase,
        required_interface: None,
        preferred_interface: None,
        default_name: "ASTRO A50 Gen 3",
    },
    AstroProfile {
        vid: ASTRO_VID,
        pid: 0x0018,
        protocol: AstroProtocol::LegacyBase,
        required_interface: None,
        preferred_interface: None,
        default_name: "ASTRO A50 Gen 3",
    },
    AstroProfile {
        vid: ASTRO_VID,
        pid: 0x001D,
        protocol: AstroProtocol::LegacyBase,
        required_interface: None,
        preferred_interface: None,
        default_name: "ASTRO A50 Gen 3",
    },
    AstroProfile {
        vid: ASTRO_VID,
        pid: 0x0026,
        protocol: AstroProtocol::LegacyBase,
        required_interface: None,
        preferred_interface: None,
        default_name: "ASTRO A50 Gen 3",
    },
    // ASTRO A20 Wireless
    AstroProfile {
        vid: ASTRO_VID,
        pid: 0x0037,
        protocol: AstroProtocol::LegacyBase,
        required_interface: None,
        preferred_interface: None,
        default_name: "ASTRO A20 Wireless",
    },
    AstroProfile {
        vid: ASTRO_VID,
        pid: 0x0038,
        protocol: AstroProtocol::LegacyBase,
        required_interface: None,
        preferred_interface: None,
        default_name: "ASTRO A20 Wireless",
    },
    AstroProfile {
        vid: ASTRO_VID,
        pid: 0x0039,
        protocol: AstroProtocol::LegacyBase,
        required_interface: None,
        preferred_interface: None,
        default_name: "ASTRO A20 Wireless",
    },
    AstroProfile {
        vid: ASTRO_VID,
        pid: 0x0043,
        protocol: AstroProtocol::LegacyBase,
        required_interface: None,
        preferred_interface: None,
        default_name: "ASTRO A20 Wireless",
    },
    AstroProfile {
        vid: ASTRO_VID,
        pid: 0x0044,
        protocol: AstroProtocol::LegacyBase,
        required_interface: None,
        preferred_interface: None,
        default_name: "ASTRO A20 Wireless",
    },
    AstroProfile {
        vid: ASTRO_VID,
        pid: 0x0045,
        protocol: AstroProtocol::LegacyBase,
        required_interface: None,
        preferred_interface: None,
        default_name: "ASTRO A20 Wireless",
    },
];

pub fn astro_profile(vid: u16, pid: u16) -> Option<AstroProfile> {
    ASTRO_PROFILES
        .iter()
        .copied()
        .find(|p| p.vid == vid && p.pid == pid)
}

pub fn astro_collection_match(d: &HidDevice) -> Result<AstroProfile, &'static str> {
    let Some(profile) = astro_profile(d.vid, d.pid) else {
        return Err("pid");
    };
    if let Some(req_mi) = profile.required_interface
        && hid_interface_number(&d.path).is_some_and(|mi| mi != req_mi)
    {
        return Err("interface");
    }
    let page_ok = match profile.protocol {
        AstroProtocol::Gen5 => d.usage_page == ASTRO_USAGE_PAGE_PRIMARY && d.usage == ASTRO_USAGE,
        AstroProtocol::LegacyBase => {
            matches!(
                d.usage_page,
                ASTRO_USAGE_PAGE_PRIMARY | ASTRO_USAGE_PAGE_FALLBACK
            ) && d.usage == ASTRO_USAGE
        }
    };
    if !page_ok {
        return Err("usage_page_or_usage");
    }
    if d.input_len != 64 || d.output_len != 64 {
        return Err("report_length");
    }
    Ok(profile)
}

pub fn build_astro_gen5_request() -> [u8; 64] {
    let mut frame = [0u8; 64];
    frame[..6].copy_from_slice(&[0x02, 0x0C, 0x03, 0x00, 0x06, 0x0C]);
    frame
}

pub fn parse_astro_gen5_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 9
        || raw[0] != 0x02
        || raw[1] != 0x0C
        || raw[2] < 6
        || usize::from(raw[2]) + 3 > raw.len()
        || raw[3] != 0x00
        || raw[4] != 0x06
        || !matches!(raw[5], 0x00 | 0x0C)
        || raw[6] > 100
    {
        return None;
    }
    Some((raw[6], raw[8] != 0))
}

pub fn build_astro_legacy_link_request() -> [u8; 64] {
    let mut frame = [0u8; 64];
    frame[0] = 0x02;
    frame[1] = 0x54;
    frame
}

pub fn build_astro_legacy_battery_request() -> [u8; 64] {
    let mut frame = [0u8; 64];
    frame[0] = 0x02;
    frame[1] = 0x7C;
    frame
}

pub fn build_astro_gen3_fallback_request() -> [u8; 64] {
    let mut frame = [0u8; 64];
    frame[..4].copy_from_slice(&[0x02, 0x72, 0x01, 0x01]);
    frame
}

/// Decodes `0x54` headset link reply: `Some(true)` = linked, `Some(false)` = off/unlinked.
pub fn parse_astro_legacy_link_reply(raw: &[u8]) -> Option<bool> {
    if raw.len() < 4 || raw[0] != 0x02 || raw[1] != 0x02 {
        return None;
    }
    Some((raw[3] & 0x02) != 0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AstroLegacyBatteryReply {
    Level(u8, bool),
    Error,
    Invalid,
}

/// Decodes `0x7C` primary battery reply (Gen 4 / A20).
pub fn parse_astro_legacy_battery_reply(raw: &[u8]) -> AstroLegacyBatteryReply {
    if raw.len() < 4 || raw[0] != 0x02 {
        return AstroLegacyBatteryReply::Invalid;
    }
    if raw[1] == 0x01 {
        return AstroLegacyBatteryReply::Error;
    }
    if raw[1] != 0x02 {
        return AstroLegacyBatteryReply::Invalid;
    }
    let pct = raw[3] & 0x7F;
    if pct > 100 {
        return AstroLegacyBatteryReply::Invalid;
    }
    AstroLegacyBatteryReply::Level(pct, (raw[3] & 0x80) != 0)
}

/// Decodes `0x72 01 01` Gen 3 fallback battery reply.
pub fn parse_astro_gen3_fallback_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 19
        || raw[0] != 0x02
        || raw[1] != 0x02
        || (raw[2] & 0x3F) < 16
        || raw[15] != 0x02
        || raw[16] != 0x04
    {
        return None;
    }
    let pct = raw[17] & 0x7F;
    if pct > 100 {
        return None;
    }
    Some((pct, (raw[17] & 0x80) != 0))
}

fn astro_flush(session: &HidSession) {
    let mut scratch = [0u8; 64];
    for _ in 0..8 {
        if session.read_report(&mut scratch, 1).is_none() {
            break;
        }
    }
}

fn astro_legacy_exchange(
    session: &HidSession,
    req: &[u8; 64],
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<[u8; 64]> {
    if budget.expired(cancel) || budget.remaining_ms() < 50 {
        return None;
    }
    astro_flush(session);
    let mut resp = [0u8; 64];
    let wait_ms = budget.remaining_ms().min(500);
    let n = session.transact_bounded(
        req,
        &mut resp,
        wait_ms,
        8,
        |pkt| pkt.len() >= 4 && pkt[0] == 0x02,
        cancel,
    )?;
    if n < 4 {
        return None;
    }
    Some(resp)
}

pub(crate) fn probe_astro(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    emit: &dyn Fn(WirelessReading),
) {
    let mut candidates: Vec<(&HidDevice, AstroProfile)> = devices
        .iter()
        .filter_map(|d| Some((d, astro_collection_match(d).ok()?)))
        .collect();
    candidates.sort_by_key(|(d, p)| {
        let page_rank = u8::from(d.usage_page != ASTRO_USAGE_PAGE_PRIMARY);
        let iface_rank = match (p.preferred_interface, hid_interface_number(&d.path)) {
            (Some(pref), Some(actual)) if actual == pref => 0u8,
            (Some(_), Some(_)) => 1,
            _ => 0,
        };
        (p.vid, p.pid, page_rank, iface_rank)
    });

    let mut seen = HashSet::new();
    for (d, profile) in candidates {
        if budget.expired(cancel) || budget.remaining_ms() < 80 {
            break;
        }
        let id = d.id("logitech");
        if seen.contains(&id) {
            continue;
        }
        let Some(session) = HidSession::open(&d.path, false) else {
            continue;
        };
        let reading = match profile.protocol {
            AstroProtocol::Gen5 => {
                astro_flush(&session);
                let req = build_astro_gen5_request();
                let mut resp = [0u8; 64];
                let wait_ms = budget.remaining_ms().min(900);
                session
                    .transact_bounded(
                        &req,
                        &mut resp,
                        wait_ms,
                        16,
                        |pkt| parse_astro_gen5_reply(pkt).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_astro_gen5_reply(&resp[..n]))
            }
            AstroProtocol::LegacyBase => {
                // Step 1: mandatory live wireless link check.
                let link_req = build_astro_legacy_link_request();
                let Some(link_rep) = astro_legacy_exchange(&session, &link_req, budget, cancel)
                else {
                    continue;
                };
                match parse_astro_legacy_link_reply(&link_rep) {
                    Some(true) => {}
                    Some(false) => {
                        seen.insert(id);
                        continue;
                    }
                    None => continue,
                }
                // Step 2: Gen 4 / A20 battery query; Step 3: Gen 3 fallback on error.
                let bat_req = build_astro_legacy_battery_request();
                let primary = astro_legacy_exchange(&session, &bat_req, budget, cancel)
                    .map(|rep| parse_astro_legacy_battery_reply(&rep));
                if let Some(AstroLegacyBatteryReply::Level(pct, chg)) = primary {
                    Some((pct, chg))
                } else {
                    let gen3_req = build_astro_gen3_fallback_request();
                    astro_legacy_exchange(&session, &gen3_req, budget, cancel)
                        .and_then(|rep| parse_astro_gen3_fallback_reply(&rep))
                }
            }
        };
        if let Some((level, charging)) = reading {
            seen.insert(id.clone());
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
                BatterySource::LogitechHidPlusPlus,
                WirelessDeviceKind::Headphones,
                None,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn astro_collections_and_computed_vectors() {
        assert_eq!(ASTRO_PROFILES.len(), 16);

        let mut g5 = HidDevice {
            path: r"\\?\hid#vid_046d&pid_0b1c&mi_08#1".to_owned(),
            vid: LOGITECH_VID,
            pid: 0x0B1C,
            usage_page: 0xFF32,
            usage: 0x0074,
            input_len: 64,
            output_len: 64,
            feature_len: 0,
            product: String::new(),
            serial: String::new(),
            container: "A50G5".to_owned(),
            battery_caps: Vec::new(),
        };
        assert!(astro_collection_match(&g5).is_ok());
        g5.usage_page = 0xFF31;
        assert_eq!(astro_collection_match(&g5), Err("usage_page_or_usage"));
        g5.usage_page = 0xFF32;
        g5.path = r"\\?\hid#vid_046d&pid_0b1c&mi_03#1".to_owned();
        assert_eq!(astro_collection_match(&g5), Err("interface"));

        // Legacy 9886:* accepts both FF32 and FF31 with usage 0x0074.
        let mut g4 = g5;
        g4.vid = ASTRO_VID;
        g4.pid = 0x002C;
        g4.path = r"\\?\hid#vid_9886&pid_002c&mi_06#1".to_owned();
        assert!(astro_collection_match(&g4).is_ok());
        g4.usage_page = 0xFF31;
        assert!(astro_collection_match(&g4).is_ok());
        g4.usage = 0x0001;
        assert_eq!(astro_collection_match(&g4), Err("usage_page_or_usage"));

        // Vector 1: A50 Gen 5 / A50 X (78% charging, 42% discharging).
        let req5 = build_astro_gen5_request();
        assert_eq!(&req5[..6], &[0x02, 0x0C, 0x03, 0x00, 0x06, 0x0C]);
        assert_eq!(parse_astro_gen5_reply(&req5), None);
        let mut rep5 = [0u8; 64];
        rep5[..9].copy_from_slice(&[0x02, 0x0C, 0x06, 0x00, 0x06, 0x00, 0x4E, 0x00, 0x01]);
        assert_eq!(parse_astro_gen5_reply(&rep5), Some((78, true)));
        rep5[..9].copy_from_slice(&[0x02, 0x0C, 0x06, 0x00, 0x06, 0x0C, 0x2A, 0x00, 0x00]);
        assert_eq!(parse_astro_gen5_reply(&rep5), Some((42, false)));
        // Unrelated mixer event (r[4] != 0x06) and >100% rejected.
        rep5[4] = 0x05;
        assert_eq!(parse_astro_gen5_reply(&rep5), None);
        rep5[4] = 0x06;
        rep5[6] = 101;
        assert_eq!(parse_astro_gen5_reply(&rep5), None);

        // Vector 2: A50 Gen 4 (9886:002C) link check + 0x7C battery (82% charging).
        let link_req = build_astro_legacy_link_request();
        assert_eq!(&link_req[..3], &[0x02, 0x54, 0x00]);
        let mut link_rep = [0u8; 64];
        link_rep[..4].copy_from_slice(&[0x02, 0x02, 0x01, 0x02]);
        assert_eq!(parse_astro_legacy_link_reply(&link_rep), Some(true));
        link_rep[3] = 0x01; // docked only, wireless bit 1 clear -> offline
        assert_eq!(parse_astro_legacy_link_reply(&link_rep), Some(false));

        let bat_req = build_astro_legacy_battery_request();
        assert_eq!(&bat_req[..3], &[0x02, 0x7C, 0x00]);
        let mut bat_rep = [0u8; 64];
        bat_rep[..4].copy_from_slice(&[0x02, 0x02, 0x01, 0xD2]);
        assert_eq!(
            parse_astro_legacy_battery_reply(&bat_rep),
            AstroLegacyBatteryReply::Level(82, true)
        );
        bat_rep[1] = 0x01;
        assert_eq!(
            parse_astro_legacy_battery_reply(&bat_rep),
            AstroLegacyBatteryReply::Error
        );

        // Vector 3: A50 Gen 3 (9886:0015) fallback 0x72 01 01 -> 65% discharging.
        let g3_req = build_astro_gen3_fallback_request();
        assert_eq!(&g3_req[..4], &[0x02, 0x72, 0x01, 0x01]);
        let mut g3_rep = [0u8; 64];
        g3_rep[..4].copy_from_slice(&[0x02, 0x02, 0x10, 0x00]);
        g3_rep[15..18].copy_from_slice(&[0x02, 0x04, 0x41]);
        assert_eq!(parse_astro_gen3_fallback_reply(&g3_rep), Some((65, false)));
        g3_rep[17] = 0xE4; // 0x64 = 100% + charging bit
        assert_eq!(parse_astro_gen3_fallback_reply(&g3_rep), Some((100, true)));
        g3_rep[17] = 0x65; // 101% -> invalid
        assert_eq!(parse_astro_gen3_fallback_reply(&g3_rep), None);
    }
}
