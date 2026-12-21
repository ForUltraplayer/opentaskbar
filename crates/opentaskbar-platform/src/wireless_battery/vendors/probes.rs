#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::checked_conversions,
    clippy::decimal_bitwise_operands,
    clippy::map_unwrap_or
)]
use crate::wireless_battery::vendors::*;

/// Minimal masked text-frame writer for the G HUB loopback WebSocket.
pub fn ws_send_text(stream: &mut TcpStream, payload: &[u8]) -> Option<()> {
    let mask = [
        (std::process::id() & 0xff) as u8,
        (std::process::id() >> 8) as u8,
        0x5a,
        0xa3,
    ];
    let mut frame = vec![0x81];
    if payload.len() < 126 {
        frame.push(0x80 | payload.len() as u8);
    } else if payload.len() <= usize::from(u16::MAX) {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        return None;
    }
    frame.extend_from_slice(&mask);
    frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    stream.write_all(&frame).ok()
}

/// Reads one server frame. `Some(text)` for a text frame, `Some("")` for control / binary
/// frames that should be skipped, `None` on close or I/O error.
pub fn ws_read_frame(stream: &mut TcpStream) -> Option<String> {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).ok()?;
    let opcode = head[0] & 0x0F;
    let masked = head[1] & 0x80 != 0;
    let mut len = (head[1] & 0x7f) as usize;
    if len == 126 {
        let mut ext = [0u8; 2];
        stream.read_exact(&mut ext).ok()?;
        len = u16::from_be_bytes(ext) as usize;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        stream.read_exact(&mut ext).ok()?;
        len = usize::try_from(u64::from_be_bytes(ext)).ok()?;
    }
    if len > 256 * 1024 {
        return None;
    }
    let mut key = [0u8; 4];
    if masked {
        stream.read_exact(&mut key).ok()?;
    }
    let mut body = vec![0u8; len];
    stream.read_exact(&mut body).ok()?;
    if masked {
        for (i, b) in body.iter_mut().enumerate() {
            *b ^= key[i % 4];
        }
    }
    match opcode {
        0x8 => None,
        0x1 => Some(String::from_utf8_lossy(&body).into_owned()),
        _ => Some(String::new()),
    }
}

/// Sends one `GET <path>` request and returns the matching response body (G HUB also pushes
/// unsolicited events on the same socket, which are skipped).
pub fn ghub_request(stream: &mut TcpStream, msg_id: &str, path: &str) -> Option<String> {
    let request = serde_json::json!({ "msgId": msg_id, "verb": "GET", "path": path }).to_string();
    ws_send_text(stream, request.as_bytes())?;
    for _ in 0..6 {
        let frame = ws_read_frame(stream)?;
        if frame.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&frame) else {
            continue;
        };
        let same_id = value.get("msgId").and_then(|v| v.as_str()) == Some(msg_id);
        let same_path = value.get("path").and_then(|v| v.as_str()) == Some(path);
        if same_id || same_path {
            return Some(frame);
        }
    }
    None
}

/// G HUB loopback (`ws://127.0.0.1:9010`): `/devices/list` for identities and names, then
/// `/battery/<deviceId>/state` per device for the live level.
pub fn ghub_loopback_readings(cancel: &AtomicBool) -> Vec<WirelessReading> {
    const ENDPOINT: &str = "ws://127.0.0.1:9010";
    if !is_valid_ghub_uri(ENDPOINT) {
        return Vec::new();
    }
    let Some(authority) = parse_loopback_endpoint(ENDPOINT, 9010, true) else {
        return Vec::new();
    };
    let Some(address) = authority.to_socket_addrs().ok().and_then(|mut a| a.next()) else {
        return Vec::new();
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_millis(300)) else {
        return Vec::new();
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));

    let request = format!(
        "GET / HTTP/1.1\r\nHost: {authority}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\
         Origin: file://\r\n\r\n"
    );
    if stream.write_all(request.as_bytes()).is_err() {
        return Vec::new();
    }
    let mut headers = Vec::new();
    let mut byte = [0u8; 1];
    while headers.len() < 8192 {
        if stream.read_exact(&mut byte).is_err() || cancel.load(Ordering::Relaxed) {
            return Vec::new();
        }
        headers.push(byte[0]);
        if headers.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    if !String::from_utf8_lossy(&headers).starts_with("HTTP/1.1 101") {
        return Vec::new();
    }
    let Some(list) = ghub_request(&mut stream, "ot-1", "/devices/list") else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for (index, (device_id, name)) in parse_ghub_device_list(&list)
        .into_iter()
        .take(8)
        .enumerate()
    {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let path = format!("/battery/{device_id}/state");
        let Some(state) = ghub_request(&mut stream, &format!("ot-b{index}"), &path) else {
            continue;
        };
        if let Some((level, charging)) = parse_ghub_battery_state(&state) {
            items.push(BatteryReading::new(
                &device_id,
                &name,
                level,
                charging,
                BatterySource::LogitechGHub,
            ));
        }
    }
    if items.is_empty() {
        // Older G HUB builds embed the battery fields directly in the device list.
        items = parse_ghub_json(&list);
    }
    map_loopback_readings("ghub", items)
}

pub fn map_loopback_readings(prefix: &str, items: Vec<BatteryReading>) -> Vec<WirelessReading> {
    items
        .into_iter()
        .map(|b| {
            reading(
                format!("{prefix}:{}", b.id),
                b.name,
                percent_01(b.level),
                b.connected,
                b.charging,
                b.source,
            )
        })
        .collect()
}

pub fn probe_ghub_loopback(cancel: &AtomicBool) -> Vec<WirelessReading> {
    ghub_loopback_readings(cancel)
}

pub fn probe_steelseries_loopback(cancel: &AtomicBool) -> Vec<WirelessReading> {
    let program_data = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    let path = program_data
        .join("SteelSeries")
        .join("SteelSeries Engine 3")
        .join("coreProps.json");
    let Ok(json) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Some(url) = parse_coreprops_endpoint(&json) else {
        return Vec::new();
    };
    let Some(port) = url_port(&url) else {
        return Vec::new();
    };
    let Some(authority) = parse_loopback_endpoint(&url, port, false) else {
        return Vec::new();
    };
    for relative in ["/battery", "/devices"] {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(body) = crate::http::loopback_get(&authority, relative) else {
            continue;
        };
        let readings = parse_steelseries_gg_json(&body);
        if !readings.is_empty() {
            return map_loopback_readings("ss-gg", readings);
        }
    }
    Vec::new()
}

#[derive(Clone, Debug)]

pub struct ProbePolicy {
    pub(crate) listen_only: bool,
    pub(crate) multi_brand_enabled: bool,
    pub(crate) disabled_vendors: Vec<String>,
}

