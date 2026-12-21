//! Logitech non-classic-HID++ wireless headset battery readers (`VID 0x046D` & `0x9886`).
//!
//! Dispatches strictly listed PIDs with exact collection/usage/interface/length checks shared
//! with `--dump-wireless-hid`, performing zero I/O when no listed device is connected.

use crate::wireless_battery::vendors::*;

pub const LOGITECH_G735_PID: u16 = 0x0AD8;

/// Returns `true` for every Logitech (`046D`) / ASTRO (`9886`) wireless headset PID handled
/// by the non-classic-HID++ headset readers (`G735`, `G930`, `Centurion`, `G325`/`G321`,
/// `ASTRO`, `G435` Holtek) so `logitech_hidpp_role` never claims them.
pub fn is_logitech_extended_headset_pid(vid: u16, pid: u16) -> bool {
    (vid == LOGITECH_VID
        && (matches!(
            pid,
            LOGITECH_G735_PID
                | LOGITECH_G930_PID
                | LOGITECH_G325_PID
                | LOGITECH_G321_PID
                | LOGITECH_G435_HOLTEK_PID
        ) || centurion_profile(pid).is_some()))
        || astro_profile(vid, pid).is_some()
}

const G735_USAGE_PAGE: u16 = 0xFF03;
const G735_USAGE: u16 = 0x0001;
const G735_REPORT_LEN: usize = 271;
const G735_SW_ID: u8 = 0x0B;
const G735_HEADER: [u8; 16] = [
    0xF2, 0x01, 0x05, 0x1E, 0xFA, 0x82, 0x40, 0xCE, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x00,
];

/// Exact collection check for Logitech G735 (`046D:0AD8`): `0xFF03:0x0001`, 271 B in/out.
pub fn g735_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    if d.vid != LOGITECH_VID || d.pid != LOGITECH_G735_PID {
        return Err("pid");
    }
    if d.usage_page != G735_USAGE_PAGE || d.usage != G735_USAGE {
        return Err("usage_page_or_usage");
    }
    if usize::from(d.input_len) != G735_REPORT_LEN || usize::from(d.output_len) != G735_REPORT_LEN {
        return Err("report_length");
    }
    Ok("g735_f2+271")
}

pub fn build_g735_request(feature_index: u8, function: u8, params: &[u8]) -> [u8; G735_REPORT_LEN] {
    let mut frame = [0u8; G735_REPORT_LEN];
    frame[..16].copy_from_slice(&G735_HEADER);
    frame[16] = feature_index;
    frame[17] = (function << 4) | (G735_SW_ID & 0x0F);
    let n = params.len().min(G735_REPORT_LEN - 18);
    frame[18..18 + n].copy_from_slice(&params[..n]);
    frame
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum G735ReplyKind<'a> {
    Matched(&'a [u8]),
    Error(u8),
    Ignore,
}

/// Classifies a 271-byte G735 Report `0xF2` input packet for `(feature_index, fnsw)`.
/// Rejects echoed requests (`r[1] == 0x01`), short frames, and packets for other software IDs.
pub fn classify_g735_reply(raw: &[u8], feature_index: u8, fnsw: u8) -> G735ReplyKind<'_> {
    if raw.len() < 20 || raw[0] != 0xF2 || raw[1] != 0x00 {
        return G735ReplyKind::Ignore;
    }
    if raw[16] == 0xFF && raw[17] == feature_index && raw[18] == fnsw {
        return G735ReplyKind::Error(raw[19]);
    }
    if raw[16] == feature_index && raw[17] == fnsw {
        return G735ReplyKind::Matched(&raw[18..]);
    }
    G735ReplyKind::Ignore
}

pub fn parse_g735_feature_index(payload: &[u8]) -> Option<u8> {
    payload.first().copied().filter(|&idx| idx != 0)
}

