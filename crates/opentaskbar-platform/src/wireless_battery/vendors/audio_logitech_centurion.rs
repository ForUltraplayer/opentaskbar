//! Logitech Centurion (`046D:0AF7`, `0B18`/`0B19`, `0B35`/`0B2E`, `0B45`) wireless headset
//! battery reader (`0xFFA0:0x0001`, 64 B output/input reports).

use crate::wireless_battery::vendors::*;

const CENTURION_USAGE_PAGE: u16 = 0xFFA0;
const CENTURION_USAGE: u16 = 0x0001;
const CENTURION_SW_ID: u8 = 0x0B;
const CENTURION_BRIDGE_CALL: u8 = 0x11;
const CENTURION_FEAT_BRIDGE: u16 = 0x0003;
const CENTURION_FEAT_BATTERY_SOC: u16 = 0x0104;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CenturionPrefix {
    Report51,
    Report5023,
}

impl CenturionPrefix {
    pub const fn bytes(self) -> &'static [u8] {
        match self {
            Self::Report51 => &[0x51],
            Self::Report5023 => &[0x50, 0x23],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CenturionTransport {
    Bridged,
    DirectCable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CenturionProfile {
    pub pid: u16,
    pub logical_pid: u16,
    pub paired_family: bool,
    pub prefix: CenturionPrefix,
    pub transport: CenturionTransport,
    pub required_interface: Option<u8>,
    pub allow_legacy_fallback: bool,
    pub default_name: &'static str,
}

pub const CENTURION_PROFILES: &[CenturionProfile] = &[
    CenturionProfile {
        pid: 0x0AF7,
        logical_pid: 0x0AF7,
        paired_family: false,
        prefix: CenturionPrefix::Report51,
        transport: CenturionTransport::Bridged,
        required_interface: Some(3),
        allow_legacy_fallback: true,
        default_name: "Logitech G PRO X 2 LIGHTSPEED",
    },
    CenturionProfile {
        pid: 0x0B19,
        logical_pid: 0x0B18,
        paired_family: true,
        prefix: CenturionPrefix::Report5023,
        transport: CenturionTransport::DirectCable,
        required_interface: None,
        allow_legacy_fallback: false,
        default_name: "Logitech G522 LIGHTSPEED",
    },
    CenturionProfile {
        pid: 0x0B18,
        logical_pid: 0x0B18,
        paired_family: true,
        prefix: CenturionPrefix::Report5023,
        transport: CenturionTransport::Bridged,
        required_interface: Some(3),
        allow_legacy_fallback: false,
        default_name: "Logitech G522 LIGHTSPEED",
    },
    CenturionProfile {
        pid: 0x0B2E,
        logical_pid: 0x0B35,
        paired_family: true,
        prefix: CenturionPrefix::Report5023,
        transport: CenturionTransport::DirectCable,
        required_interface: Some(3),
        allow_legacy_fallback: false,
        default_name: "Logitech ASTRO A20 X",
    },
    CenturionProfile {
        pid: 0x0B35,
        logical_pid: 0x0B35,
        paired_family: true,
        prefix: CenturionPrefix::Report5023,
        transport: CenturionTransport::Bridged,
        required_interface: Some(5),
        allow_legacy_fallback: false,
        default_name: "Logitech ASTRO A20 X",
    },
    CenturionProfile {
        pid: 0x0B45,
        logical_pid: 0x0B45,
        paired_family: false,
        prefix: CenturionPrefix::Report5023,
        transport: CenturionTransport::Bridged,
        required_interface: Some(3),
        allow_legacy_fallback: false,
        default_name: "Logitech G PRO X 3 LIGHTSPEED",
    },
];

pub fn centurion_profile(pid: u16) -> Option<CenturionProfile> {
    CENTURION_PROFILES.iter().copied().find(|p| p.pid == pid)
}

pub fn centurion_collection_match(d: &HidDevice) -> Result<CenturionProfile, &'static str> {
    if d.vid != LOGITECH_VID {
        return Err("vid");
    }
    let Some(profile) = centurion_profile(d.pid) else {
        return Err("pid");
    };
    if let Some(req_mi) = profile.required_interface
        && hid_interface_number(&d.path).is_some_and(|mi| mi != req_mi)
    {
        return Err("interface");
    }
    if d.usage_page != CENTURION_USAGE_PAGE || d.usage != CENTURION_USAGE {
        return Err("usage_page_or_usage");
    }
    if d.input_len < 64 || d.output_len < 64 {
        return Err("report_length");
    }
    Ok(profile)
}

pub fn centurion_logical_id(d: &HidDevice, profile: CenturionProfile) -> String {
    if profile.paired_family {
        let serial = d.serial.trim();
        if !serial.is_empty() {
            return build_device_id("logitech", LOGITECH_VID, profile.logical_pid, serial, "");
        }
        return format!(
            "logitech:{LOGITECH_VID:04X}:{:04X}:paired",
            profile.logical_pid
        );
    }
    d.id("logitech")
}

/// Wraps a Centurion payload into a zero-padded 64-byte HID output frame.
pub fn build_centurion_frame(prefix: CenturionPrefix, payload: &[u8], out_len: usize) -> Vec<u8> {
    let pfx = prefix.bytes();
    let h = pfx.len();
    let len = out_len.max(64);
    let mut frame = vec![0u8; len];
    frame[..h].copy_from_slice(pfx);
    let max_payload = len.saturating_sub(h + 2).min(254);
    let n = payload.len().min(max_payload);
    frame[h] = (n + 1) as u8;
    frame[h + 1] = 0x00;
    frame[h + 2..h + 2 + n].copy_from_slice(&payload[..n]);
    frame
}

/// Extracts the unfragmented Centurion payload from a received HID input report.
pub fn extract_centurion_payload(raw: &[u8], prefix: CenturionPrefix) -> Option<&[u8]> {
    let pfx = prefix.bytes();
    let h = pfx.len();
    if raw.len() < h + 3 || &raw[..h] != pfx {
        return None;
    }
    let cpl_len = usize::from(raw[h]);
    if cpl_len <= 1 || raw[h + 1] != 0x00 || h + 1 + cpl_len > raw.len() {
        return None;
    }
    Some(&raw[h + 2..h + 1 + cpl_len])
}

pub fn build_centurion_direct_payload(feature_idx: u8, function: u8, params: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(2 + params.len());
    p.push(feature_idx);
    p.push((function & 0xF0) | CENTURION_SW_ID);
    p.extend_from_slice(params);
    p
}

pub fn build_centurion_bridged_payload(
    bridge_idx: u8,
    sub_feature_idx: u8,
    function: u8,
    params: &[u8],
) -> Vec<u8> {
    let sub_len = 3 + params.len();
    let mut p = Vec::with_capacity(4 + sub_len);
    p.push(bridge_idx);
    p.push(CENTURION_BRIDGE_CALL);
    p.push(((sub_len >> 8) & 0x0F) as u8);
    p.push((sub_len & 0xFF) as u8);
    p.push(0x00);
    p.push(sub_feature_idx);
    p.push((function & 0xF0) | CENTURION_SW_ID);
    p.extend_from_slice(params);
    p
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CenturionDirectReply<'a> {
    Matched(&'a [u8]),
    Error,
    Ignore,
}

pub fn classify_centurion_direct_reply(
    payload: &[u8],
    feature_idx: u8,
) -> CenturionDirectReply<'_> {
    if payload.len() >= 3
        && payload[0] == 0xFF
        && payload[1] == feature_idx
        && (payload[2] & 0x0F) == CENTURION_SW_ID
    {
        return CenturionDirectReply::Error;
    }
    if payload.len() >= 2 && payload[0] == feature_idx && (payload[1] & 0x0F) == CENTURION_SW_ID {
        return CenturionDirectReply::Matched(&payload[2..]);
    }
    CenturionDirectReply::Ignore
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CenturionBridgedReply<'a> {
    Matched(&'a [u8]),
    Ack,
    Offline,
    Ignore,
}

pub fn classify_centurion_bridged_reply(
    payload: &[u8],
    bridge_idx: u8,
    sub_feature_idx: u8,
) -> CenturionBridgedReply<'_> {
    if payload.len() >= 4
        && payload[0] == 0xFF
        && payload[1] == bridge_idx
        && payload[2] == CENTURION_BRIDGE_CALL
    {
        return CenturionBridgedReply::Offline;
    }
    if payload.len() < 2 || payload[0] != bridge_idx {
        return CenturionBridgedReply::Ignore;
    }
    match payload[1] {
        0x00 => {
            if payload.len() >= 4 && payload[3] == 0x00 {
                CenturionBridgedReply::Offline
            } else {
                CenturionBridgedReply::Ignore
            }
        }
        0x11 => CenturionBridgedReply::Ack,
        0x10 if payload.len() >= 7 && payload[4] == 0x00 => {
            if payload[5] == 0xFF && payload[6] == sub_feature_idx {
                CenturionBridgedReply::Offline
            } else if payload[5] == sub_feature_idx && (payload[6] & 0x0F) == CENTURION_SW_ID {
                CenturionBridgedReply::Matched(&payload[7..])
            } else {
                CenturionBridgedReply::Ignore
            }
        }
        _ => CenturionBridgedReply::Ignore,
    }
}

/// Decodes Centurion feature `0x0104` battery payload: `data[0] <= 100`, `data[2] in 1..=3`
/// indicates charging / full-on-power.
pub fn parse_centurion_battery(data: &[u8]) -> Option<(u8, bool)> {
    let pct = *data.first()?;
    if pct > 100 {
        return None;
    }
    let charging = data.get(2).is_some_and(|&state| matches!(state, 1..=3));
    Some((pct, charging))
}

pub fn build_prox2_legacy_request(out_len: usize) -> Vec<u8> {
    let mut frame = vec![0u8; out_len.max(64)];
    frame[..10].copy_from_slice(&[0x51, 0x08, 0x00, 0x03, 0x1A, 0x00, 0x03, 0x00, 0x04, 0x0A]);
    frame
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProX2LegacyReply {
    Battery(u8, bool),
    Offline,
    Skip,
}

pub fn parse_prox2_legacy_reply(raw: &[u8]) -> ProX2LegacyReply {
    if raw.len() < 2 || raw[0] != 0x51 {
        return ProX2LegacyReply::Skip;
    }
    match raw[1] {
        0x03 => ProX2LegacyReply::Skip,
        0x05 => {
            if raw.len() >= 7 && raw[6] == 0x00 {
                ProX2LegacyReply::Offline
            } else {
                ProX2LegacyReply::Skip
            }
        }
        0x0B if raw.len() >= 13 && raw[8] == 0x04 && raw[10] <= 100 => {
            ProX2LegacyReply::Battery(raw[10], raw[12] == 0x02)
        }
        _ => ProX2LegacyReply::Skip,
    }
}

#[derive(Clone, Copy, Default)]
struct CenturionCachedIndices {
    bridge_idx: Option<u8>,
    bat_idx: Option<u8>,
}

static CENTURION_INDEX_CACHE: OnceLock<Mutex<HashMap<String, CenturionCachedIndices>>> =
    OnceLock::new();

fn centurion_flush(session: &HidSession, in_len: usize) {
    let mut scratch = vec![0u8; in_len];
    for _ in 0..8 {
        if session.read_report(&mut scratch, 1).is_none() {
            break;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn centurion_direct_exchange(
    session: &HidSession,
    prefix: CenturionPrefix,
    feature_idx: u8,
    function: u8,
    params: &[u8],
    out_len: usize,
    in_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<Vec<u8>> {
    if budget.expired(cancel) || budget.remaining_ms() < 40 {
        return None;
    }
    centurion_flush(session, in_len);
    let payload = build_centurion_direct_payload(feature_idx, function, params);
    let req = build_centurion_frame(prefix, &payload, out_len);
    let write_ms = budget.remaining_ms().min(200);
    if !session.write_report(&req, write_ms) && !session.set_output_report(&req) {
        return None;
    }
    let mut resp = vec![0u8; in_len];
    let wait_ms = budget.remaining_ms().min(600);
    if wait_ms < 40 {
        return None;
    }
    let len = read_until_valid(
        &mut resp,
        wait_ms,
        24,
        |buf, rem| session.read_report(buf, rem.min(100)),
        |pkt| {
            extract_centurion_payload(pkt, prefix).is_some_and(|p| {
                !matches!(
                    classify_centurion_direct_reply(p, feature_idx),
                    CenturionDirectReply::Ignore
                )
            })
        },
        cancel,
    )?;
    let extracted = extract_centurion_payload(&resp[..len], prefix)?;
    match classify_centurion_direct_reply(extracted, feature_idx) {
        CenturionDirectReply::Matched(data) => Some(data.to_vec()),
        CenturionDirectReply::Error | CenturionDirectReply::Ignore => None,
    }
}

enum BridgedOutcome {
    Data(Vec<u8>),
    Offline,
    Timeout,
}

#[allow(clippy::too_many_arguments)]
fn centurion_bridged_exchange(
    session: &HidSession,
    prefix: CenturionPrefix,
    bridge_idx: u8,
    sub_feature_idx: u8,
    function: u8,
    params: &[u8],
    out_len: usize,
    in_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
) -> BridgedOutcome {
    if budget.expired(cancel) || budget.remaining_ms() < 40 {
        return BridgedOutcome::Timeout;
    }
    centurion_flush(session, in_len);
    let payload = build_centurion_bridged_payload(bridge_idx, sub_feature_idx, function, params);
    let req = build_centurion_frame(prefix, &payload, out_len);
    let write_ms = budget.remaining_ms().min(200);
    if !session.write_report(&req, write_ms) && !session.set_output_report(&req) {
        return BridgedOutcome::Timeout;
    }
    let mut resp = vec![0u8; in_len];
    let deadline =
        Instant::now() + Duration::from_millis(u64::from(budget.remaining_ms().min(800)));
    for _ in 0..32 {
        if budget.expired(cancel) || Instant::now() >= deadline {
            break;
        }
        let rem = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(100) as u32;
        if rem < 20 {
            break;
        }
        let Some(n) = session.read_report(&mut resp, rem) else {
            continue;
        };
        let Some(p) = extract_centurion_payload(&resp[..n], prefix) else {
            continue;
        };
        match classify_centurion_bridged_reply(p, bridge_idx, sub_feature_idx) {
            CenturionBridgedReply::Matched(data) => return BridgedOutcome::Data(data.to_vec()),
            CenturionBridgedReply::Offline => return BridgedOutcome::Offline,
            CenturionBridgedReply::Ack | CenturionBridgedReply::Ignore => {}
        }
    }
    BridgedOutcome::Timeout
}

fn probe_prox2_legacy(
    session: &HidSession,
    out_len: usize,
    in_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<(u8, bool)> {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return None;
    }
    centurion_flush(session, in_len);
    let req = build_prox2_legacy_request(out_len);
    if !session.write_report(&req, budget.remaining_ms().min(200))
        && !session.set_output_report(&req)
    {
        return None;
    }
    let mut resp = vec![0u8; in_len];
    let deadline =
        Instant::now() + Duration::from_millis(u64::from(budget.remaining_ms().min(700)));
    let mut r51_frames = 0u8;
    while r51_frames < 4 && !budget.expired(cancel) && Instant::now() < deadline {
        let rem = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(150) as u32;
        if rem < 20 {
            break;
        }
        let Some(n) = session.read_report(&mut resp, rem) else {
            continue;
        };
        if resp.first() != Some(&0x51) {
            continue;
        }
        r51_frames += 1;
        match parse_prox2_legacy_reply(&resp[..n]) {
            ProX2LegacyReply::Battery(pct, chg) => return Some((pct, chg)),
            ProX2LegacyReply::Offline => return None,
            ProX2LegacyReply::Skip => {}
        }
    }
    None
}

pub(crate) fn probe_centurion(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    emit: &dyn Fn(WirelessReading),
) {
    // Sort direct USB cables ahead of wireless receivers so cable readings win on paired models.
    let mut candidates: Vec<(&HidDevice, CenturionProfile)> = devices
        .iter()
        .filter_map(|d| Some((d, centurion_collection_match(d).ok()?)))
        .collect();
    candidates.sort_by_key(|(_, p)| {
        (
            p.logical_pid,
            u8::from(p.transport == CenturionTransport::Bridged),
        )
    });

    let mut seen = HashSet::new();
    for (d, profile) in candidates {
        if budget.expired(cancel) || budget.remaining_ms() < 80 {
            break;
        }
        let logical_id = centurion_logical_id(d, profile);
        if seen.contains(&logical_id) {
            continue;
        }
        let Some(session) = HidSession::open(&d.path, false) else {
            continue;
        };
        let out_len = usize::from(d.output_len).max(64);
        let in_len = usize::from(d.input_len).max(64);

        let mut cached = {
            let map = CENTURION_INDEX_CACHE
                .get_or_init(|| Mutex::new(HashMap::new()))
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = map.get(&d.path).copied().unwrap_or_default();
            drop(map);
            entry
        };

        let result = match profile.transport {
            CenturionTransport::DirectCable => {
                let bat_idx = cached.bat_idx.or_else(|| {
                    let params = CENTURION_FEAT_BATTERY_SOC.to_be_bytes();
                    centurion_direct_exchange(
                        &session,
                        profile.prefix,
                        0x00,
                        0x00,
                        &params,
                        out_len,
                        in_len,
                        budget,
                        cancel,
                    )
                    .and_then(|data| {
                        data.first()
                            .copied()
                            .filter(|&idx| (1..=254).contains(&idx))
                    })
                });
                if let Some(idx) = bat_idx {
                    cached.bat_idx = Some(idx);
                    if let Some(data) = centurion_direct_exchange(
                        &session,
                        profile.prefix,
                        idx,
                        0x00,
                        &[],
                        out_len,
                        in_len,
                        budget,
                        cancel,
                    ) {
                        parse_centurion_battery(&data)
                    } else {
                        cached.bat_idx = None;
                        None
                    }
                } else {
                    None
                }
            }
            CenturionTransport::Bridged => {
                let bridge_idx = cached.bridge_idx.or_else(|| {
                    let params = CENTURION_FEAT_BRIDGE.to_be_bytes();
                    centurion_direct_exchange(
                        &session,
                        profile.prefix,
                        0x00,
                        0x00,
                        &params,
                        out_len,
                        in_len,
                        budget,
                        cancel,
                    )
                    .and_then(|data| {
                        data.first()
                            .copied()
                            .filter(|&idx| (1..=254).contains(&idx))
                    })
                });
                if let Some(b_idx) = bridge_idx {
                    cached.bridge_idx = Some(b_idx);
                    let mut try_legacy = false;
                    let bat_idx = if let Some(idx) = cached.bat_idx {
                        Some(idx)
                    } else {
                        let params = CENTURION_FEAT_BATTERY_SOC.to_be_bytes();
                        match centurion_bridged_exchange(
                            &session,
                            profile.prefix,
                            b_idx,
                            0x00,
                            0x00,
                            &params,
                            out_len,
                            in_len,
                            budget,
                            cancel,
                        ) {
                            BridgedOutcome::Data(data) => {
                                let idx = data.first().copied().filter(|&v| (1..=254).contains(&v));
                                if idx.is_none() && profile.allow_legacy_fallback {
                                    try_legacy = true;
                                }
                                idx
                            }
                            BridgedOutcome::Offline => None,
                            BridgedOutcome::Timeout => None,
                        }
                    };
                    if let Some(idx) = bat_idx {
                        cached.bat_idx = Some(idx);
                        match centurion_bridged_exchange(
                            &session,
                            profile.prefix,
                            b_idx,
                            idx,
                            0x00,
                            &[],
                            out_len,
                            in_len,
                            budget,
                            cancel,
                        ) {
                            BridgedOutcome::Data(data) => parse_centurion_battery(&data),
                            BridgedOutcome::Offline | BridgedOutcome::Timeout => {
                                cached.bat_idx = None;
                                None
                            }
                        }
                    } else if try_legacy {
                        probe_prox2_legacy(&session, out_len, in_len, budget, cancel)
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
        };

        {
            let mut map = CENTURION_INDEX_CACHE
                .get_or_init(|| Mutex::new(HashMap::new()))
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if map.len() < 16 {
                map.insert(d.path.clone(), cached);
            }
            drop(map);
        }

        if let Some((level, charging)) = result {
            seen.insert(logical_id.clone());
            let name = if d.product.trim().is_empty() {
                profile.default_name.to_owned()
            } else {
                d.product.trim().to_owned()
            };
            emit(reading_with_meta(
                logical_id,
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

    fn mk_centurion(pid: u16, path: &str, page: u16, usage: u16, len: u16) -> HidDevice {
        HidDevice {
            path: path.to_owned(),
            vid: LOGITECH_VID,
            pid,
            usage_page: page,
            usage,
            input_len: len,
            output_len: len,
            feature_len: 0,
            product: String::new(),
            serial: String::new(),
            container: "CENT".to_owned(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn centurion_collection_filters_and_dedup() {
        assert_eq!(CENTURION_PROFILES.len(), 6);
        // 0AF7 on FFA0:0001 iface 3 matches; FF43:0202 or iface 4 rejected.
        let prox2 = mk_centurion(0x0AF7, r"\\?\hid#vid_046d&pid_0af7&mi_03", 0xFFA0, 1, 64);
        assert!(centurion_collection_match(&prox2).is_ok());
        let bad_page = mk_centurion(
            0x0AF7,
            r"\\?\hid#vid_046d&pid_0af7&mi_03",
            0xFF43,
            0x0202,
            64,
        );
        assert_eq!(
            centurion_collection_match(&bad_page),
            Err("usage_page_or_usage")
        );
        let bad_iface = mk_centurion(0x0AF7, r"\\?\hid#vid_046d&pid_0af7&mi_04", 0xFFA0, 1, 64);
        assert_eq!(centurion_collection_match(&bad_iface), Err("interface"));

        // ASTRO A20 X wireless requires iface 5, wired cable requires iface 3; dedup onto 0B35.
        let a20x_rx = mk_centurion(0x0B35, r"\\?\hid#vid_046d&pid_0b35&mi_05", 0xFFA0, 1, 64);
        let a20x_usb = mk_centurion(0x0B2E, r"\\?\hid#vid_046d&pid_0b2e&mi_03", 0xFFA0, 1, 64);
        let p_rx = centurion_collection_match(&a20x_rx).unwrap();
        let p_usb = centurion_collection_match(&a20x_usb).unwrap();
        assert_eq!(
            centurion_logical_id(&a20x_rx, p_rx),
            centurion_logical_id(&a20x_usb, p_usb)
        );
        let a20x_bad = mk_centurion(0x0B35, r"\\?\hid#vid_046d&pid_0b35&mi_03", 0xFFA0, 1, 64);
        assert_eq!(centurion_collection_match(&a20x_bad), Err("interface"));

        // G522 cable/rx dedup onto 0B18.
        let g522_rx = mk_centurion(0x0B18, r"\\?\hid#vid_046d&pid_0b18&mi_03", 0xFFA0, 1, 64);
        let g522_usb = mk_centurion(0x0B19, r"\\?\hid#vid_046d&pid_0b19&mi_02", 0xFFA0, 1, 64);
        assert_eq!(
            centurion_logical_id(&g522_rx, centurion_collection_match(&g522_rx).unwrap()),
            centurion_logical_id(&g522_usb, centurion_collection_match(&g522_usb).unwrap())
        );
    }

    #[test]
    fn centurion_computed_vectors_bridged_direct_and_prox2_legacy() {
        // Vector 1: 0AF7 (prefix 51, sw=0x0B)
        let bridge_req = build_centurion_frame(
            CenturionPrefix::Report51,
            &build_centurion_direct_payload(0x00, 0x00, &[0x00, 0x03]),
            64,
        );
        assert_eq!(
            &bridge_req[..7],
            &[0x51, 0x05, 0x00, 0x00, 0x0B, 0x00, 0x03]
        );
        let mut bridge_rep = [0u8; 64];
        bridge_rep[..8].copy_from_slice(&[0x51, 0x06, 0x00, 0x00, 0x0B, 0x03, 0x00, 0x00]);
        let bp = extract_centurion_payload(&bridge_rep, CenturionPrefix::Report51).unwrap();
        assert_eq!(
            classify_centurion_direct_reply(bp, 0x00),
            CenturionDirectReply::Matched(&[0x03, 0x00, 0x00])
        );

        let soc_lookup_req = build_centurion_frame(
            CenturionPrefix::Report51,
            &build_centurion_bridged_payload(0x03, 0x00, 0x00, &[0x01, 0x04]),
            64,
        );
        assert_eq!(
            &soc_lookup_req[..12],
            &[
                0x51, 0x0A, 0x00, 0x03, 0x11, 0x00, 0x05, 0x00, 0x00, 0x0B, 0x01, 0x04
            ]
        );
        let mut soc_lookup_rep = [0u8; 64];
        soc_lookup_rep[..13].copy_from_slice(&[
            0x51, 0x0B, 0x00, 0x03, 0x10, 0x00, 0x06, 0x00, 0x00, 0x0B, 0x04, 0x00, 0x00,
        ]);
        let sp = extract_centurion_payload(&soc_lookup_rep, CenturionPrefix::Report51).unwrap();
        assert_eq!(
            classify_centurion_bridged_reply(sp, 0x03, 0x00),
            CenturionBridgedReply::Matched(&[0x04, 0x00, 0x00])
        );

        let bat_req = build_centurion_frame(
            CenturionPrefix::Report51,
            &build_centurion_bridged_payload(0x03, 0x04, 0x00, &[]),
            64,
        );
        assert_eq!(
            &bat_req[..10],
            &[0x51, 0x08, 0x00, 0x03, 0x11, 0x00, 0x03, 0x00, 0x04, 0x0B]
        );
        // Bridge ACK -> Ack (skip and keep reading).
        let mut ack = [0u8; 64];
        ack[..8].copy_from_slice(&[0x51, 0x05, 0x00, 0x03, 0x11, 0x00, 0x03, 0x00]);
        let ap = extract_centurion_payload(&ack, CenturionPrefix::Report51).unwrap();
        assert_eq!(
            classify_centurion_bridged_reply(ap, 0x03, 0x04),
            CenturionBridgedReply::Ack
        );

        let mut bat_rep = [0u8; 64];
        bat_rep[..13].copy_from_slice(&[
            0x51, 0x0B, 0x00, 0x03, 0x10, 0x00, 0x06, 0x00, 0x04, 0x0B, 0x4B, 0x00, 0x00,
        ]);
        let rp = extract_centurion_payload(&bat_rep, CenturionPrefix::Report51).unwrap();
        let CenturionBridgedReply::Matched(data) = classify_centurion_bridged_reply(rp, 0x03, 0x04)
        else {
            panic!("expected 0AF7 battery match");
        };
        assert_eq!(parse_centurion_battery(data), Some((75, false)));

        // G HUB traffic with sw = 0x01 must be ignored.
        bat_rep[9] = 0x01;
        let ghub_p = extract_centurion_payload(&bat_rep, CenturionPrefix::Report51).unwrap();
        assert_eq!(
            classify_centurion_bridged_reply(ghub_p, 0x03, 0x04),
            CenturionBridgedReply::Ignore
        );

        // Vector 2: 0B18/0B35/0B45 (prefix 50 23, bridge=3, bat=5) -> 62%, charging=true.
        let v2_req = build_centurion_frame(
            CenturionPrefix::Report5023,
            &build_centurion_bridged_payload(0x03, 0x05, 0x00, &[]),
            64,
        );
        assert_eq!(
            &v2_req[..11],
            &[
                0x50, 0x23, 0x08, 0x00, 0x03, 0x11, 0x00, 0x03, 0x00, 0x05, 0x0B
            ]
        );
        let mut v2_rep = [0u8; 64];
        v2_rep[..14].copy_from_slice(&[
            0x50, 0x23, 0x0B, 0x00, 0x03, 0x10, 0x00, 0x06, 0x00, 0x05, 0x0B, 0x3E, 0x3C, 0x02,
        ]);
        let v2p = extract_centurion_payload(&v2_rep, CenturionPrefix::Report5023).unwrap();
        let CenturionBridgedReply::Matched(v2d) = classify_centurion_bridged_reply(v2p, 0x03, 0x05)
        else {
            panic!("expected 50 23 bridged battery match");
        };
        assert_eq!(parse_centurion_battery(v2d), Some((62, true)));

        // Vector 3: 0B19/0B2E USB cable direct (50 23, no bridge) -> 88%, charging=true.
        let v3_lookup = build_centurion_frame(
            CenturionPrefix::Report5023,
            &build_centurion_direct_payload(0x00, 0x00, &[0x01, 0x04]),
            64,
        );
        assert_eq!(
            &v3_lookup[..8],
            &[0x50, 0x23, 0x05, 0x00, 0x00, 0x0B, 0x01, 0x04]
        );
        let mut v3_rep = [0u8; 64];
        v3_rep[..9].copy_from_slice(&[0x50, 0x23, 0x06, 0x00, 0x05, 0x0B, 0x58, 0x55, 0x01]);
        let v3p = extract_centurion_payload(&v3_rep, CenturionPrefix::Report5023).unwrap();
        let CenturionDirectReply::Matched(v3d) = classify_centurion_direct_reply(v3p, 0x05) else {
            panic!("expected direct cable match");
        };
        assert_eq!(parse_centurion_battery(v3d), Some((88, true)));

        // Boundary 0%, 100%, full state=3 -> charging=true, >100% rejected.
        assert_eq!(parse_centurion_battery(&[0, 0, 0]), Some((0, false)));
        assert_eq!(parse_centurion_battery(&[100, 100, 3]), Some((100, true)));
        assert_eq!(parse_centurion_battery(&[101, 0, 0]), None);

        // Bridge disconnect & rejection -> Offline.
        let mut disc = [0u8; 64];
        disc[..7].copy_from_slice(&[0x51, 0x05, 0x00, 0x03, 0x00, 0x00, 0x00]);
        let dp = extract_centurion_payload(&disc, CenturionPrefix::Report51).unwrap();
        assert_eq!(
            classify_centurion_bridged_reply(dp, 0x03, 0x04),
            CenturionBridgedReply::Offline
        );

        // Vector 4: 0AF7 legacy fallback -> 64%, charging=true; 0x05 offline; 0x03 ACK skip.
        let leg_req = build_prox2_legacy_request(64);
        assert_eq!(
            &leg_req[..10],
            &[0x51, 0x08, 0x00, 0x03, 0x1A, 0x00, 0x03, 0x00, 0x04, 0x0A]
        );
        let mut leg_rep = [0u8; 64];
        leg_rep[..13].copy_from_slice(&[
            0x51, 0x0B, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x40, 0x00, 0x02,
        ]);
        assert_eq!(
            parse_prox2_legacy_reply(&leg_rep),
            ProX2LegacyReply::Battery(64, true)
        );
        assert_eq!(
            parse_prox2_legacy_reply(&[0x51, 0x03, 0x00]),
            ProX2LegacyReply::Skip
        );
        assert_eq!(
            parse_prox2_legacy_reply(&[0x51, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00]),
            ProX2LegacyReply::Offline
        );
    }
}