impl Default for ProbePolicy {
    fn default() -> Self {
        Self {
            listen_only: false,
            multi_brand_enabled: true,
            disabled_vendors: Vec::new(),
        }
    }
}

impl From<&AggregatorSettings> for ProbePolicy {
    fn from(settings: &AggregatorSettings) -> Self {
        Self {
            listen_only: settings.listen_only,
            multi_brand_enabled: settings.multi_brand_enabled,
            disabled_vendors: settings.disabled_vendors.clone(),
        }
    }
}

pub fn is_multi_brand_source(source: BatterySource) -> bool {
    matches!(
        source,
        BatterySource::AsusRogHid
            | BatterySource::CorsairHid
            | BatterySource::HyperXHid
            | BatterySource::CompxAtkVxe
            | BatterySource::Keyboard24gHid
            | BatterySource::GamepadHid
    )
}

pub fn source_vendor_tokens(source: BatterySource) -> &'static [&'static str] {
    match source {
        BatterySource::LogitechHidPlusPlus | BatterySource::LogitechGHub => {
            &["logitech", "hid++", "ghub"]
        }
        BatterySource::RazerHid => &["razer"],
        BatterySource::SteelSeriesHid | BatterySource::SteelSeriesGg => &["steelseries", "ss"],
        BatterySource::AsusRogHid => &["asus", "rog", "asusrog"],
        BatterySource::CorsairHid => &["corsair"],
        BatterySource::HyperXHid => &["hyperx", "hp", "kingston"],
        BatterySource::CompxAtkVxe => &["compx", "atk", "vxe"],
        BatterySource::Keyboard24gHid => &["keyboard24g", "2.4g"],
        BatterySource::GamepadHid => &["gamepad", "sony", "nintendo"],
        BatterySource::XInput => &["xinput", "xbox"],
        BatterySource::Bluetooth | BatterySource::BluetoothGatt => &["bluetooth", "ble"],
        BatterySource::StandardHid => &["hid", "standardhid"],
    }
}

impl ProbePolicy {
    pub(crate) fn has_disabled_token(&self, token: &str) -> bool {
        self.disabled_vendors
            .iter()
            .any(|v| v.trim().eq_ignore_ascii_case(token))
    }

    pub(crate) fn is_source_disabled(&self, source: BatterySource) -> bool {
        if self.listen_only && !source.is_passive() {
            return true;
        }
        if !self.multi_brand_enabled && is_multi_brand_source(source) {
            return true;
        }
        source_vendor_tokens(source)
            .iter()
            .any(|tok| self.has_disabled_token(tok))
    }

    pub(crate) fn allows_source(&self, source: BatterySource) -> bool {
        !self.is_source_disabled(source)
    }

    pub(crate) fn is_vid_disabled(&self, vid: u16, product: &str) -> bool {
        if self.disabled_vendors.is_empty() {
            return false;
        }
        if let Some(tok) = crate::wireless_vendors_ext::vendor_token_for_vid(vid)
            && self.has_disabled_token(tok)
        {
            return true;
        }
        crate::wireless_vendors_ext::is_glorious_device(vid, 0, product)
            && self.has_disabled_token("glorious")
    }
}

pub fn build_corsair_legacy_request(report_len: usize) -> Vec<u8> {
    let len = report_len.max(64);
    let mut packet = vec![0u8; len];
    let offset = usize::from(len == 65);
    packet[offset] = 0xC9;
    packet[offset + 1] = 0x64;
    packet
}

pub fn build_nordic64_request(report_len: usize) -> Vec<u8> {
    let len = if report_len == 65 { 65 } else { 64 };
    let mut packet = vec![0u8; len];
    packet[0] = 0x08;
    packet[1] = COMPX_QUERY_CMD;
    packet[16] = 0x49;
    packet
}

pub fn build_atk1k_feature_request(report_len: usize, report_id_zero: bool) -> Vec<u8> {
    let mut packet = vec![0u8; report_len.max(9)];
    if report_id_zero {
        packet[0] = 0x00;
        packet[1] = 0x82;
    } else {
        packet[0] = 0x82;
    }
    packet
}

pub fn build_keyboard_24g_query(expected_len: usize, buffer_len: usize) -> Vec<u8> {
    if expected_len == COMPX_REPORT_LEN {
        return build_compx_request().to_vec();
    }
    let len = buffer_len.max(64);
    let mut packet = vec![0u8; len];
    let offset = usize::from(len == 65);
    packet[offset] = 0x08;
    packet[offset + 1] = COMPX_QUERY_CMD;
    packet[offset + 16] = 0x49;
    packet
}

pub fn probe_asus_rog(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
) -> Vec<WirelessReading> {
    if !policy.allows_source(BatterySource::AsusRogHid) {
        return Vec::new();
    }
    let budget = Budget::new(900);
    let mut result = Vec::new();
    // Physical identities (not PIDs): two identical ROG mice stay two rows.
    let mut seen_ids = HashSet::new();
    let mut seen_hid_ids = HashSet::new();
    // One pair-list read per receiver names both its keyboard and mouse tiles.
    let mut omni_pairs: HashMap<String, Vec<u16>> = HashMap::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if device.vid != ASUS_VID
            || !matches!(device.usage_page, 0xFF00 | 0xFF01)
            || !matches!(device.input_len, 64 | 65)
            || !matches!(device.output_len, 64 | 65)
            || is_ignored_wired_product(&device.product)
        {
            continue;
        }
        let Some(query) = asus_rog_query(device.pid, &device.path) else {
            continue;
        };
        // An OMNI receiver carries a keyboard and a mouse: each gets its own tile.
        let id = if is_asus_omni_receiver(device.pid) {
            let role = match query {
                AsusRogQuery::Keyboard { .. } => "keyboard",
                AsusRogQuery::Mouse { .. } => "mouse",
            };
            format!("{}:{role}", device.id("rog"))
        } else {
            device.id("rog")
        };
        if seen_ids.contains(&id) {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let request = build_asus_request(query, device.output_len as usize);
        let mut response = vec![0u8; (device.input_len as usize).max(64)];
        let Some(bytes) = session.transact(
            &request,
            &mut response,
            220,
            |pkt| is_asus_reply(query, pkt),
            cancel,
        ) else {
            continue;
        };
        let Some((level, charging)) = parse_asus_rog_reply(query, &response[..bytes]) else {
            continue;
        };
        let paired_model = if is_asus_omni_receiver(device.pid) {
            let paired = omni_pairs
                .entry(device.id("hid"))
                .or_insert_with(|| asus_omni_pair_list(devices, device, cancel));
            asus_omni_model_name(query, paired)
        } else {
            None
        };
        let name = match paired_model {
            Some(model) => model.to_owned(),
            None if device.product.trim().is_empty() => "ASUS ROG Wireless".to_owned(),
            None => device.product.trim().to_owned(),
        };
        seen_ids.insert(id.clone());
        seen_hid_ids.insert(device.id("hid"));
        result.push(reading_with_meta(
            id,
            name,
            percent_01(i32::from(level)),
            true,
            charging,
            BatterySource::AsusRogHid,
            query.device_kind(),
            None,
        ));
    }
    // Standard HID stays available when the vendor exchange answered nothing; a cabled
    // device has no battery tile either way.
    let fallback = probe_standard_hid(devices, cancel, BatterySource::AsusRogHid, |d| {
        d.vid == ASUS_VID && !is_asus_rog_cabled(d.pid) && !seen_hid_ids.contains(&d.id("hid"))
    });
    result.extend(fallback);
    result
}

