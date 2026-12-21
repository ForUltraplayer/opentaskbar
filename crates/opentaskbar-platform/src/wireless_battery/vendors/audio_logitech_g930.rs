#![allow(clippy::undocumented_unsafe_blocks)]
//! Logitech G930 (`046D:0A1F`) pre-HID++ Feature Report `0xFF` battery reader.

use crate::wireless_battery::vendors::*;

pub const LOGITECH_G930_PID: u16 = 0x0A1F;

const G930_REQ_PREFIX: [u8; 11] = [
    0xFF, 0x09, 0x00, 0xFD, 0xF4, 0x10, 0x05, 0xB1, 0xBF, 0xA0, 0x04,
];

pub fn g930_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    if d.vid != LOGITECH_VID || d.pid != LOGITECH_G930_PID {
        return Err("pid");
    }
    if d.usage_page != 0xFF00 || d.usage != 0x0001 {
        return Err("usage_page_or_usage");
    }
    if d.feature_len < 64 {
        return Err("report_length");
    }
    Ok("g930_feat_ff+64")
}

pub fn build_g930_request(feat_len: usize) -> Vec<u8> {
    let mut frame = vec![0u8; feat_len.max(64)];
    frame[..G930_REQ_PREFIX.len()].copy_from_slice(&G930_REQ_PREFIX);
    frame
}

/// Decodes the 3rd `GetFeature(0xFF)` reply for Logitech G930 (`046D:0A1F`).
/// Rejects all-zero payloads as offline rather than fabricating `0%`, and linearly maps
/// raw `r[13]` from `44..=91` (`0x2C..=0x5B`) to `0..=100%`. No charging flag exists.
pub fn parse_g930_reply(raw: &[u8]) -> Option<u8> {
    if raw.len() < 14 || raw[0] != 0xFF {
        return None;
    }
    if raw[1..].iter().all(|&b| b == 0) {
        return None;
    }
    let val = i32::from(raw[13]);
    let pct = if val <= 44 {
        0
    } else if val >= 91 {
        100
    } else {
        ((val - 44) * 100) / 47
    };
    Some(pct as u8)
}

fn sleep_bounded(ms: u64, budget: &Budget, cancel: &AtomicBool) -> bool {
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

pub(crate) fn probe_g930(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    emit: &dyn Fn(WirelessReading),
) {
    let mut seen = HashSet::new();
    for d in devices.iter().filter(|d| g930_collection_match(d).is_ok()) {
        if budget.expired(cancel) || budget.remaining_ms() < 220 {
            break;
        }
        let id = d.id("logitech");
        if seen.contains(&id) {
            continue;
        }
        let Some(session) = HidSession::open(&d.path, true) else {
            continue;
        };
        let feat_len = usize::from(d.feature_len).max(64);
        let req = build_g930_request(feat_len);
        if !session.set_feature(&req) {
            continue;
        }
        let mut resp = vec![0u8; feat_len];
        let mut read_ok = true;
        for read_idx in 0..3u8 {
            resp.fill(0);
            resp[0] = 0xFF;
            if !session.get_feature(&mut resp) {
                read_ok = false;
                break;
            }
            if read_idx < 2 && !sleep_bounded(100, budget, cancel) {
                read_ok = false;
                break;
            }
        }
        if !read_ok {
            continue;
        }
        let Some(level) = parse_g930_reply(&resp) else {
            continue;
        };
        seen.insert(id.clone());
        let name = if d.product.trim().is_empty() {
            "Logitech G930".to_owned()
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
    fn g930_collection_request_and_vectors() {
        let mut d = HidDevice {
            path: r"\\?\hid#vid_046d&pid_0a1f&mi_03#1".to_owned(),
            vid: LOGITECH_VID,
            pid: LOGITECH_G930_PID,
            usage_page: 0xFF00,
            usage: 0x0001,
            input_len: 0,
            output_len: 0,
            feature_len: 64,
            product: String::new(),
            serial: String::new(),
            container: "G930".to_owned(),
            battery_caps: Vec::new(),
        };
        assert_eq!(g930_collection_match(&d), Ok("g930_feat_ff+64"));
        d.feature_len = 32;
        assert_eq!(g930_collection_match(&d), Err("report_length"));
        d.feature_len = 64;
        d.usage_page = 0xFF43;
        assert_eq!(g930_collection_match(&d), Err("usage_page_or_usage"));

        // Request vector.
        let req = build_g930_request(64);
        assert_eq!(req.len(), 64);
        assert_eq!(
            &req[..11],
            &[
                0xFF, 0x09, 0x00, 0xFD, 0xF4, 0x10, 0x05, 0xB1, 0xBF, 0xA0, 0x04
            ]
        );
        assert!(req[11..].iter().all(|&b| b == 0));

        // Vector 1: raw 0x43 (67) -> 48%.
        let mut rep = [0u8; 64];
        rep[0] = 0xFF;
        rep[13] = 0x43;
        assert_eq!(parse_g930_reply(&rep), Some(48));

        // Vector 2: raw 0x5B (91) -> 100%, above 91 clamps to 100%.
        rep[13] = 0x5B;
        assert_eq!(parse_g930_reply(&rep), Some(100));
        rep[13] = 0x64;
        assert_eq!(parse_g930_reply(&rep), Some(100));

        // Low boundary 44 -> 0%, below 44 clamps to 0%.
        rep[13] = 44;
        assert_eq!(parse_g930_reply(&rep), Some(0));
        rep[13] = 30;
        assert_eq!(parse_g930_reply(&rep), Some(0));

        // All-zero payload treated as offline/error; wrong report ID or short frame rejected.
        let mut zeros = [0u8; 64];
        zeros[0] = 0xFF;
        assert_eq!(parse_g930_reply(&zeros), None);
        rep[0] = 0x00;
        assert_eq!(parse_g930_reply(&rep), None);
        assert_eq!(parse_g930_reply(&[0xFF; 13]), None);
    }
}