/// Decodes G735 feature `0x0104` battery payload: `[0]` = percent (`<= 100`), `[2]` = charge
/// state (`1 | 2` = charging, `0` = discharging).
pub fn parse_g735_battery(payload: &[u8]) -> Option<(u8, bool)> {
    let level = *payload.first()?;
    if level > 100 {
        return None;
    }
    let charging = payload.get(2).is_some_and(|&state| matches!(state, 1 | 2));
    Some((level, charging))
}

fn flush_input_queue(session: &HidSession, buf_len: usize, max_reads: usize) {
    let mut scratch = vec![0u8; buf_len];
    for _ in 0..max_reads {
        if session.read_report(&mut scratch, 1).is_none() {
            break;
        }
    }
}

fn g735_exchange(
    session: &HidSession,
    feature_index: u8,
    function: u8,
    params: &[u8],
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<Vec<u8>> {
    if budget.expired(cancel) || budget.remaining_ms() < 40 {
        return None;
    }
    flush_input_queue(session, G735_REPORT_LEN, 16);
    let req = build_g735_request(feature_index, function, params);
    let fnsw = req[17];
    let write_ms = budget.remaining_ms().min(250);
    if !session.write_report(&req, write_ms) && !session.set_output_report(&req) {
        return None;
    }
    let mut resp = [0u8; G735_REPORT_LEN];
    let wait_ms = budget.remaining_ms();
    if wait_ms < 40 {
        return None;
    }
    let len = read_until_valid(
        &mut resp,
        wait_ms,
        32,
        |buf, rem| session.read_report(buf, rem),
        |pkt| {
            !matches!(
                classify_g735_reply(pkt, feature_index, fnsw),
                G735ReplyKind::Ignore
            )
        },
        cancel,
    )?;
    match classify_g735_reply(&resp[..len], feature_index, fnsw) {
        G735ReplyKind::Matched(payload) => Some(payload.to_vec()),
        G735ReplyKind::Error(_) | G735ReplyKind::Ignore => None,
    }
}

fn probe_g735(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    emit: &dyn Fn(WirelessReading),
) {
    let mut seen = HashSet::new();
    for d in devices.iter().filter(|d| g735_collection_match(d).is_ok()) {
        if budget.expired(cancel) {
            break;
        }
        let id = d.id("logitech");
        if seen.contains(&id) {
            continue;
        }
        let Some(session) = HidSession::open(&d.path, false) else {
            continue;
        };
        // Step 1: Root getFeature(0x0104)
        let Some(root_payload) = g735_exchange(&session, 0x00, 0x00, &[0x01, 0x04], budget, cancel)
        else {
            continue;
        };
        let Some(bat_idx) = parse_g735_feature_index(&root_payload) else {
            seen.insert(id);
            continue;
        };
        // Step 2: Battery fn 0
        let Some(bat_payload) = g735_exchange(&session, bat_idx, 0x00, &[], budget, cancel) else {
            seen.insert(id);
            continue;
        };
        let Some((level, charging)) = parse_g735_battery(&bat_payload) else {
            continue;
        };
        seen.insert(id.clone());
        let name = if d.product.trim().is_empty() {
            "Logitech G735".to_owned()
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

/// Shared `--dump-wireless-hid` matcher for non-classic-HID++ Logitech headset protocols.
pub fn logitech_headset_diagnostic_match(
    d: &HidDevice,
) -> Option<(&'static str, Result<&'static str, &'static str>)> {
    if d.vid == LOGITECH_VID {
        if d.pid == LOGITECH_G735_PID {
            return Some(("LogitechG735", g735_collection_match(d)));
        }
        if d.pid == LOGITECH_G930_PID {
            return Some(("LogitechG930", g930_collection_match(d)));
        }
        if centurion_profile(d.pid).is_some() {
            return Some((
                "LogitechCenturion",
                centurion_collection_match(d).map(|_| "ffa0+64"),
            ));
        }
        if d.pid == LOGITECH_G325_PID {
            return Some(("LogitechG325", g325_collection_match(d)));
        }
        if d.pid == LOGITECH_G321_PID {
            return Some(("LogitechG321", g321_collection_match(d)));
        }
        if d.pid == LOGITECH_G435_HOLTEK_PID {
            return Some(("LogitechG435", g435_collection_match(d)));
        }
    }
    if astro_profile(d.vid, d.pid).is_some() {
        return Some((
            "LogitechAstro",
            astro_collection_match(d).map(|_| "ff32:0074+64"),
        ));
    }
    None
}

/// Probes all non-classic-HID++ Logitech headset families connected in `devices` using a
/// caller-supplied shared budget. Performs zero I/O when no listed headset PID is present.
pub(crate) fn probe_logitech_extended_headsets_with_budget(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    emit: &dyn Fn(WirelessReading),
) {
    let has_g735 = devices
        .iter()
        .any(|d| d.vid == LOGITECH_VID && d.pid == LOGITECH_G735_PID);
    let has_g930 = devices
        .iter()
        .any(|d| d.vid == LOGITECH_VID && d.pid == LOGITECH_G930_PID);
    let has_centurion = devices
        .iter()
        .any(|d| d.vid == LOGITECH_VID && centurion_profile(d.pid).is_some());
    let has_g32x = devices
        .iter()
        .any(|d| d.vid == LOGITECH_VID && matches!(d.pid, LOGITECH_G325_PID | LOGITECH_G321_PID));
    let has_astro = devices
        .iter()
        .any(|d| astro_profile(d.vid, d.pid).is_some());
    let has_g435 = devices
        .iter()
        .any(|d| d.vid == LOGITECH_VID && d.pid == LOGITECH_G435_HOLTEK_PID);
    if !has_g735 && !has_g930 && !has_centurion && !has_g32x && !has_astro && !has_g435 {
        return;
    }
    if has_g735 && !budget.expired(cancel) {
        probe_g735(devices, budget, cancel, emit);
    }
    if has_g930 && !budget.expired(cancel) {
        probe_g930(devices, budget, cancel, emit);
    }
    if has_centurion && !budget.expired(cancel) {
        probe_centurion(devices, budget, cancel, emit);
    }
    if has_g32x && !budget.expired(cancel) {
        probe_g325_g321(devices, budget, cancel, emit);
    }
    if has_astro && !budget.expired(cancel) {
        probe_astro(devices, budget, cancel, emit);
    }
    if has_g435 && !budget.expired(cancel) {
        probe_g435(devices, budget, cancel, emit);
    }
}

/// Probes all non-classic-HID++ Logitech headset families connected in `devices`.
/// Performs zero I/O when no listed headset PID is present.
pub fn probe_logitech_headsets_with_emit(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    emit: &dyn Fn(WirelessReading),
) {
    let budget = Budget::new(1000);
    probe_logitech_extended_headsets_with_budget(devices, &budget, cancel, emit);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_logi(pid: u16, page: u16, usage: u16, in_len: u16, out_len: u16) -> HidDevice {
        HidDevice {
            path: r"\\?\hid#vid_046d&pid_0ad8&mi_03#1".to_owned(),
            vid: LOGITECH_VID,
            pid,
            usage_page: page,
            usage,
            input_len: in_len,
            output_len: out_len,
            feature_len: 0,
            product: String::new(),
            serial: String::new(),
            container: "{22222222-2222-2222-2222-222222222222}".to_owned(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn logitech_g735_collection_and_report_f2_vectors() {
        let good = mk_logi(LOGITECH_G735_PID, 0xFF03, 0x0001, 271, 271);
        assert_eq!(g735_collection_match(&good), Ok("g735_f2+271"));
        assert!(!hidpp_matches(&good));

        // Wrong usage page (classic FF43:0202) or wrong report length must not match G735.
        let classic = mk_logi(LOGITECH_G735_PID, 0xFF43, 0x0202, 20, 20);
        assert_eq!(g735_collection_match(&classic), Err("usage_page_or_usage"));
        assert!(!hidpp_matches(&classic));
        let wrong_len = mk_logi(LOGITECH_G735_PID, 0xFF03, 0x0001, 64, 64);
        assert_eq!(g735_collection_match(&wrong_len), Err("report_length"));

        // Vector 1: Root getFeature(0x0104) request and reply -> bat_idx = 0x04.
        let root_req = build_g735_request(0x00, 0x00, &[0x01, 0x04]);
        assert_eq!(root_req.len(), 271);
        assert_eq!(
            &root_req[..20],
            &[
                0xF2, 0x01, 0x05, 0x1E, 0xFA, 0x82, 0x40, 0xCE, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x0B, 0x01, 0x04
            ]
        );
        // Echoed request (r[1] == 0x01) is ignored.
        assert_eq!(
            classify_g735_reply(&root_req, 0x00, 0x0B),
            G735ReplyKind::Ignore
        );

        let mut root_rep = [0u8; 271];
        root_rep[0] = 0xF2;
        root_rep[1] = 0x00;
        root_rep[16] = 0x00;
        root_rep[17] = 0x0B;
        root_rep[18] = 0x04;
        let G735ReplyKind::Matched(payload) = classify_g735_reply(&root_rep, 0x00, 0x0B) else {
            panic!("expected root reply match");
        };
        assert_eq!(parse_g735_feature_index(payload), Some(0x04));

        // Zero feature index means unsupported / offline.
        root_rep[18] = 0x00;
        let G735ReplyKind::Matched(zero_payload) = classify_g735_reply(&root_rep, 0x00, 0x0B)
        else {
            panic!("expected matched zero payload");
        };
        assert_eq!(parse_g735_feature_index(zero_payload), None);

        // Vector 2: Battery read -> 0x4A = 74%, charge state 0x01 = charging=true.
        let bat_req = build_g735_request(0x04, 0x00, &[]);
        assert_eq!(&bat_req[16..20], &[0x04, 0x0B, 0x00, 0x00]);
        let mut bat_rep = [0u8; 271];
        bat_rep[0] = 0xF2;
        bat_rep[1] = 0x00;
        bat_rep[16..21].copy_from_slice(&[0x04, 0x0B, 0x4A, 0x46, 0x01]);
        let G735ReplyKind::Matched(bat_payload) = classify_g735_reply(&bat_rep, 0x04, 0x0B) else {
            panic!("expected battery match");
        };
        assert_eq!(parse_g735_battery(bat_payload), Some((74, true)));

        // Discharging (state 0), full/charging (state 2), boundary 0%/100%, >100% rejected.
        assert_eq!(parse_g735_battery(&[0, 0, 0]), Some((0, false)));
        assert_eq!(parse_g735_battery(&[100, 100, 2]), Some((100, true)));
        assert_eq!(parse_g735_battery(&[101, 0, 0]), None);

        // Error frame [0xFF, feat, fnsw, code] -> offline error.
        let mut err_rep = [0u8; 271];
        err_rep[0] = 0xF2;
        err_rep[1] = 0x00;
        err_rep[16..20].copy_from_slice(&[0xFF, 0x04, 0x0B, 0x05]);
        assert_eq!(
            classify_g735_reply(&err_rep, 0x04, 0x0B),
            G735ReplyKind::Error(0x05)
        );

        // Other software ID (e.g. G HUB 0x0D) and short frames are ignored.
        bat_rep[17] = 0x0D;
        assert_eq!(
            classify_g735_reply(&bat_rep, 0x04, 0x0B),
            G735ReplyKind::Ignore
        );
        assert_eq!(
            classify_g735_reply(&bat_rep[..19], 0x04, 0x0B),
            G735ReplyKind::Ignore
        );
    }
}