/// Product ids paired with the OMNI receiver that owns `collection`, read from the receiver's
/// `mi_02&col01` collection. Empty when that collection is missing or does not answer.
fn asus_omni_pair_list(
    devices: &[HidDevice],
    collection: &HidDevice,
    cancel: &AtomicBool,
) -> Vec<u16> {
    let receiver = collection.id("hid");
    let Some(control) = devices.iter().find(|d| {
        d.vid == collection.vid
            && d.pid == collection.pid
            && d.path.to_ascii_lowercase().contains("&mi_02&col01")
            && d.id("hid") == receiver
    }) else {
        return Vec::new();
    };
    let Some(session) = HidSession::open(&control.path, false) else {
        return Vec::new();
    };
    let mut request = vec![0u8; (control.output_len as usize).max(64)];
    request[..ASUS_OMNI_PAIR_LIST_REQUEST.len()].copy_from_slice(&ASUS_OMNI_PAIR_LIST_REQUEST);
    let mut response = vec![0u8; (control.input_len as usize).max(64)];
    session
        .transact(
            &request,
            &mut response,
            220,
            |pkt| !parse_asus_omni_pair_list(pkt).is_empty(),
            cancel,
        )
        .map(|bytes| parse_asus_omni_pair_list(&response[..bytes]))
        .unwrap_or_default()
}

/// Discards input reports already queued on a vendor channel (another app's answers, a
/// previous property) so the next read belongs to the next request.
pub fn drain_input_reports(session: &HidSession, buffer_len: usize) {
    let mut scratch = vec![0u8; buffer_len.max(8)];
    for _ in 0..4 {
        if session.read_report(&mut scratch, 50).is_none() {
            break;
        }
    }
}

/// One Bragi `get property` exchange, correlated by route (`endpoint`) and status.
/// The reply echoes the command but not the property, so the queue is drained first and
/// the answer is read twice: a level is only accepted when two consecutive answers agree.
pub fn bragi_get_property(
    session: &HidSession,
    endpoint: u8,
    property: u16,
    out_len: usize,
    in_len: usize,
    cancel: &AtomicBool,
) -> Option<u16> {
    let mut answers = [None; 2];
    for slot in &mut answers {
        drain_input_reports(session, in_len);
        let request = build_bragi_request(endpoint, property, out_len);
        let mut response = vec![0u8; in_len];
        let len = session.transact(
            &request,
            &mut response,
            220,
            |pkt| is_bragi_reply_for(pkt, endpoint),
            cancel,
        )?;
        *slot = parse_bragi_value(&response[..len], endpoint);
    }
    match answers {
        [Some(a), Some(b)] if a == b => Some(a),
        _ => None,
    }
}

pub fn probe_corsair(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
) -> Vec<WirelessReading> {
    if !policy.allows_source(BatterySource::CorsairHid) {
        return Vec::new();
    }
    let budget = Budget::new(950);
    let mut result = Vec::new();
    let mut seen_ids = HashSet::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if device.vid != CORSAIR_VID
            || !matches!(
                device.usage_page,
                BRAGI_USAGE_PAGE | CORSAIR_LEGACY_USAGE_PAGE
            )
            || !matches!(device.input_len, 64 | 65)
            || !matches!(device.output_len, 64 | 65)
            || is_ignored_wired_product(&device.product)
            || seen_ids.contains(&device.id("hid"))
        {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let out_len = (device.output_len as usize).max(64);
        let in_len = (device.input_len as usize).max(64);
        let name = if device.product.trim().is_empty() {
            "Corsair Wireless".to_owned()
        } else {
            device.product.trim().to_owned()
        };
        let id = device.id("corsair");
        let kind = crate::wireless_vendors_ext::classify_wireless_device_kind(
            device.vid,
            device.pid,
            &name,
            BatterySource::CorsairHid,
            &id,
        );

        if device.usage_page == BRAGI_USAGE_PAGE {
            // Slipstream sub-device (0x09) first, then the directly attached host (0x08).
            for endpoint in [0x09u8, 0x08u8] {
                if budget.expired(cancel) {
                    break;
                }
                let Some(level) = bragi_get_property(
                    &session,
                    endpoint,
                    BRAGI_PROPERTY_LEVEL,
                    out_len,
                    in_len,
                    cancel,
                )
                .and_then(bragi_level_percent) else {
                    continue;
                };
                let charging = bragi_get_property(
                    &session,
                    endpoint,
                    BRAGI_PROPERTY_STATUS,
                    out_len,
                    in_len,
                    cancel,
                )
                .and_then(bragi_charging_state)
                .unwrap_or(false);
                seen_ids.insert(device.id("hid"));
                result.push(reading_with_meta(
                    id.clone(),
                    name.clone(),
                    percent_01(level as i32),
                    true,
                    charging,
                    BatterySource::CorsairHid,
                    kind,
                    None,
                ));
                break;
            }
        } else if device.usage_page == CORSAIR_LEGACY_USAGE_PAGE {
            drain_input_reports(&session, in_len);
            let req = build_corsair_legacy_request(out_len);
            let mut resp = vec![0u8; in_len];
            if let Some(read_len) =
                session.transact(&req, &mut resp, 220, is_corsair_legacy_reply, cancel)
                && let Some(parsed) = parse_corsair_legacy(&resp[..read_len], &id, &name)
            {
                seen_ids.insert(device.id("hid"));
                result.push(reading_with_meta(
                    parsed.id,
                    parsed.name,
                    percent_01(parsed.level),
                    parsed.connected,
                    parsed.charging,
                    BatterySource::CorsairHid,
                    WirelessDeviceKind::Headphones,
                    None,
                ));
            }
        }
    }
    let fallback = probe_standard_hid(devices, cancel, BatterySource::CorsairHid, |d| {
        d.vid == CORSAIR_VID && !seen_ids.contains(&d.id("hid"))
    });
    result.extend(fallback);
    result
}

