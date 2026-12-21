//! Logitech G325 LIGHTSPEED (`046D:0B21`) and G321 LIGHTSPEED (`046D:0B39`) battery readers.

use crate::wireless_battery::vendors::*;

pub const LOGITECH_G325_PID: u16 = 0x0B21;
pub const LOGITECH_G321_PID: u16 = 0x0B39;

const G325_REQ_PREFIX: [u8; 11] = [
    0x50, 0x23, 0x0B, 0x00, 0x03, 0x1A, 0x00, 0x03, 0x00, 0x07, 0x0A,
];

pub fn g325_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    if d.vid != LOGITECH_VID || d.pid != LOGITECH_G325_PID {
        return Err("pid");
    }
    if d.usage_page != 0xFFA0 || d.usage != 0x0001 {
        return Err("usage_page_or_usage");
    }
    if d.output_len < 11 || d.input_len < 14 {
        return Err("report_length");
    }
    Ok("g325_ffa0+length")
}

pub fn g321_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    if d.vid != LOGITECH_VID || d.pid != LOGITECH_G321_PID {
        return Err("pid");
    }
    if hid_interface_number(&d.path).is_some_and(|mi| mi != 3) {
        return Err("interface");
    }
    if d.usage_page != 0xFF00 || d.usage != 0x0212 {
        return Err("usage_page_or_usage");
    }
    if d.feature_len < 3 || d.input_len <= 14 {
        return Err("report_length");
    }
    Ok("g321_mi03+ff00:0212")
}

pub fn build_g325_request(out_len: usize) -> Vec<u8> {
    let mut frame = vec![0u8; out_len.max(64)];
    frame[..G325_REQ_PREFIX.len()].copy_from_slice(&G325_REQ_PREFIX);
    frame
}

/// Decodes a G325 (`046D:0B21`) input report. Rejects echoed requests (`r[5] == 0x1A`),
/// ACKs (`r[2] == 0x03`), and `r[12] == 0` / `> 100`.
pub fn parse_g325_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 14
        || raw[..5] != [0x50, 0x23, 0x0B, 0x00, 0x03]
        || raw[5] != 0x10
        || raw[8..11] != [0x00, 0x07, 0x0A]
    {
        return None;
    }
    let pct = raw[12];
    if !(1..=100).contains(&pct) {
        return None;
    }
    let charging = raw[13] == 0x02;
    Some((pct, charging))
}

pub fn build_g321_feature_request(feat_len: usize) -> Vec<u8> {
    let len = if feat_len >= 3 { feat_len } else { 67 };
    let mut frame = vec![0u8; len];
    frame[..3].copy_from_slice(&[0x24, 0x2B, 0x00]);
    frame
}

/// Decodes a G321 (`046D:0B39`) Interrupt IN Report `0x27`. Charging state is not reported.
pub fn parse_g321_reply(raw: &[u8]) -> Option<u8> {
    if raw.len() < 15 || raw[..4] != [0x27, 0x2B, 0x00, 0x0B] || raw[14] > 100 {
        return None;
    }
    Some(raw[14])
}

fn flush_short(session: &HidSession, in_len: usize) {
    let mut scratch = vec![0u8; in_len];
    for _ in 0..8 {
        if session.read_report(&mut scratch, 1).is_none() {
            break;
        }
    }
}

