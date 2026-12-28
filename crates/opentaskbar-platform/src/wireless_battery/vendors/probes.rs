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
    const MAX_COREPROPS_BYTES: usize = 64 * 1024;
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    if std::io::Read::read_to_end(
        &mut std::io::Read::take(file, MAX_COREPROPS_BYTES as u64 + 1),
        &mut bytes,
    )
    .is_err()
        || bytes.len() > MAX_COREPROPS_BYTES
    {
        return Vec::new();
    }
    let Ok(json) = String::from_utf8(bytes) else {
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
    let len = report_len.max(2);
    let mut packet = vec![0u8; len];
    packet[0] = 0xC9;
    packet[1] = 0x64;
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
    probe_asus_rog_impl(devices, cancel, policy)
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
    let mut seen_ids = HashSet::new();
    let mut result = probe_corsair_mice_and_keyboards(devices, cancel, &budget, &mut seen_ids);
    for device in corsair_select_candidates(devices) {
        if budget.expired(cancel) {
            break;
        }
        let hid_id = device.id("hid");
        if seen_ids.contains(&hid_id)
            || is_corsair_bragi_v1_pid(device.pid)
            || is_corsair_slipstream_v2_pid(device.pid)
            || is_corsair_compx_pid(device.pid)
        {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let id = device.id("corsair");

        if let Some(profile) = corsair_headset_profile(device.pid) {
            let name = if device.product.trim().is_empty() {
                profile.default_name.to_owned()
            } else {
                device.product.trim().to_owned()
            };
            match profile.protocol {
                CorsairHeadsetProtocol::LegacyVoid => {
                    let out_len = (device.output_len as usize).max(2);
                    let in_len = (device.input_len as usize).max(5);
                    drain_input_reports(&session, in_len);
                    let req = build_corsair_legacy_request(out_len);
                    let mut resp = vec![0u8; in_len];
                    let timeout = budget.remaining_ms().min(250);
                    if timeout >= 40
                        && let Some(read_len) = session.transact_bounded(
                            &req,
                            &mut resp,
                            timeout,
                            6,
                            is_corsair_legacy_reply,
                            cancel,
                        )
                    {
                        seen_ids.insert(hid_id);
                        if let Some(parsed) = parse_corsair_legacy(&resp[..read_len], &id, &name) {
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
                CorsairHeadsetProtocol::BragiHeadset {
                    routes,
                    wired,
                    value_32bit,
                    ..
                } => {
                    let out_len = (device.output_len as usize).max(64);
                    let in_len = (device.input_len as usize).max(64);
                    for &route in routes {
                        if budget.expired(cancel) {
                            break;
                        }
                        drain_input_reports(&session, in_len);
                        let level_req =
                            build_bragi_headset_request(route, BRAGI_PROPERTY_LEVEL, out_len);
                        let mut level_resp = vec![0u8; in_len];
                        let timeout = budget.remaining_ms().min(450);
                        if timeout < 40 {
                            break;
                        }
                        let Some(level_len) = session.transact_bounded(
                            &level_req,
                            &mut level_resp,
                            timeout,
                            6,
                            |pkt| is_bragi_headset_reply(pkt, route),
                            cancel,
                        ) else {
                            continue;
                        };
                        let Some((raw_level, level_prefix)) =
                            parse_bragi_headset_value(&level_resp[..level_len], route, value_32bit)
                        else {
                            continue;
                        };
                        let Some(level) =
                            u16::try_from(raw_level).ok().and_then(bragi_level_percent)
                        else {
                            continue;
                        };
                        let status_timeout = budget.remaining_ms().min(450);
                        let status_req =
                            build_bragi_headset_request(route, BRAGI_PROPERTY_STATUS, out_len);
                        let mut status_resp = vec![0u8; in_len];
                        let charging = !budget.expired(cancel)
                            && status_timeout >= 40
                            && session
                                .transact_bounded(
                                    &status_req,
                                    &mut status_resp,
                                    status_timeout,
                                    6,
                                    |pkt| is_bragi_headset_charge_reply(pkt, route, &level_prefix),
                                    cancel,
                                )
                                .and_then(|len| {
                                    parse_bragi_headset_value(
                                        &status_resp[..len],
                                        route,
                                        value_32bit,
                                    )
                                })
                                .and_then(|(raw, _)| u16::try_from(raw).ok())
                                .and_then(bragi_charging_state)
                                .unwrap_or(false);
                        seen_ids.insert(hid_id);
                        // On a wireless receiver, raw 0 without charging means the headset is off.
                        if !wired && raw_level == 0 && !charging {
                            break;
                        }
                        result.push(reading_with_meta(
                            id.clone(),
                            name.clone(),
                            percent_01(level as i32),
                            true,
                            charging,
                            BatterySource::CorsairHid,
                            WirelessDeviceKind::Headphones,
                            None,
                        ));
                        break;
                    }
                }
            }
            continue;
        }

        if device.usage_page != CORSAIR_LEGACY_USAGE_PAGE {
            continue;
        }
        // Unlisted legacy 0xFFC5 Corsair headsets fallback.
        let out_len = (device.output_len as usize).max(64);
        let in_len = (device.input_len as usize).max(64);
        let name = if device.product.trim().is_empty() {
            "Corsair Wireless".to_owned()
        } else {
            device.product.trim().to_owned()
        };
        drain_input_reports(&session, in_len);
        let req = build_corsair_legacy_request(out_len);
        let mut resp = vec![0u8; in_len];
        if let Some(read_len) =
            session.transact(&req, &mut resp, 220, is_corsair_legacy_reply, cancel)
            && let Some(parsed) = parse_corsair_legacy(&resp[..read_len], &id, &name)
        {
            seen_ids.insert(hid_id);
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
    let fallback = probe_standard_hid(devices, cancel, BatterySource::CorsairHid, |d| {
        d.vid == CORSAIR_VID
            && d.pid != CORSAIR_DARK_CORE_PRO_SE_CABLE_DEFERRED_PID
            && corsair_headset_profile(d.pid).is_none()
            && !is_corsair_bragi_v1_pid(d.pid)
            && !is_corsair_slipstream_v2_pid(d.pid)
            && !is_corsair_compx_pid(d.pid)
            && !mice::reserved(d)
            && !seen_ids.contains(&d.id("hid"))
    });
    result.extend(fallback);
    result
}

#[derive(Clone, Debug)]
struct HyperXFlight2State {
    level: Option<u8>,
    charging: bool,
    power_on: bool,
    updated_at: Instant,
}

static HYPERX_STINGER2_GATES: OnceLock<
    Mutex<HashMap<String, crate::wireless_vendors_ext::Stinger2PollGate>>,
> = OnceLock::new();
static HYPERX_FLIGHT2_STATES: OnceLock<Mutex<HashMap<String, HyperXFlight2State>>> =
    OnceLock::new();

fn sleep_cancellable(ms: u64, budget: &Budget, cancel: &AtomicBool) -> bool {
    let deadline = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < deadline {
        if budget.expired(cancel) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    !budget.expired(cancel)
}

pub fn probe_hyperx(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
) -> Vec<WirelessReading> {
    use crate::wireless_vendors_ext::{
        HP_HYPERX_VID, HyperXCloudIIISPush, HyperXDeviceProtocol, HyperXFlight2Event,
        KINGSTON_HYPERX_VID, Stinger2PollGate, build_hyperx_charging_request,
        build_hyperx_instant_pair_slot_request, build_hyperx_link_request,
        build_hyperx_protocol_request, hyperx_collection_match, hyperx_instant_pair_child_info,
        hyperx_profile, is_hyperx_stinger_core_ps_retry_pid, is_hyperx_stinger_core_stale,
        is_valid_hyperx_charging_reply, is_valid_hyperx_link_reply, is_valid_hyperx_protocol_reply,
        parse_hyperx_charging_reply, parse_hyperx_cloud3s_event, parse_hyperx_flight2_event,
        parse_hyperx_instant_pair_slot_battery, parse_hyperx_instant_pair_table,
        parse_hyperx_link_reply, parse_hyperx_protocol,
    };

    if !policy.allows_source(BatterySource::HyperXHid) {
        return Vec::new();
    }
    let budget = Budget::new(950);
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    let present_hid_ids: HashSet<String> = devices
        .iter()
        .filter(|d| matches!(d.vid, HP_HYPERX_VID | KINGSTON_HYPERX_VID))
        .map(|d| d.id("hid"))
        .collect();
    if let Ok(mut states) = HYPERX_FLIGHT2_STATES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
    {
        states.retain(|key, state| {
            present_hid_ids.contains(key) && state.updated_at.elapsed() <= Duration::from_secs(3600)
        });
    }
    if let Ok(mut gates) = HYPERX_STINGER2_GATES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
    {
        gates.retain(|key, _| present_hid_ids.contains(key));
    }

    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if is_ignored_wired_product(&device.product) {
            continue;
        }
        let hid_id = device.id("hid");
        if seen.contains(&hid_id) {
            continue;
        }
        let Ok(profile) = hyperx_collection_match(
            device.vid,
            device.pid,
            device.usage_page,
            device.usage,
            device.input_len,
            device.output_len,
            device.feature_len,
        ) else {
            continue;
        };
        let id = device.id("hyperx");
        let name = if device.product.trim().is_empty() {
            profile.default_name.to_owned()
        } else {
            device.product.trim().to_owned()
        };

        match profile.protocol {
            HyperXDeviceProtocol::CloudFlight2 => {
                // Passive read-only listener: never send any output or feature report.
                let Some(session) = HidSession::open_read_only(&device.path) else {
                    continue;
                };
                seen.insert(hid_id.clone());
                let in_len = (device.input_len as usize).max(64);
                let mut buffer = vec![0u8; in_len];
                let listen_deadline = Instant::now()
                    + Duration::from_millis(u64::from(budget.remaining_ms().min(220)));
                let mut observed_level = None;
                let mut observed_charging = None;
                let mut observed_power = None;
                for _ in 0..64 {
                    if budget.expired(cancel) || Instant::now() >= listen_deadline {
                        break;
                    }
                    let rem = listen_deadline
                        .saturating_duration_since(Instant::now())
                        .as_millis()
                        .min(100) as u32;
                    let Some(bytes) = session.read_report(&mut buffer, rem.max(50)) else {
                        break;
                    };
                    match parse_hyperx_flight2_event(&buffer[..bytes]) {
                        Some(HyperXFlight2Event::Battery(lvl)) => {
                            observed_level = Some(lvl);
                            observed_power = Some(true);
                        }
                        Some(HyperXFlight2Event::Charging(chg)) => {
                            observed_charging = Some(chg);
                        }
                        Some(HyperXFlight2Event::Power(on)) => {
                            observed_power = Some(on);
                            if !on {
                                observed_level = None;
                            }
                        }
                        Some(HyperXFlight2Event::Heartbeat) | None => {}
                    }
                }
                let now = Instant::now();
                let maybe_reading = {
                    let mut states = HYPERX_FLIGHT2_STATES
                        .get_or_init(|| Mutex::new(HashMap::new()))
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let state = states.entry(hid_id).or_insert_with(|| HyperXFlight2State {
                        level: None,
                        charging: false,
                        power_on: true,
                        updated_at: now,
                    });
                    if let Some(on) = observed_power {
                        state.power_on = on;
                        state.updated_at = now;
                        if !on {
                            state.level = None;
                            state.charging = false;
                        }
                    }
                    if let Some(chg) = observed_charging {
                        state.charging = chg;
                        state.updated_at = now;
                    }
                    if let Some(lvl) = observed_level {
                        state.level = Some(lvl);
                        state.power_on = true;
                        state.updated_at = now;
                    }
                    let reading = if state.power_on
                        && state.updated_at.elapsed() <= Duration::from_secs(3600)
                    {
                        state.level.map(|level| (level, state.charging))
                    } else {
                        None
                    };
                    drop(states);
                    reading
                };
                if let Some((level, charging)) = maybe_reading {
                    result.push(reading_with_meta(
                        id,
                        name,
                        percent_01(i32::from(level)),
                        true,
                        charging,
                        BatterySource::HyperXHid,
                        profile.device_kind,
                        None,
                    ));
                }
            }
            HyperXDeviceProtocol::InstantPair => {
                // Open FFA0 read-only first, then FF90 for writes + fallback reads.
                let Some(ffa0) = devices
                    .iter()
                    .find(|d| d.id("hid") == hid_id && d.usage_page == 0xFFA0 && d.input_len >= 27)
                else {
                    continue;
                };
                let Some(ff90) = devices
                    .iter()
                    .find(|d| d.id("hid") == hid_id && d.usage_page == 0xFF90 && d.output_len >= 2)
                else {
                    continue;
                };
                seen.insert(hid_id);
                let Some(read_session) = HidSession::open_read_only(&ffa0.path) else {
                    continue;
                };
                let Some(write_session) = HidSession::open(&ff90.path, false) else {
                    continue;
                };
                let out_len = (ff90.output_len as usize).max(2);
                let ffa0_in = (ffa0.input_len as usize).max(27);
                let ff90_in = (ff90.input_len as usize).max(4);
                let table_req = build_hyperx_protocol_request(profile.protocol, out_len);
                if !write_session.write_report(&table_req, 150)
                    && !write_session.set_output_report(&table_req)
                {
                    continue;
                }
                let listen_dual =
                    |deadline: Instant, validator: &dyn Fn(&[u8]) -> bool| -> Option<Vec<u8>> {
                        let mut buf_a0 = vec![0u8; ffa0_in];
                        let mut buf_90 = vec![0u8; ff90_in];
                        for _ in 0..12 {
                            if budget.expired(cancel) || Instant::now() >= deadline {
                                return None;
                            }
                            if let Some(n) = read_session.read_report(&mut buf_a0, 80)
                                && validator(&buf_a0[..n])
                            {
                                return Some(buf_a0[..n].to_vec());
                            }
                            if budget.expired(cancel) || Instant::now() >= deadline {
                                return None;
                            }
                            if ff90.input_len >= 4
                                && let Some(n) = write_session.read_report(&mut buf_90, 50)
                                && validator(&buf_90[..n])
                            {
                                return Some(buf_90[..n].to_vec());
                            }
                        }
                        None
                    };
                let table_deadline = Instant::now()
                    + Duration::from_millis(u64::from(budget.remaining_ms().min(450)));
                let Some(table_raw) = listen_dual(table_deadline, &|pkt| {
                    parse_hyperx_instant_pair_table(pkt).is_some()
                }) else {
                    continue;
                };
                let Some(slots) = parse_hyperx_instant_pair_table(&table_raw) else {
                    continue;
                };
                for slot in slots {
                    if budget.expired(cancel) {
                        break;
                    }
                    let Some(slot_req) = build_hyperx_instant_pair_slot_request(slot.slot, out_len)
                    else {
                        continue;
                    };
                    if !write_session.write_report(&slot_req, 120)
                        && !write_session.set_output_report(&slot_req)
                    {
                        continue;
                    }
                    let slot_deadline = Instant::now()
                        + Duration::from_millis(u64::from(budget.remaining_ms().min(200)));
                    let Some(slot_raw) = listen_dual(slot_deadline, &|pkt| {
                        parse_hyperx_instant_pair_slot_battery(slot.slot, pkt).is_some()
                    }) else {
                        continue;
                    };
                    let Some((level, charging)) =
                        parse_hyperx_instant_pair_slot_battery(slot.slot, &slot_raw)
                    else {
                        continue;
                    };
                    let (child_name, child_kind) =
                        hyperx_instant_pair_child_info(slot.vendor_id, slot.product_id);
                    result.push(reading_with_meta(
                        format!("{id}:slot{}", slot.slot),
                        child_name.to_owned(),
                        percent_01(i32::from(level)),
                        true,
                        charging,
                        BatterySource::HyperXHid,
                        child_kind,
                        None,
                    ));
                }
            }
            HyperXDeviceProtocol::StingerCoreFeature => {
                let Some(session) = HidSession::open(&device.path, true) else {
                    continue;
                };
                let feat_len = (device.feature_len as usize).clamp(20, 128);
                let Some(link_req) = build_hyperx_link_request(profile.protocol, feat_len) else {
                    continue;
                };
                if !session.set_feature(&link_req) {
                    continue;
                }
                if !sleep_cancellable(20, &budget, cancel) {
                    break;
                }
                let retries = if is_hyperx_stinger_core_ps_retry_pid(device.vid, device.pid) {
                    10
                } else {
                    3
                };
                let mut link_buf = vec![0u8; feat_len];
                let mut link_state = None;
                for _ in 0..retries {
                    if budget.expired(cancel) {
                        break;
                    }
                    link_buf.fill(0);
                    link_buf[0] = 0xFF;
                    if !session.get_feature(&mut link_buf) {
                        break;
                    }
                    if is_hyperx_stinger_core_stale(&link_buf) {
                        if !sleep_cancellable(20, &budget, cancel) {
                            break;
                        }
                        continue;
                    }
                    link_state = parse_hyperx_link_reply(profile.protocol, &link_buf);
                    if link_state.is_some() {
                        break;
                    }
                    if !sleep_cancellable(20, &budget, cancel) {
                        break;
                    }
                }
                let Some(online) = link_state else {
                    continue;
                };
                seen.insert(hid_id);
                if !online || budget.expired(cancel) {
                    continue;
                }
                let bat_req = build_hyperx_protocol_request(profile.protocol, feat_len);
                if !session.set_feature(&bat_req) {
                    continue;
                }
                if !sleep_cancellable(20, &budget, cancel) {
                    break;
                }
                let mut bat_buf = vec![0u8; feat_len];
                for _ in 0..5 {
                    if budget.expired(cancel) {
                        break;
                    }
                    bat_buf.fill(0);
                    bat_buf[0] = 0xFF;
                    if !session.get_feature(&mut bat_buf) {
                        break;
                    }
                    if bat_buf == link_buf || is_hyperx_stinger_core_stale(&bat_buf) {
                        if !sleep_cancellable(20, &budget, cancel) {
                            break;
                        }
                        continue;
                    }
                    if let Some(parsed) = parse_hyperx_protocol(
                        profile.protocol,
                        &bat_buf,
                        &id,
                        &name,
                        profile.device_kind,
                    ) {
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
                        break;
                    }
                }
            }
            HyperXDeviceProtocol::HpCloudIIIS => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let out_len = (device.output_len as usize).max(64);
                let in_len = (device.input_len as usize).max(7);
                drain_input_reports(&session, in_len);
                let request = build_hyperx_protocol_request(profile.protocol, out_len);
                let timeout = budget.remaining_ms().min(700);
                if timeout < 40 {
                    continue;
                }
                if !session.write_report(&request, timeout) && !session.set_output_report(&request)
                {
                    continue;
                }
                let mut response = vec![0u8; in_len];
                let mut event_charging = None;
                let mut event_power_off = false;
                let start = Instant::now();
                let mut matched_len = None;
                for _ in 0..64 {
                    if budget.expired(cancel) {
                        break;
                    }
                    let rem =
                        timeout
                            .saturating_sub(
                                start.elapsed().as_millis().min(u128::from(u32::MAX)) as u32
                            )
                            .min(budget.remaining_ms());
                    if rem < 40 {
                        break;
                    }
                    let read_start = Instant::now();
                    let Some(bytes) = session.read_report(&mut response, rem) else {
                        if read_start.elapsed().as_millis() < 40 || rem <= 300 {
                            break;
                        }
                        continue;
                    };
                    if let Some(evt) = parse_hyperx_cloud3s_event(&response[..bytes]) {
                        match evt {
                            HyperXCloudIIISPush::Charging(chg) => event_charging = Some(chg),
                            HyperXCloudIIISPush::Power(on) => event_power_off = !on,
                        }
                        continue;
                    }
                    if is_valid_hyperx_protocol_reply(profile.protocol, &response[..bytes]) {
                        matched_len = Some(bytes);
                        break;
                    }
                }
                let Some(bytes) = matched_len else {
                    continue;
                };
                seen.insert(hid_id);
                if event_power_off {
                    continue;
                }
                if let Some(mut parsed) = parse_hyperx_protocol(
                    profile.protocol,
                    &response[..bytes],
                    &id,
                    &name,
                    profile.device_kind,
                ) {
                    if let Some(chg) = event_charging {
                        parsed.charging = chg;
                    }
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
            }
            _ => {
                // Cloud Stinger 2 (03F0:0D93): enforce 60 s minimum interval and exponential
                // backoff on timeout so frequent queries never destabilize the dongle.
                let is_stinger2 = device.vid == HP_HYPERX_VID && device.pid == 0x0D93;
                if is_stinger2 {
                    let now = Instant::now();
                    let gated = {
                        let mut gates = HYPERX_STINGER2_GATES
                            .get_or_init(|| Mutex::new(HashMap::new()))
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        let gate = gates
                            .entry(hid_id.clone())
                            .or_insert_with(|| Stinger2PollGate::new(now));
                        let cached = if gate.is_due(now) {
                            None
                        } else {
                            Some(gate.last_reading.clone())
                        };
                        drop(gates);
                        cached
                    };
                    if let Some(cached) = gated {
                        seen.insert(hid_id);
                        if let Some(cached) = cached {
                            result.push(reading_with_meta(
                                cached.id,
                                cached.name,
                                percent_01(cached.level),
                                cached.connected,
                                cached.charging,
                                BatterySource::HyperXHid,
                                cached.device_kind,
                                None,
                            ));
                        }
                        continue;
                    }
                }

                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let out_len = (device.output_len as usize).max(20);
                let in_len = (device.input_len as usize).max(8);
                drain_input_reports(&session, in_len);

                // Link check first for protocols that support one (Cloud II HP, Alpha, Alpha 2).
                if let Some(link_req) = build_hyperx_link_request(profile.protocol, out_len) {
                    let mut link_resp = vec![0u8; in_len];
                    let link_timeout = budget.remaining_ms().min(200);
                    let link_reads = if profile.protocol == HyperXDeviceProtocol::CloudAlpha2 {
                        16
                    } else {
                        4
                    };
                    if let Some(len) = session.transact_bounded(
                        &link_req,
                        &mut link_resp,
                        link_timeout,
                        link_reads,
                        |pkt| is_valid_hyperx_link_reply(profile.protocol, pkt),
                        cancel,
                    ) && let Some(online) =
                        parse_hyperx_link_reply(profile.protocol, &link_resp[..len])
                    {
                        if !online {
                            seen.insert(hid_id.clone());
                            if is_stinger2 {
                                let mut gates = HYPERX_STINGER2_GATES
                                    .get_or_init(|| Mutex::new(HashMap::new()))
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                gates
                                    .entry(hid_id)
                                    .or_insert_with(|| Stinger2PollGate::new(Instant::now()))
                                    .record_success(Instant::now(), None);
                            }
                            continue;
                        }
                    } else if matches!(
                        profile.protocol,
                        HyperXDeviceProtocol::CloudAlpha | HyperXDeviceProtocol::CloudAlpha2
                    ) || is_stinger2
                    {
                        if is_stinger2 {
                            let mut gates = HYPERX_STINGER2_GATES
                                .get_or_init(|| Mutex::new(HashMap::new()))
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            gates
                                .entry(hid_id)
                                .or_insert_with(|| Stinger2PollGate::new(Instant::now()))
                                .record_timeout(Instant::now());
                        }
                        continue;
                    }
                }

                let request = build_hyperx_protocol_request(profile.protocol, out_len);
                let mut response = vec![0u8; in_len];
                let (timeout_ms, max_reads) = match profile.protocol {
                    HyperXDeviceProtocol::HpCloudHeadset64 => (budget.remaining_ms().min(700), 16),
                    HyperXDeviceProtocol::CloudAlpha2 => (budget.remaining_ms().min(700), 32),
                    _ => (budget.remaining_ms().min(240), 4),
                };
                if timeout_ms < 40 {
                    continue;
                }
                let bytes = if profile.protocol == HyperXDeviceProtocol::HpCloudHeadset64 {
                    // Cloud III / II Core: try WriteFile -> SetOutputReport -> SetFeature fallback.
                    let sent = session.write_report(&request, timeout_ms)
                        || session.set_output_report(&request)
                        || session.set_feature(&request);
                    if sent {
                        read_until_valid(
                            &mut response,
                            timeout_ms,
                            max_reads,
                            |buf, rem| session.read_report(buf, rem),
                            |pkt| is_valid_hyperx_protocol_reply(profile.protocol, pkt),
                            cancel,
                        )
                    } else {
                        None
                    }
                } else {
                    session.transact_bounded(
                        &request,
                        &mut response,
                        timeout_ms,
                        max_reads,
                        |pkt| is_valid_hyperx_protocol_reply(profile.protocol, pkt),
                        cancel,
                    )
                };
                let Some(bytes) = bytes else {
                    if is_stinger2 {
                        let mut gates = HYPERX_STINGER2_GATES
                            .get_or_init(|| Mutex::new(HashMap::new()))
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        gates
                            .entry(hid_id)
                            .or_insert_with(|| Stinger2PollGate::new(Instant::now()))
                            .record_timeout(Instant::now());
                    }
                    continue;
                };
                if let Some(mut parsed) = parse_hyperx_protocol(
                    profile.protocol,
                    &response[..bytes],
                    &id,
                    &name,
                    profile.device_kind,
                ) {
                    if let Some(charge_request) =
                        build_hyperx_charging_request(profile.protocol, out_len)
                        && !budget.expired(cancel)
                    {
                        let mut charge_response = vec![0u8; in_len];
                        if let Some(len) = session.transact(
                            &charge_request,
                            &mut charge_response,
                            budget.remaining_ms().min(200),
                            |pkt| is_valid_hyperx_charging_reply(profile.protocol, pkt),
                            cancel,
                        ) && let Some(charging) =
                            parse_hyperx_charging_reply(profile.protocol, &charge_response[..len])
                        {
                            parsed.charging = charging;
                        }
                    }
                    seen.insert(hid_id.clone());
                    if is_stinger2 {
                        let mut gates = HYPERX_STINGER2_GATES
                            .get_or_init(|| Mutex::new(HashMap::new()))
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        gates
                            .entry(hid_id)
                            .or_insert_with(|| Stinger2PollGate::new(Instant::now()))
                            .record_success(Instant::now(), Some(parsed.clone()));
                    }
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

    Nordic64,
}

pub(crate) fn compx_shape(device: &HidDevice) -> Result<CompxShape, &'static str> {
    if mice::reserved(device) {
        return Err("profile");
    }
    if !is_compx_vendor(device.vid) || is_phase2_reserved_collection(device) {
        return Err("vid");
    }
    // Only preserve the existing WLMouse fallback outside the exact catalog.
    if device.vid != crate::wireless_vendors_ext::WLMOUSE_VID {
        return Err("pid");
    }
    if device.usage_page == 0xFF02
        && device.usage == 2
        && usize::from(device.input_len) == COMPX_REPORT_LEN
        && usize::from(device.output_len) == COMPX_REPORT_LEN
    {
        return Ok(CompxShape::Compx17);
    }
    if !matches!(device.usage_page, 0xFF02 | 0xFF00) {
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
        NUPHY_VID, build_wlmouse_request, compx_default_model_name, is_glorious_keyboard,
        is_keychron_keyboard, parse_wlmouse_reply,
    };

    if !policy.allows_source(BatterySource::CompxAtkVxe) {
        return Vec::new();
    }
    let budget = Budget::new(1000);
    let mut result = Vec::new();
    let mut seen = HashSet::new();

    mice::probe(devices, policy, &budget, cancel, &mut result);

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
        // Leave dedicated 2.4G / BY 20B / Rongyuan / Phase 2 / Keychron / NuPhy / GMMK devices to Keyboard24gHid.
        if is_verified_keyboard_24g_profile(device.vid, device.pid).is_some()
            || is_by_20b_keyboard_collection(device)
            || is_rongyuan_phase1_pid(device.vid, device.pid)
            || is_phase2_reserved_collection(device)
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
        build_glorious_request, is_glorious_keyboard, keyboard_24g_default_name,
        parse_glorious_reply,
    };

    if !policy.allows_source(BatterySource::Keyboard24gHid) {
        return Vec::new();
    }
    let budget = Budget::new(950);
    let mut seen = HashSet::new();
    let eligible: Vec<HidDevice> = devices
        .iter()
        .filter(|d| {
            !is_ignored_wired(d.vid, d.pid, &d.product)
                && !is_ignored_wired_product(&d.product)
                && !policy.is_vid_disabled(d.vid, &d.product)
        })
        .cloned()
        .collect();
    let mut result = probe_by20_keyboards(&eligible, cancel, &budget, &mut seen);
    result.extend(probe_rongyuan_4011(&eligible, cancel, &budget, &mut seen));
    result.extend(probe_nuphy_keyboards(&eligible, cancel, &budget, &mut seen));
    result.extend(probe_phase2_keyboards(
        &eligible, cancel, &budget, &mut seen,
    ));

    for device in &eligible {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }

        let id = device.id("kbd24g");

        // 2. Glorious GMMK Wireless keyboards (0x320F, product-gated for 0x5088 per Bug GL1)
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

        // 3. Verified 2.4G keyboards (Sinowealth 0x258A)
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
    if is_playstation_pid(vid, pid) {
        return playstation_default_name(pid);
    }
    if is_nintendo_pid(vid, pid) {
        return nintendo_default_name(pid);
    }
    "Wireless Controller"
}

pub fn is_supported_gamepad_pid(vid: u16, pid: u16) -> bool {
    is_playstation_pid(vid, pid) || is_nintendo_pid(vid, pid)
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
    let mut seen = HashSet::new();
    let mut result = probe_playstation_hid(devices, cancel, policy, &budget, &mut seen, |d| {
        HidSession::open_read_only(&d.path)
    });
    result.extend(probe_nintendo_hid(
        devices,
        cancel,
        policy,
        &budget,
        &mut seen,
        |d| HidSession::open_read_only(&d.path),
    ));
    result.extend(probe_phase2_controllers(
        devices, cancel, policy, &budget, &mut seen,
    ));

    let fallback = probe_standard_hid(devices, cancel, BatterySource::GamepadHid, |d| {
        d.usage_page == 0x0001
            && matches!(d.usage, 0x0004 | 0x0005)
            && !is_playstation_bluetooth(d)
            && !is_nintendo_bluetooth(d)
            && !seen.contains(&d.id("hid"))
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