pub fn probe_hyperx(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
) -> Vec<WirelessReading> {
    use crate::wireless_vendors_ext::{
        HP_HYPERX_VID, KINGSTON_HYPERX_VID, build_hyperx_charging_request,
        build_hyperx_protocol_request, hyperx_profile, is_valid_hyperx_charging_reply,
        is_valid_hyperx_protocol_reply, parse_hyperx_charging_reply, parse_hyperx_protocol,
    };

    if !policy.allows_source(BatterySource::HyperXHid) {
        return Vec::new();
    }
    let budget = Budget::new(950);
    let mut result = Vec::new();
    let mut seen = HashSet::new();

    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !matches!(device.vid, HP_HYPERX_VID | KINGSTON_HYPERX_VID)
            || !matches!(device.usage_page, 0xFF00 | 0xFF13 | 0xFF90 | 0xFFC0)
            || !(20..=65).contains(&device.input_len)
            || !(20..=65).contains(&device.output_len)
            || is_ignored_wired_product(&device.product)
            || seen.contains(&device.id("hid"))
        {
            continue;
        }
        let id = device.id("hyperx");

        if let Some(profile) = hyperx_profile(device.vid, device.pid) {
            let Some(session) = HidSession::open(&device.path, false) else {
                continue;
            };
            let out_len = (device.output_len as usize).max(20);
            let in_len = (device.input_len as usize).max(20);
            drain_input_reports(&session, in_len);
            let request = build_hyperx_protocol_request(profile.protocol, out_len);
            let mut response = vec![0u8; in_len];
            let Some(bytes) = session.transact(
                &request,
                &mut response,
                240,
                |pkt| is_valid_hyperx_protocol_reply(profile.protocol, pkt),
                cancel,
            ) else {
                continue;
            };
            let name = if device.product.trim().is_empty() {
                profile.default_name.to_owned()
            } else {
                device.product.trim().to_owned()
            };
            if let Some(mut parsed) = parse_hyperx_protocol(
                profile.protocol,
                &response[..bytes],
                &id,
                &name,
                profile.device_kind,
            ) {
                // Protocols with a separate charging command (HP Cloud II `03`, Alpha `0C`).
                if let Some(charge_request) =
                    build_hyperx_charging_request(profile.protocol, out_len)
                {
                    let mut charge_response = vec![0u8; in_len];
                    if let Some(len) = session.transact(
                        &charge_request,
                        &mut charge_response,
                        200,
                        |pkt| is_valid_hyperx_charging_reply(profile.protocol, pkt),
                        cancel,
                    ) && let Some(charging) =
                        parse_hyperx_charging_reply(profile.protocol, &charge_response[..len])
                    {
                        parsed.charging = charging;
                    }
                }
                seen.insert(device.id("hid"));
                result.push(reading_with_meta(
                    parsed.id,
                    parsed.name,
                    percent_01(parsed.level),
                    parsed.connected,
                    parsed.charging,
                    BatterySource::HyperXHid,
                    parsed.device_kind,
                    None,
                ));
            }
        } else if let Some(family) = hyperx_family(device.usage_page, device.vid) {
            // Only probe unknown HP/Kingston PIDs when their product string explicitly identifies HyperX.
            let lower = device.product.to_ascii_lowercase();
            if !(lower.contains("hyperx") || lower.contains("cloud") || lower.contains("pulsefire"))
            {
                continue;
            }
            let Some(session) = HidSession::open(&device.path, false) else {
                continue;
            };
            let out_len = (device.output_len as usize).max(64);
            let in_len = (device.input_len as usize).max(64);
            let request = build_hyperx_request(family, out_len);
            let mut response = vec![0u8; in_len];
            if let Some(bytes) = session.transact(
                &request,
                &mut response,
                220,
                |pkt| valid_hyperx(family, pkt),
                cancel,
            ) && let Some(parsed) =
                parse_hyperx(family, &response[..bytes], &id, &device.product)
            {
                let kind = crate::wireless_vendors_ext::classify_wireless_device_kind(
                    device.vid,
                    device.pid,
                    &parsed.name,
                    BatterySource::HyperXHid,
                    &parsed.id,
                );
                seen.insert(device.id("hid"));
                result.push(reading_with_meta(
                    parsed.id,
                    parsed.name,
                    percent_01(parsed.level),
                    parsed.connected,
                    parsed.charging,
                    BatterySource::HyperXHid,
                    kind,
                    None,
                ));
            }
        }
    }

    let fallback = probe_standard_hid(devices, cancel, BatterySource::HyperXHid, |d| {
        matches!(d.vid, HP_HYPERX_VID | KINGSTON_HYPERX_VID)
            && !seen.contains(&d.id("hid"))
            && (hyperx_profile(d.vid, d.pid).is_some()
                || d.product.to_ascii_lowercase().contains("hyperx"))
    });
    result.extend(fallback);
    result
}

pub fn is_verified_keyboard_24g_profile(vid: u16, pid: u16) -> Option<(u16, usize)> {
    match (vid, pid) {
        (0x258A, 0x010C | 0x013C | 0x0152 | 0x00B5) => Some((0xFF00, 64)),
        (0x3554, 0xFA09) => Some((0xFF02, 17)),
        (0x3151, 0x4011 | 0x4015) => Some((0xFF02, 64)),
        _ => None,
    }
}

/// Sends a feature report on one collection and reads the answer as an input report from a
/// sibling collection of the same physical device (vendors that split "command" and
/// "response" across two top-level collections). Returns the first validated input report.
pub fn paired_feature_exchange(
    devices: &[HidDevice],
    owner: &HidDevice,
    request: &[u8],
    input_page: Option<u16>,
    validator: impl Fn(&[u8]) -> bool,
    cancel: &AtomicBool,
) -> Option<Vec<u8>> {
    let physical = owner.id("hid");
    let readers: Vec<(&HidDevice, HidSession)> = devices
        .iter()
        .filter(|d| {
            d.id("hid") == physical
                && d.input_len >= 5
                && input_page.is_none_or(|page| d.usage_page == page)
        })
        .filter_map(|d| HidSession::open_read_only(&d.path).map(|s| (d, s)))
        .collect();
    if readers.is_empty() {
        return None;
    }
    for (reader, session) in &readers {
        drain_input_reports(session, reader.input_len as usize);
    }
    let writer = HidSession::open(&owner.path, true)?;
    if !writer.set_feature(request) {
        return None;
    }
    for _ in 0..3 {
        for (reader, session) in &readers {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let mut buffer = vec![0u8; reader.input_len as usize];
            if let Some(len) = session.read_report(&mut buffer, 120)
                && validator(&buffer[..len])
            {
                buffer.truncate(len);
                return Some(buffer);
            }
        }
    }
    None
}