pub(crate) fn probe_g325_g321(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    emit: &dyn Fn(WirelessReading),
) {
    // G325: prefer interface 3.
    let mut g325_cands: Vec<&HidDevice> = devices
        .iter()
        .filter(|d| g325_collection_match(d).is_ok())
        .collect();
    g325_cands.sort_by_key(|d| u8::from(hid_interface_number(&d.path) != Some(3)));

    let mut seen = HashSet::new();
    for d in g325_cands {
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
        let out_len = usize::from(d.output_len).max(64);
        let in_len = usize::from(d.input_len).max(64);
        flush_short(&session, in_len);
        let req = build_g325_request(out_len);
        let mut resp = vec![0u8; in_len];
        let wait_ms = budget.remaining_ms().min(900);
        let Some(n) = session.transact_bounded(
            &req,
            &mut resp,
            wait_ms,
            24,
            |pkt| parse_g325_reply(pkt).is_some(),
            cancel,
        ) else {
            continue;
        };
        let Some((level, charging)) = parse_g325_reply(&resp[..n]) else {
            continue;
        };
        seen.insert(id.clone());
        let name = if d.product.trim().is_empty() {
            "Logitech G325 LIGHTSPEED".to_owned()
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

    for d in devices.iter().filter(|d| g321_collection_match(d).is_ok()) {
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
        let in_len = usize::from(d.input_len).max(64);
        flush_short(&session, in_len);
        let req = build_g321_feature_request(usize::from(d.feature_len));
        if !session.set_feature(&req) {
            continue;
        }
        let mut resp = vec![0u8; in_len];
        let wait_ms = budget.remaining_ms().min(800);
        let Some(n) = read_until_valid(
            &mut resp,
            wait_ms,
            24,
            |buf, rem| session.read_report(buf, rem.min(50)),
            |pkt| parse_g321_reply(pkt).is_some(),
            cancel,
        ) else {
            continue;
        };
        let Some(level) = parse_g321_reply(&resp[..n]) else {
            continue;
        };
        seen.insert(id.clone());
        let name = if d.product.trim().is_empty() {
            "Logitech G321 LIGHTSPEED".to_owned()
        } else {
            d.product.trim().to_owned()
        };
        emit(reading_with_meta(
            id,
            name,
            percent_01(i32::from(level)),
            true,
            false,
            BatterySource::LogitechHidPlusPlus,
            WirelessDeviceKind::Headphones,
            None,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn g325_and_g321_collections_and_computed_vectors() {
        let g325 = HidDevice {
            path: r"\\?\hid#vid_046d&pid_0b21&mi_03#1".to_owned(),
            vid: LOGITECH_VID,
            pid: LOGITECH_G325_PID,
            usage_page: 0xFFA0,
            usage: 0x0001,
            input_len: 64,
            output_len: 64,
            feature_len: 0,
            product: String::new(),
            serial: String::new(),
            container: "G325".to_owned(),
            battery_caps: Vec::new(),
        };
        assert_eq!(g325_collection_match(&g325), Ok("g325_ffa0+length"));

        // Vector 1 & 2: G325 discharging (70%) and charging (85%).
        let req325 = build_g325_request(64);
        assert_eq!(
            &req325[..11],
            &[
                0x50, 0x23, 0x0B, 0x00, 0x03, 0x1A, 0x00, 0x03, 0x00, 0x07, 0x0A
            ]
        );
        // Echoed request (r[5] == 0x1A) rejected.
        assert_eq!(parse_g325_reply(&req325), None);

        let mut rep325 = [0u8; 64];
        rep325[..14].copy_from_slice(&[
            0x50, 0x23, 0x0B, 0x00, 0x03, 0x10, 0x00, 0x06, 0x00, 0x07, 0x0A, 0x46, 0x46, 0x00,
        ]);
        assert_eq!(parse_g325_reply(&rep325), Some((70, false)));

        rep325[11..14].copy_from_slice(&[0x54, 0x55, 0x02]);
        assert_eq!(parse_g325_reply(&rep325), Some((85, true)));

        // G325 rejects 0% and >100%.
        rep325[12] = 0;
        assert_eq!(parse_g325_reply(&rep325), None);
        rep325[12] = 101;
        assert_eq!(parse_g325_reply(&rep325), None);

        // G321 strict collection filter: MI_03 + FF00:0212 only (rejects FF0B:0101 and MI_02).
        let mut g321 = HidDevice {
            path: r"\\?\hid#vid_046d&pid_0b39&mi_03&col02#1".to_owned(),
            vid: LOGITECH_VID,
            pid: LOGITECH_G321_PID,
            usage_page: 0xFF00,
            usage: 0x0212,
            input_len: 61,
            output_len: 0,
            feature_len: 67,
            product: String::new(),
            serial: String::new(),
            container: "G321".to_owned(),
            battery_caps: Vec::new(),
        };
        assert_eq!(g321_collection_match(&g321), Ok("g321_mi03+ff00:0212"));
        g321.usage_page = 0xFF0B;
        g321.usage = 0x0101;
        assert_eq!(g321_collection_match(&g321), Err("usage_page_or_usage"));
        g321.usage_page = 0xFF00;
        g321.usage = 0x0212;
        g321.path = r"\\?\hid#vid_046d&pid_0b39&mi_02#1".to_owned();
        assert_eq!(g321_collection_match(&g321), Err("interface"));

        // Vector 3 & 4: G321 Feature 0x24 -> Input 0x27 64% and 100%, plus 0% boundary & >100% reject.
        let req321 = build_g321_feature_request(67);
        assert_eq!(req321.len(), 67);
        assert_eq!(&req321[..3], &[0x24, 0x2B, 0x00]);

        let mut rep321 = [0u8; 61];
        rep321[..15].copy_from_slice(&[
            0x27, 0x2B, 0x00, 0x0B, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x01, 0x02, 0x03, 0x00,
            0x40,
        ]);
        assert_eq!(parse_g321_reply(&rep321), Some(64));
        rep321[14] = 0x64;
        assert_eq!(parse_g321_reply(&rep321), Some(100));
        rep321[14] = 0x00;
        assert_eq!(parse_g321_reply(&rep321), Some(0));
        rep321[14] = 0x65;
        assert_eq!(parse_g321_reply(&rep321), None);
        assert_eq!(parse_g321_reply(&rep321[..14]), None);
    }
}
