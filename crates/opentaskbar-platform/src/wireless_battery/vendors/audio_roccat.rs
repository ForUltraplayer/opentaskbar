//! ROCCAT Syn Max Air (`1E7D:3A3F`) wireless headset battery reader.
//!
//! Uses unnumbered Report `0x00` (`00 8A 07 06 01`) on interface 0 `0xFF00:0x0001` and
//! converts discharging cell voltage via a 20-point piecewise-linear curve. While charging,
//! terminal voltage is not fed through the discharge curve (reports `100%` at `>= 4180 mV`,
//! otherwise charging with unknown percentage).
//!
//! `1E7D:3A37` (`ROCCAT Elo 7.1 Air`) is deferred and never opened or probed.

use crate::wireless_battery::vendors::*;

pub const ROCCAT_VID: u16 = 0x1E7D;
pub const ROCCAT_SYN_MAX_AIR_PID: u16 = 0x3A3F;
pub const ROCCAT_DEFERRED_ELO_71_PID: u16 = 0x3A37;

const ROCCAT_USAGE_PAGE: u16 = 0xFF00;
const ROCCAT_USAGE: u16 = 0x0001;

const ROCCAT_SYN_MAX_CURVE: &[(u16, u8)] = &[
    (4080, 100),
    (4040, 97),
    (4000, 92),
    (3960, 86),
    (3920, 78),
    (3900, 74),
    (3880, 70),
    (3840, 66),
    (3820, 63),
    (3800, 60),
    (3780, 53),
    (3760, 45),
    (3740, 34),
    (3720, 26),
    (3700, 20),
    (3680, 15),
    (3660, 11),
    (3640, 7),
    (3600, 3),
    (3500, 0),
];

pub fn is_roccat_audio_pid(vid: u16, pid: u16) -> bool {
    vid == ROCCAT_VID && pid == ROCCAT_SYN_MAX_AIR_PID
}

/// Exact collection gate shared between runtime probing and `--dump-wireless-hid`.
pub fn roccat_audio_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    if d.vid == ROCCAT_VID && d.pid == ROCCAT_DEFERRED_ELO_71_PID {
        return Err("deferred_pid");
    }
    if !is_roccat_audio_pid(d.vid, d.pid) {
        return Err("pid");
    }
    if hid_interface_number(&d.path).is_some_and(|mi| mi != 0) {
        return Err("interface");
    }
    if d.usage_page != ROCCAT_USAGE_PAGE || d.usage != ROCCAT_USAGE {
        return Err("usage_page_or_usage");
    }
    if d.input_len < 64 || d.output_len < 64 {
        return Err("report_length");
    }
    Ok("roccat_syn_max_ff00")
}

/// Builds the 65-byte (or declared output length) unnumbered Syn Max Air status query.
pub fn build_roccat_syn_max_request(out_len: usize) -> Vec<u8> {
    let mut frame = vec![0u8; out_len.max(65)];
    frame[0] = 0x00;
    frame[1] = 0x8A;
    frame[2] = 0x07;
    frame[3] = 0x06;
    frame[4] = 0x01;
    frame
}