fn wlmouse_response(
    session: &HidSession,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<[u8; 65]> {
    use crate::wireless_vendors_ext::WLMOUSE_BUSY;

    // One request, with one extra read only when the receiver is waking.
    for attempt in 0..2 {
        let wait = Duration::from_millis(100);
        if cancel.load(Ordering::Relaxed) || Instant::now() + wait >= budget.deadline {
            return None;
        }
        std::thread::sleep(wait);
        let mut reply = [0; 65];
        if budget.expired(cancel) || !session.get_feature(&mut reply) {
            return None;
        }
        if reply[1] != WLMOUSE_BUSY || attempt == 1 {
            return Some(reply);
        }
    }
    None
}

pub(crate) fn wlmouse_shape(device: &HidDevice) -> Result<(), &'static str> {
    if device.vid != crate::wireless_vendors_ext::WLMOUSE_VID {
        Err("vid")
    } else if !matches!(device.usage_page, 0xFFFF | 0xFF00..=0xFF02) {
        Err("usage_page")
    } else if !matches!(device.feature_len, 64 | 65) {
        Err("feature_len")
    } else {
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CompxShape {
    Compx17,
    Atk1k,
    Nordic64,
}

pub(crate) fn compx_shape(device: &HidDevice) -> Result<CompxShape, &'static str> {
    use crate::wireless_vendors_ext::{KEYCHRON_VENDOR_USAGE_PAGE, KEYCHRON_VID};

    if !is_compx_vendor(device.vid) {
        return Err("vid");
    }
    if device.usage_page == 0xFF02
        && usize::from(device.input_len) == COMPX_REPORT_LEN
        && usize::from(device.output_len) == COMPX_REPORT_LEN
    {
        return Ok(CompxShape::Compx17);
    }
    if device.vid == 0x373B && device.pid == 0x10F0 && device.usage_page == 0xFF10 {
        return if device.feature_len >= 9 && device.input_len >= 10 {
            Ok(CompxShape::Atk1k)
        } else {
            Err("atk1k_feature_or_input_len")
        };
    }
    if !(matches!(device.usage_page, 0xFF02 | 0xFF00)
        || (device.vid == KEYCHRON_VID && device.usage_page == KEYCHRON_VENDOR_USAGE_PAGE))
    {
        return Err("usage_page");
    }
    if matches!(device.input_len, 64 | 65) && matches!(device.output_len, 64 | 65) {
        Ok(CompxShape::Nordic64)
    } else {
        Err("input_or_output_len")
    }
}

pub fn probe_compx_and_mice(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
) -> Vec<WirelessReading> {
    use crate::wireless_vendors_ext::{
        ENDGAME_GEAR_FEATURE_USAGE_PAGE, ENDGAME_GEAR_INPUT_USAGE_PAGE, ENDGAME_GEAR_VID,
        FINALMOUSE_VID, NUPHY_VID, ZowieProtocol, build_endgame_gear_feature_request,
        build_endgame_gear_request, build_finalmouse_request, build_glorious_request,
        build_wlmouse_request, build_zowie_dw_feature_request, build_zowie_ec_cw_request,
        build_zowie_request, compx_default_model_name, endgame_gear_model_name,
        finalmouse_model_name, is_endgame_gear_input_frame, is_glorious_device,
        is_glorious_keyboard, is_keychron_keyboard, is_valid_endgame_gear_reply,
        is_valid_finalmouse_reply, is_valid_zowie_reply, parse_endgame_gear_battery_input,
        parse_endgame_gear_link_input, parse_endgame_gear_reply, parse_finalmouse_reply,
        parse_glorious_reply, parse_wlmouse_reply, parse_zowie_reply, zowie_model_name,
        zowie_protocol,
    };

    if !policy.allows_source(BatterySource::CompxAtkVxe) {
        return Vec::new();
    }
    let budget = Budget::new(1000);
    let mut result = Vec::new();
    let mut seen = HashSet::new();

    // Endgame Gear XM2we family: the command is a feature report `08` on the FF02:0002
    // collection, the answer an input report `09` on the FF01 collection of the same device.
    for device in devices.iter().filter(|d| {
        d.vid == ENDGAME_GEAR_VID
            && d.usage_page == ENDGAME_GEAR_FEATURE_USAGE_PAGE
            && d.usage == 0x0002
            && d.feature_len >= 17
    }) {
        if budget.expired(cancel)
            || seen.contains(&device.id("hid"))
            || policy.is_vid_disabled(device.vid, &device.product)
        {
            continue;
        }
        let feat_len = device.feature_len as usize;
        // 0x03 = radio link state; only a linked mouse has a meaningful battery answer.
        let linked = paired_feature_exchange(
            devices,
            device,
            &build_endgame_gear_feature_request(0x03, feat_len),
            Some(ENDGAME_GEAR_INPUT_USAGE_PAGE),
            |pkt| is_endgame_gear_input_frame(pkt, 0x03),
            cancel,
        )
        .and_then(|frame| parse_endgame_gear_link_input(&frame));
        if linked != Some(true) {
            continue;
        }
        let name = if device.product.trim().is_empty() {
            endgame_gear_model_name(device.pid).to_owned()
        } else {
            device.product.trim().to_owned()
        };
        let id = device.id("compx");
        if let Some(parsed) = paired_feature_exchange(
            devices,
            device,
            &build_endgame_gear_feature_request(0x04, feat_len),
            Some(ENDGAME_GEAR_INPUT_USAGE_PAGE),
            |pkt| is_endgame_gear_input_frame(pkt, 0x04),
            cancel,
        )
        .and_then(|frame| parse_endgame_gear_battery_input(&frame, device.pid, &id, &name))
        {
            seen.insert(device.id("hid"));
            result.push(reading_with_meta(
                parsed.id,
                parsed.name,
                percent_01(parsed.level),
                parsed.connected,
                parsed.charging,
                BatterySource::CompxAtkVxe,
                WirelessDeviceKind::Mouse,
                None,
            ));
        }
    }

    let preferred = |d: &&HidDevice| {
        d.usage_page == 0xFFFF && d.usage == 0 && d.feature_len == 65 && wlmouse_shape(d).is_ok()
    };
    for device in devices
        .iter()
        .filter(preferred)
        .chain(devices.iter().filter(|d| !preferred(d)))
    {
        if budget.expired(cancel) {
            break;
        }
        if is_ignored_wired(device.vid, device.pid, &device.product)
            || is_ignored_wired_product(&device.product)
            || policy.is_vid_disabled(device.vid, &device.product)
            || seen.contains(&device.id("hid"))
        {
            continue;
        }
        // Leave dedicated 2.4G / Keychron / NuPhy / GMMK keyboards to Keyboard24gHid.
        if is_verified_keyboard_24g_profile(device.vid, device.pid).is_some()
            || is_keychron_keyboard(device.vid, device.pid, &device.product, device.usage_page)
            || is_glorious_keyboard(device.vid, device.pid, &device.product)
            || device.vid == NUPHY_VID
        {
            continue;
        }

        let id = device.id("compx");

        // 0. WLMouse wireless mice (0x36A7: Beast X / Sword X / Strider / YING / Miao):
        // 65-byte HID Feature Report with command 0x83 at offset 6, battery at offset 8.
        if wlmouse_shape(device).is_ok()
            && let Some(session) = HidSession::open(&device.path, true)
        {
            let req = build_wlmouse_request(65);
            if session.set_feature(&req)
                && let Some(resp) = wlmouse_response(&session, &budget, cancel)
            {
                if matches!(
                    resp[1],
                    crate::wireless_vendors_ext::WLMOUSE_ASLEEP
                        | crate::wireless_vendors_ext::WLMOUSE_BUSY
                ) {
                    seen.insert(device.id("hid"));
                    continue;
                }
                if resp[0] == 0
                    && let Some(parsed) =
                        parse_wlmouse_reply(&resp, device.pid, &id, &device.product)
                {
                    seen.insert(device.id("hid"));
                    result.push(reading_with_meta(
                        parsed.id,
                        parsed.name,
                        percent_01(parsed.level),
                        parsed.connected,
                        parsed.charging,
                        BatterySource::CompxAtkVxe,
                        WirelessDeviceKind::Mouse,
                        None,
                    ));
                    continue;
                }
            }
        }

        // 1. Glorious wireless mice: battery function 0x83 over a 64/65-byte feature report.
        if is_glorious_device(device.vid, device.pid, &device.product)
            && matches!(device.usage_page, 0xFF00..=0xFF02)
            && device.feature_len >= 64
        {
            let Some(session) = HidSession::open(&device.path, true) else {
                continue;
            };
            let feat_len = (device.feature_len as usize).max(65);
            let req = build_glorious_request(feat_len);
            if session.set_feature(&req) {
                unsafe { Sleep(20) };
                let mut resp = vec![0u8; feat_len];
                if session.get_feature(&mut resp)
                    && let Some(parsed) =
                        parse_glorious_reply(&resp, device.vid, device.pid, &id, &device.product)
                {
                    seen.insert(device.id("hid"));
                    result.push(reading_with_meta(
                        parsed.id,
                        parsed.name,
                        percent_01(parsed.level),
                        parsed.connected,
                        parsed.charging,
                        parsed.source,
                        parsed.device_kind,
                        None,
                    ));
                }
            }
            continue;
        }

        // 2. Endgame Gear single-collection models (OP1we, XM2w 4k, OP1w 4k).
        if device.vid == ENDGAME_GEAR_VID
            && matches!(device.usage_page, 0xFF00 | 0xFF02 | 0xFFA0)
            && (matches!(device.input_len, 17 | 64 | 65)
                && matches!(device.output_len, 17 | 64 | 65))
        {
            let Some(session) = HidSession::open(&device.path, false) else {
                continue;
            };
            let out_len = device.output_len as usize;
            let in_len = (device.input_len as usize).max(17);
            let name = if device.product.trim().is_empty() {
                endgame_gear_model_name(device.pid).to_owned()
            } else {
                device.product.trim().to_owned()
            };
            let req = build_endgame_gear_request(out_len);
            let mut resp = vec![0u8; in_len];
            let parsed = session
                .transact(&req, &mut resp, 220, is_valid_endgame_gear_reply, cancel)
                .and_then(|n| parse_endgame_gear_reply(&resp[..n], device.pid, &id, &name));
            if let Some(parsed) = parsed {
                seen.insert(device.id("hid"));
                result.push(reading_with_meta(
                    parsed.id,
                    parsed.name,
                    percent_01(parsed.level),
                    parsed.connected,
                    parsed.charging,
                    BatterySource::CompxAtkVxe,
                    WirelessDeviceKind::Mouse,
                    None,
                ));
            }
            continue;
        }

        // 3. Finalmouse (0x361D: UltralightX receiver `04` command -> `05` answer).
        if device.vid == FINALMOUSE_VID
            && matches!(device.usage_page, 0xFF00..=0xFF02)
            && matches!(device.input_len, 64 | 65)
            && matches!(device.output_len, 64 | 65)
        {
            let Some(session) = HidSession::open(&device.path, false) else {
                continue;
            };
            let out_len = (device.output_len as usize).max(64);
            let in_len = (device.input_len as usize).max(64);
            let name = if device.product.trim().is_empty() {
                finalmouse_model_name(device.pid).to_owned()
            } else {
                device.product.trim().to_owned()
            };
            drain_input_reports(&session, in_len);
            let req = build_finalmouse_request(out_len);
            let mut resp = vec![0u8; in_len];
            if let Some(bytes) =
                session.transact(&req, &mut resp, 220, is_valid_finalmouse_reply, cancel)
                && let Some(parsed) = parse_finalmouse_reply(&resp[..bytes], device.pid, &id, &name)
            {
                seen.insert(device.id("hid"));
                result.push(reading_with_meta(
                    parsed.id,
                    parsed.name,
                    percent_01(parsed.level),
                    parsed.connected,
                    parsed.charging,
                    BatterySource::CompxAtkVxe,
                    WirelessDeviceKind::Mouse,
                    None,
                ));
            }
            continue;
        }

        // 4. ZOWIE / BenQ (0x3057, 0x1EA7 and the documented 0x04A5 receivers).
        if let Some(protocol) = zowie_protocol(device.vid, device.pid, &device.product)
            && matches!(device.usage_page, 0xFF00 | 0xFF01 | 0xFF02 | 0xFFA0)
        {
            let name = if device.product.trim().is_empty() {
                zowie_model_name(device.vid, device.pid).to_owned()
            } else {
                device.product.trim().to_owned()
            };
            let reply = match protocol {
                ZowieProtocol::U2Dw if device.feature_len >= 3 => paired_feature_exchange(
                    devices,
                    device,
                    &build_zowie_dw_feature_request(device.feature_len as usize),
                    None,
                    is_valid_zowie_reply,
                    cancel,
                ),
                ZowieProtocol::EcCw | ZowieProtocol::Legacy
                    if matches!(device.input_len, 64 | 65)
                        && matches!(device.output_len, 64 | 65) =>
                {
                    HidSession::open(&device.path, false).and_then(|session| {
                        let out_len = (device.output_len as usize).max(64);
                        let in_len = (device.input_len as usize).max(64);
                        drain_input_reports(&session, in_len);
                        let req = if protocol == ZowieProtocol::EcCw {
                            build_zowie_ec_cw_request(out_len)
                        } else {
                            build_zowie_request(out_len)
                        };
                        let mut resp = vec![0u8; in_len];
                        session
                            .transact(&req, &mut resp, 220, is_valid_zowie_reply, cancel)
                            .map(|bytes| resp[..bytes].to_vec())
                    })
                }
                _ => None,
            };
            if let Some(reply) = reply
                && let Some(parsed) = parse_zowie_reply(&reply, device.vid, device.pid, &id, &name)
            {
                seen.insert(device.id("hid"));
                result.push(reading_with_meta(
                    parsed.id,
                    parsed.name,
                    percent_01(parsed.level),
                    parsed.connected,
                    parsed.charging,
                    BatterySource::CompxAtkVxe,
                    WirelessDeviceKind::Mouse,
                    None,
                ));
            }
            continue;
        }

        // 5. All COMPX_VENDORS (ATK / VXE / VGN / MCHOSE / Scyrox / WLMouse / Lamzu / Ninjutso / Ajazz / Attack Shark / Darmoshark / Zaopin / Incott / Keychron / Dareu / Rapoo)
        let Ok(shape) = compx_shape(device) else {
            continue;
        };
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let name = if device.product.trim().is_empty() {
            compx_default_model_name(device.vid, device.pid).to_owned()
        } else {
            device.product.trim().to_owned()
        };

        let parsed = if shape == CompxShape::Compx17 {
            let req = build_compx_request();
            let mut resp = [0u8; COMPX_REPORT_LEN];
            session
                .transact(
                    &req,
                    &mut resp,
                    250,
                    |pkt| pkt.len() >= 10 && pkt[0] == 0x08 && pkt[1] == COMPX_QUERY_CMD,
                    cancel,
                )
                .and_then(|bytes| parse_compx17(&resp[..bytes], &id, &name))
        } else if shape == CompxShape::Atk1k {
            let feat_len = (device.feature_len as usize).max(9);
            let sent = session.set_feature(&build_atk1k_feature_request(feat_len, true))
                || session.set_feature(&build_atk1k_feature_request(feat_len, false));
            if sent {
                let in_len = (device.input_len as usize).max(65);
                let mut resp = vec![0u8; in_len];
                let mut found = None;
                for _ in 0..4 {
                    if budget.expired(cancel) {
                        break;
                    }
                    let Some(bytes) = session.read_report(&mut resp, 250) else {
                        break;
                    };
                    if let Some(reading) = parse_atk1k(&resp[..bytes], &id, &name) {
                        found = Some(reading);
                        break;
                    }
                }
                found
            } else {
                None
            }
        } else {
            let out_len = (device.output_len as usize).max(64);
            let in_len = (device.input_len as usize).max(64);
            let req = build_nordic64_request(out_len);
            let mut resp = vec![0u8; in_len];
            session
                .transact(
                    &req,
                    &mut resp,
                    250,
                    |pkt| {
                        let r = normalize_nordic(pkt);
                        (r.len() >= 10 && r[0] == 0x08 && r[1] == COMPX_QUERY_CMD)
                            || (r.len() >= 9 && r[0] == COMPX_QUERY_CMD)
                    },
                    cancel,
                )
                .and_then(|bytes| parse_compx_nordic(&resp[..bytes], &id, &name))
        };

        if let Some(parsed) = parsed {
            let kind = crate::wireless_vendors_ext::classify_wireless_device_kind(
                device.vid,
                device.pid,
                &parsed.name,
                BatterySource::CompxAtkVxe,
                &parsed.id,
            );
            seen.insert(device.id("hid"));
            result.push(reading_with_meta(
                parsed.id,
                parsed.name,
                percent_01(parsed.level),
                parsed.connected,
                parsed.charging,
                BatterySource::CompxAtkVxe,
                kind,
                None,
            ));
        }
    }
    result
}

pub fn probe_keyboard_24g(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
) -> Vec<WirelessReading> {
    use crate::wireless_vendors_ext::{
        NUPHY_VID, build_glorious_request, build_nuphy_request, is_glorious_keyboard,
        is_valid_nuphy_reply, keyboard_24g_default_name, nuphy_model_name, parse_glorious_reply,
        parse_nuphy_reply,
    };

    if !policy.allows_source(BatterySource::Keyboard24gHid) {
        return Vec::new();
    }
    let budget = Budget::new(950);
    let mut result = Vec::new();
    let mut seen = HashSet::new();

    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if is_ignored_wired(device.vid, device.pid, &device.product)
            || is_ignored_wired_product(&device.product)
            || policy.is_vid_disabled(device.vid, &device.product)
            || seen.contains(&device.id("hid"))
        {
            continue;
        }

        let id = device.id("kbd24g");

        // 2. Glorious GMMK Wireless keyboards (0x320F)
        if is_glorious_keyboard(device.vid, device.pid, &device.product)
            && matches!(device.usage_page, 0xFF00..=0xFF02)
            && device.feature_len >= 64
        {
            let Some(session) = HidSession::open(&device.path, true) else {
                continue;
            };
            let feat_len = (device.feature_len as usize).max(65);
            let req = build_glorious_request(feat_len);
            if session.set_feature(&req) {
                unsafe { Sleep(20) };
                let mut resp = vec![0u8; feat_len];
                if session.get_feature(&mut resp)
                    && let Some(parsed) =
                        parse_glorious_reply(&resp, device.vid, device.pid, &id, &device.product)
                {
                    seen.insert(device.id("hid"));
                    result.push(reading_with_meta(
                        parsed.id,
                        parsed.name,
                        percent_01(parsed.level),
                        parsed.connected,
                        parsed.charging,
                        BatterySource::Keyboard24gHid,
                        WirelessDeviceKind::Keyboard,
                        None,
                    ));
                }
            }
            continue;
        }

        // 2b. NuPhy 2.4G Wireless Keyboards (0x19F5: Air75 V2 / Halo75 V2 / NuPhyIO)
        if device.vid == NUPHY_VID
            && matches!(device.usage_page, 0xFF00..=0xFF60 | 0x0001)
            && matches!(device.input_len, 64 | 65)
            && matches!(device.output_len, 64 | 65)
        {
            let Some(session) = HidSession::open(&device.path, false) else {
                continue;
            };
            let out_len = (device.output_len as usize).max(64);
            let in_len = (device.input_len as usize).max(64);
            let req = build_nuphy_request(out_len);
            let mut resp = vec![0u8; in_len];
            let name = if device.product.trim().is_empty() {
                nuphy_model_name(device.pid).to_owned()
            } else {
                device.product.trim().to_owned()
            };
            if let Some(bytes) =
                session.transact(&req, &mut resp, 240, is_valid_nuphy_reply, cancel)
                && let Some(parsed) = parse_nuphy_reply(&resp[..bytes], device.pid, &id, &name)
            {
                seen.insert(device.id("hid"));
                result.push(reading_with_meta(
                    parsed.id,
                    parsed.name,
                    percent_01(parsed.level),
                    parsed.connected,
                    parsed.charging,
                    BatterySource::Keyboard24gHid,
                    WirelessDeviceKind::Keyboard,
                    None,
                ));
            }
            continue;
        }

        // 3. Verified 2.4G keyboards: AULA F75/F99, Weikav NUT75, Royal Kludge, Compx FA09, MonsGeek, Akko
        let Some((required_page, expected_len)) =
            is_verified_keyboard_24g_profile(device.vid, device.pid)
        else {
            continue;
        };
        if device.usage_page != required_page {
            continue;
        }
        let len_ok = if expected_len == COMPX_REPORT_LEN {
            device.input_len as usize == COMPX_REPORT_LEN
                && device.output_len as usize == COMPX_REPORT_LEN
        } else {
            matches!(device.input_len, 64 | 65) && matches!(device.output_len, 64 | 65)
        };
        if !len_ok {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let out_len = (device.output_len as usize).max(expected_len);
        let in_len = (device.input_len as usize).max(expected_len);
        let req = build_keyboard_24g_query(expected_len, out_len);
        let mut resp = vec![0u8; in_len];
        let Some(bytes) = session.transact(
            &req,
            &mut resp,
            240,
            |pkt| {
                if expected_len == COMPX_REPORT_LEN {
                    pkt.len() >= 10 && pkt[0] == 0x08 && pkt[1] == COMPX_QUERY_CMD
                } else {
                    let p = normalize_keyboard_24g_framing(pkt);
                    (p.len() >= 10 && p[0] == 0x08 && p[1] == COMPX_QUERY_CMD)
                        || (p.len() >= 9 && p[0] == COMPX_QUERY_CMD)
                        || (p.len() >= 3 && p[0] == 0x83 && p[1] <= 1)
                }
            },
            cancel,
        ) else {
            continue;
        };
        let name = if device.product.trim().is_empty() {
            keyboard_24g_default_name(device.vid, device.pid).to_owned()
        } else {
            device.product.trim().to_owned()
        };
        if let Some(parsed) = parse_keyboard_24g(&resp[..bytes], expected_len, &id, &name) {
            seen.insert(device.id("hid"));
            result.push(reading_with_meta(
                parsed.id,
                parsed.name,
                percent_01(parsed.level),
                parsed.connected,
                parsed.charging,
                BatterySource::Keyboard24gHid,
                WirelessDeviceKind::Keyboard,
                None,
            ));
        }
    }

    let fallback = probe_standard_hid(devices, cancel, BatterySource::Keyboard24gHid, |d| {
        if seen.contains(&d.id("hid")) {
            return false;
        }
        let lower = d.product.to_ascii_lowercase();
        (lower.contains("2.4g") || lower.contains("2,4g"))
            && (lower.contains("keyboard") || lower.contains("klavye"))
    });
    result.extend(fallback);
    result
}

pub fn default_gamepad_name(vid: u16, pid: u16) -> &'static str {
    match (vid, pid) {
        (0x054C, 0x0CE6) => "DualSense Wireless Controller",
        (0x054C, 0x0DF2) => "DualSense Edge Wireless Controller",
        (0x054C, 0x05C4 | 0x09CC) => "DUALSHOCK 4 Wireless Controller",
        (0x057E, 0x2009) => "Switch Pro Controller",
        _ => "Wireless Controller",
    }
}

pub fn is_supported_gamepad_pid(vid: u16, pid: u16) -> bool {
    matches!(
        (vid, pid),
        (0x054C, 0x0CE6 | 0x0DF2 | 0x05C4 | 0x09CC) | (0x057E, 0x2009)
    )
}

pub fn probe_gamepad_hid(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
) -> Vec<WirelessReading> {
    if !policy.allows_source(BatterySource::GamepadHid) {
        return Vec::new();
    }
    let budget = Budget::new(800);
    let mut result = Vec::new();
    let mut seen = HashSet::new();

    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_supported_gamepad_pid(device.vid, device.pid)
            || device.usage_page != 0x0001
            || !matches!(device.usage, 0x0004 | 0x0005)
            || device.input_len < 16
            || policy.is_vid_disabled(device.vid, &device.product)
            || seen.contains(&device.id("hid"))
        {
            continue;
        }
        // Strictly read-only HID access (safe even in listen_only mode).
        let Some(session) = HidSession::open_read_only(&device.path)
            .or_else(|| HidSession::open(&device.path, true))
        else {
            continue;
        };
        let in_len = device.input_len as usize;
        let id = device.id("gamepad");
        let name = if device.product.trim().is_empty() {
            default_gamepad_name(device.vid, device.pid).to_owned()
        } else {
            device.product.trim().to_owned()
        };

        let mut buffer = vec![0u8; in_len];
        let mut parsed = session
            .read_report(&mut buffer, 120)
            .and_then(|bytes| parse_gamepad(device.vid, device.pid, &buffer[..bytes], &id, &name));

        // DualSense / DS4 over Bluetooth may start in short 0x01 mode until a read-only
        // calibration feature (0x05) or explicit 0x31 / 0x11 input report is queried.
        if parsed.is_none() && device.vid == 0x054C {
            let feat_len = (device.feature_len as usize).max(41);
            if feat_len <= 128 {
                let mut cal = vec![0u8; feat_len];
                cal[0] = 0x05;
                let _ = session.get_feature(&mut cal);
            }
            if parsed.is_none()
                && let Some(bytes) = session.read_report(&mut buffer, 120)
            {
                parsed = parse_gamepad(device.vid, device.pid, &buffer[..bytes], &id, &name);
            }
        }

        if let Some(parsed) = parsed {
            seen.insert(device.id("hid"));
            result.push(reading_with_meta(
                parsed.id,
                parsed.name,
                percent_01(parsed.level),
                parsed.connected,
                parsed.charging,
                BatterySource::GamepadHid,
                WirelessDeviceKind::Gamepad,
                None,
            ));
        }
    }

    let fallback = probe_standard_hid(devices, cancel, BatterySource::GamepadHid, |d| {
        d.usage_page == 0x0001 && matches!(d.usage, 0x0004 | 0x0005) && !seen.contains(&d.id("hid"))
    });
    result.extend(fallback);
    result
}

pub fn probe_vendor_hid(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    source: BatterySource,
    policy: &ProbePolicy,
) -> Vec<WirelessReading> {
    if !policy.allows_source(source) {
        return Vec::new();
    }
    match source {
        BatterySource::AsusRogHid => probe_asus_rog(devices, cancel, policy),
        BatterySource::CorsairHid => probe_corsair(devices, cancel, policy),
        BatterySource::HyperXHid => probe_hyperx(devices, cancel, policy),
        BatterySource::CompxAtkVxe => probe_compx_and_mice(devices, cancel, policy),
        BatterySource::Keyboard24gHid => probe_keyboard_24g(devices, cancel, policy),
        BatterySource::GamepadHid => probe_gamepad_hid(devices, cancel, policy),
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// Toplayıcı: anlık görüntü, izole thread'ler, dedup, 30 dk stale önbellek
// ---------------------------------------------------------------------------