/// Converts Syn Max Air discharging millivolts via integer piecewise-linear interpolation.
pub fn roccat_syn_max_mv_to_percent(mv: u16) -> u8 {
    if mv >= ROCCAT_SYN_MAX_CURVE[0].0 {
        return 100;
    }
    let last = ROCCAT_SYN_MAX_CURVE[ROCCAT_SYN_MAX_CURVE.len() - 1];
    if mv <= last.0 {
        return last.1;
    }
    for pair in ROCCAT_SYN_MAX_CURVE.windows(2) {
        let (v1, p1) = pair[0];
        let (v2, p2) = pair[1];
        if mv >= v2 {
            let num = u32::from(mv - v2) * u32::from(p1 - p2);
            let den = u32::from(v1 - v2);
            return p2 + (num / den) as u8;
        }
    }
    0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoccatBatteryReply {
    pub level: Option<u8>,
    pub charging: bool,
    pub mv: u16,
}

/// Decodes a ROCCAT Syn Max Air input report (with or without leading `0x00` report ID).
/// Rejects unrelated event tags (`0xE0..=0xE6`) and invalid voltages (`mv < 3000`).
pub fn parse_roccat_syn_max_reply(raw: &[u8]) -> Option<RoccatBatteryReply> {
    let b = if raw.len() >= 2 && raw[0] == 0x00 && raw[1] == 0x8A {
        &raw[1..]
    } else {
        raw
    };
    if b.len() < 10 || b[0] != 0x8A || b[1] != 0x83 || b[2] != 0x06 {
        return None;
    }
    let mv = u16::from_le_bytes([b[6], b[7]]);
    if mv < 3000 {
        return None;
    }
    let charging = b.len() > 10 && b[10] == 0x01;
    let level = if charging {
        (mv >= 4180).then_some(100)
    } else {
        Some(roccat_syn_max_mv_to_percent(mv))
    };
    Some(RoccatBatteryReply {
        level,
        charging,
        mv,
    })
}

fn drain_input_reports(session: &HidSession, buf_len: usize) {
    let mut scratch = vec![0u8; buf_len];
    for _ in 0..4 {
        if session.read_report(&mut scratch, 20).is_none() {
            break;
        }
    }
}

/// Probes connected ROCCAT Syn Max Air receivers. Zero I/O when absent, when
/// `policy.listen_only` is set, or when `"roccat"` is disabled. Never opens `1E7D:3A37`.
pub fn probe_roccat_audio_with_emit(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    if policy.listen_only || budget.expired(cancel) || policy.is_vid_disabled(ROCCAT_VID, "ROCCAT")
    {
        return;
    }
    let mut seen: HashSet<String> = HashSet::new();
    for d in devices {
        if budget.expired(cancel) || budget.remaining_ms() < 80 {
            break;
        }
        if roccat_audio_collection_match(d).is_err() {
            continue;
        }
        let id = d.id("roccat");
        if seen.contains(&id) {
            continue;
        }
        let Some(session) = HidSession::open(&d.path, false) else {
            continue;
        };
        let in_len = usize::from(d.input_len).max(65);
        drain_input_reports(&session, in_len);
        let req = build_roccat_syn_max_request(usize::from(d.output_len));
        let mut resp = vec![0u8; in_len];
        let wait_ms = budget.remaining_ms().min(500);
        if wait_ms < 40 {
            break;
        }
        let Some(n) = session.transact_bounded(
            &req,
            &mut resp,
            wait_ms,
            24,
            |pkt| parse_roccat_syn_max_reply(pkt).is_some(),
            cancel,
        ) else {
            continue;
        };
        let Some(bat) = parse_roccat_syn_max_reply(&resp[..n]) else {
            continue;
        };
        seen.insert(id.clone());
        let name = if d.product.trim().is_empty() {
            "ROCCAT Syn Max Air".to_owned()
        } else {
            d.product.trim().to_owned()
        };
        let mut row = reading_with_meta(
            id,
            name,
            bat.level.map_or(-1.0, |v| percent_01(i32::from(v))),
            true,
            bat.charging,
            BatterySource::StandardHid,
            WirelessDeviceKind::Headphones,
            None,
        );
        if bat.level.is_none() {
            row.level_01 = -1.0;
        }
        emit(row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hid(pid: u16, page: u16, usage: u16, in_len: u16, out_len: u16, path: &str) -> HidDevice {
        HidDevice {
            path: path.to_owned(),
            vid: ROCCAT_VID,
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
    fn roccat_collections_and_elo_exclusion() {
        assert_eq!(
            roccat_audio_collection_match(&hid(
                ROCCAT_SYN_MAX_AIR_PID,
                0xFF00,
                0x0001,
                65,
                65,
                r"\\?\HID#VID_1E7D&PID_3A3F&MI_00#1"
            )),
            Ok("roccat_syn_max_ff00")
        );
        assert_eq!(
            roccat_audio_collection_match(&hid(
                ROCCAT_SYN_MAX_AIR_PID,
                0xFF00,
                0x0001,
                65,
                65,
                r"\\?\HID#VID_1E7D&PID_3A3F&MI_03#1"
            )),
            Err("interface")
        );
        assert_eq!(
            roccat_audio_collection_match(&hid(
                ROCCAT_DEFERRED_ELO_71_PID,
                0xFF00,
                0x0001,
                65,
                65,
                r"\\?\HID#VID_1E7D&PID_3A37&MI_00#1"
            )),
            Err("deferred_pid")
        );
    }

    #[test]
    fn roccat_syn_max_air_vectors_and_curve() {
        let req = build_roccat_syn_max_request(65);
        assert_eq!(req.len(), 65);
        assert_eq!(&req[..5], &[0x00, 0x8A, 0x07, 0x06, 0x01]);
        assert!(req[5..].iter().all(|&b| b == 0));

        // Vector 1: Discharging 3920 mV -> 78%
        let mut r1 = [0u8; 65];
        r1[..12].copy_from_slice(&[
            0x00, 0x8A, 0x83, 0x06, 0x02, 0x05, 0x00, 0x50, 0x0F, 0x50, 0x0F, 0x00,
        ]);
        assert_eq!(
            parse_roccat_syn_max_reply(&r1),
            Some(RoccatBatteryReply {
                level: Some(78),
                charging: false,
                mv: 3920,
            })
        );

        // Vector 2: Discharging midpoint 3750 mV -> 39%
        let mut r2 = [0u8; 65];
        r2[..12].copy_from_slice(&[
            0x00, 0x8A, 0x83, 0x06, 0x02, 0x02, 0x00, 0xA6, 0x0E, 0xA6, 0x0E, 0x00,
        ]);
        assert_eq!(
            parse_roccat_syn_max_reply(&r2),
            Some(RoccatBatteryReply {
                level: Some(39),
                charging: false,
                mv: 3750,
            })
        );

        // Vector 3: Charging on dock (3940 mV -> unknown %; 4180 mV -> Full 100%)
        let mut r3a = [0u8; 65];
        r3a[..12].copy_from_slice(&[
            0x00, 0x8A, 0x83, 0x06, 0x02, 0x06, 0x00, 0x64, 0x0F, 0x64, 0x0F, 0x01,
        ]);
        assert_eq!(
            parse_roccat_syn_max_reply(&r3a),
            Some(RoccatBatteryReply {
                level: None,
                charging: true,
                mv: 3940,
            })
        );
        let mut r3b = [0u8; 65];
        r3b[..12].copy_from_slice(&[
            0x00, 0x8A, 0x83, 0x06, 0x02, 0x06, 0x00, 0x54, 0x10, 0x54, 0x10, 0x01,
        ]);
        assert_eq!(
            parse_roccat_syn_max_reply(&r3b),
            Some(RoccatBatteryReply {
                level: Some(100),
                charging: true,
                mv: 4180,
            })
        );

        // Unsolicited 0xE2 event & invalid mv < 3000 rejected; curve bounds clamped
        let mut ev = r1;
        ev[1] = 0xE2;
        assert_eq!(parse_roccat_syn_max_reply(&ev), None);
        let mut low_mv = r1;
        low_mv[7..9].copy_from_slice(&2999u16.to_le_bytes());
        assert_eq!(parse_roccat_syn_max_reply(&low_mv), None);
        assert_eq!(roccat_syn_max_mv_to_percent(4200), 100);
        assert_eq!(roccat_syn_max_mv_to_percent(3500), 0);
        assert_eq!(roccat_syn_max_mv_to_percent(3200), 0);
    }
}
