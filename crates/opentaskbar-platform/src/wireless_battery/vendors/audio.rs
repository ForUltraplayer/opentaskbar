#![allow(
    clippy::cast_lossless,
    clippy::map_unwrap_or,
    clippy::redundant_closure_for_method_calls
)]
use crate::wireless_battery::vendors::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SsProtocol {
    /// Nova Pro base station: report id `0x06`, `06 B0`; level is a 0..=8 step code.
    NovaPro,
    /// Nova 7 / 7X / 7P / 3P / 3X (Gen 1): `00 B0`, reply `B0 <conn 03> <step 0..4> <charging>`.
    Nova7,
    /// Nova 7 Gen 2 family (`0x2258`, `0x227E`): same frame, byte 2 is a direct percentage.
    NovaDirect,
    /// Nova 5 / 5X: `00 B0`, reply `B0 <offline 02> _ <percent> <charging>`.
    Nova5,
    /// Arctis 7+ / 7P+ / 7X+ / 7+ Destiny: `00 B0`, reply `B0 <offline 01> <step 0..4> <charging>`.
    Arctis7Plus,
    /// Arctis 1 / 7 (2017-2019): report id `0x06`, `06 18`, reply `06 18 <percent>`.
    ArctisLegacy,
    /// Arctis 9: `00 20`, reply byte 3 = raw `0x64..=0x9A` level, byte 4 = charging.
    Arctis9,
    /// Arctis Pro Wireless base: `40 AA`, reply `40 AA <headset 0..4> <spare 0..4>`.
    ArctisPro,
    Mouse,
    Keyboard,
}

pub struct SsParsed {
    pub(crate) level: f32,
    pub(crate) charging: bool,
    pub(crate) connected: bool,
    pub(crate) spare: Option<f32>,
}

pub fn ss_protocol_for_pid(pid: u16) -> Option<SsProtocol> {
    match pid {
        0x12E0 | 0x12E2 | 0x12E5 | 0x12E6 => Some(SsProtocol::NovaPro),
        0x2258 | 0x227E => Some(SsProtocol::NovaDirect),
        0x2202 | 0x2204 | 0x2206 | 0x2208 | 0x220A | 0x223A | 0x225A | 0x2266 | 0x226A => {
            Some(SsProtocol::Nova7)
        }
        0x220E | 0x2212 | 0x2216 | 0x2236 => Some(SsProtocol::Arctis7Plus),
        0x2232 | 0x2234 | 0x223E | 0x2240 | 0x2242 => Some(SsProtocol::Nova5),
        0x12B3 | 0x12B6 | 0x1260 | 0x12AD | 0x12D5 | 0x12D7 => Some(SsProtocol::ArctisLegacy),
        0x12C2 => Some(SsProtocol::Arctis9),
        0x1290 => Some(SsProtocol::ArctisPro),
        0x1624 | 0x1626 | 0x162C | 0x162E | 0x1630 => Some(SsProtocol::Keyboard),
        0x1838 | 0x183A | 0x1852 | 0x1854 | 0x1858 | 0x185A | 0x185E | 0x1860 | 0x1842 | 0x1848
        | 0x1830 | 0x1832 | 0x172B => Some(SsProtocol::Mouse),
        _ => None,
    }
}

pub fn ss_default_name(pid: u16) -> &'static str {
    match pid {
        0x12E0 | 0x12E2 | 0x12E5 | 0x12E6 => "Arctis Nova Pro Wireless",
        0x2258 | 0x227E => "Arctis Nova 7 Wireless Gen 2",
        0x2202 | 0x2204 | 0x2206 | 0x2208 | 0x220A | 0x223A | 0x225A => "Arctis Nova 7 Wireless",
        0x2266 => "Arctis Nova 3P Wireless",
        0x226A => "Arctis Nova 3X Wireless",
        0x2232 | 0x2234 | 0x223E | 0x2240 | 0x2242 => "Arctis Nova 5 Wireless",
        0x2236 => "Arctis 7+ Destiny Wireless",
        0x12B3 | 0x12B6 => "Arctis 1 Wireless",
        0x220E | 0x2212 | 0x2216 => "Arctis 7+ Wireless",
        0x1260 | 0x12AD | 0x12D5 | 0x12D7 => "Arctis 7 Wireless",
        0x12C2 => "Arctis 9 Wireless",
        0x1290 => "Arctis Pro Wireless",
        0x1624 | 0x1626 => "Apex Pro Mini Wireless",
        0x162C | 0x162E | 0x1630 => "Apex Pro TKL Wireless",
        0x1838 | 0x183A | 0x1852 | 0x1854 => "Aerox 3 Wireless",
        0x1858 | 0x185A => "Aerox 5 Wireless",
        0x185E | 0x1860 => "Aerox 9 Wireless",
        0x1842 => "Prime Wireless",
        0x1848 => "Prime Mini Wireless",
        0x1830 | 0x1832 => "Rival 3 Wireless",
        0x172B => "Rival 650 Wireless",
        _ => "SteelSeries Wireless",
    }
}

pub fn ss_device_kind(protocol: SsProtocol) -> WirelessDeviceKind {
    match protocol {
        SsProtocol::Mouse => WirelessDeviceKind::Mouse,
        SsProtocol::Keyboard => WirelessDeviceKind::Keyboard,
        SsProtocol::NovaPro
        | SsProtocol::Nova7
        | SsProtocol::NovaDirect
        | SsProtocol::Nova5
        | SsProtocol::Arctis7Plus
        | SsProtocol::ArctisLegacy
        | SsProtocol::Arctis9
        | SsProtocol::ArctisPro => WirelessDeviceKind::Headphones,
    }
}

/// Protocols whose request starts with the report id `0x00` followed by the command byte.
pub fn ss_uses_report_id_zero(protocol: SsProtocol) -> bool {
    matches!(
        protocol,
        SsProtocol::Nova7
            | SsProtocol::NovaDirect
            | SsProtocol::Nova5
            | SsProtocol::Arctis7Plus
            | SsProtocol::Arctis9
    )
}

/// First payload byte the reply echoes (after the Windows report-id byte).
pub fn ss_echo(protocol: SsProtocol) -> Option<u8> {
    match protocol {
        SsProtocol::Nova7
        | SsProtocol::NovaDirect
        | SsProtocol::Nova5
        | SsProtocol::Arctis7Plus => Some(0xB0),
        SsProtocol::NovaPro => None,
        SsProtocol::ArctisLegacy => Some(0x06),
        SsProtocol::Arctis9 => Some(0xAA),
        SsProtocol::ArctisPro => Some(0x40),
        SsProtocol::Mouse | SsProtocol::Keyboard => Some(0xD2),
    }
}

/// Strips the Windows report-id byte: 65-byte reads (64-byte report + id `0x00`) always,
/// shorter reads only when a `0x00` precedes the protocol's echo byte.
pub fn ss_payload(protocol: SsProtocol, raw: &[u8]) -> &[u8] {
    if raw.is_empty() {
        return raw;
    }
    if protocol == SsProtocol::NovaPro {
        // Report id 0x06/0x07 is part of the echo (`06 B0`).
        return if raw.len() >= 3 && raw[0] == 0 && matches!(raw[1], 0x06 | 0x07) {
            &raw[1..]
        } else {
            raw
        };
    }
    if raw[0] == 0x00
        && (raw.len() == 65 || ss_echo(protocol).is_some_and(|e| raw.get(1) == Some(&e)))
    {
        &raw[1..]
    } else {
        raw
    }
}

/// `prepend_zero` only applies to protocols whose first request byte is itself a report id
/// (`06 18`, `40 AA`, `D2`): on devices without numbered reports Windows wants a leading 0.
pub fn ss_build_request(protocol: SsProtocol, report_len: usize, prepend_zero: bool) -> Vec<u8> {
    let length = report_len.max(8);
    let mut buffer = vec![0u8; length];
    let offset = usize::from(prepend_zero);
    match protocol {
        SsProtocol::NovaPro => {
            buffer[0] = 0x06;
            buffer[1] = 0xB0;
        }
        SsProtocol::Nova7
        | SsProtocol::NovaDirect
        | SsProtocol::Nova5
        | SsProtocol::Arctis7Plus => {
            buffer[0] = 0x00;
            buffer[1] = 0xB0;
        }
        SsProtocol::Arctis9 => {
            buffer[0] = 0x00;
            buffer[1] = 0x20;
        }
        SsProtocol::ArctisLegacy => {
            buffer[offset] = 0x06;
            buffer[offset + 1] = 0x18;
        }
        SsProtocol::ArctisPro => {
            buffer[offset] = 0x40;
            buffer[offset + 1] = 0xAA;
        }
        SsProtocol::Mouse | SsProtocol::Keyboard => buffer[offset] = 0xD2,
    }
    buffer
}

pub fn ss_valid_packet(protocol: SsProtocol, raw: &[u8]) -> bool {
    let payload = ss_payload(protocol, raw);
    match protocol {
        SsProtocol::NovaPro => {
            payload.len() >= 16 && matches!(payload[0], 0x06 | 0x07) && payload[1] == 0xB0
        }
        SsProtocol::Nova7 | SsProtocol::NovaDirect => {
            payload.len() >= 4 && payload[0] == 0xB0 && payload[1] != 0x00
        }
        SsProtocol::Arctis7Plus => {
            payload.len() >= 4 && payload[0] == 0xB0 && matches!(payload[1], 0x01..=0x03)
        }
        SsProtocol::Nova5 => {
            payload.len() >= 5 && payload[0] == 0xB0 && matches!(payload[1], 0x01..=0x03)
        }
        SsProtocol::ArctisLegacy => payload.len() >= 4 && payload[0] == 0x06 && payload[1] == 0x18,
        SsProtocol::Arctis9 => {
            payload.len() >= 5
                && payload[0] == 0xAA
                && matches!(payload[1], 0x00 | 0x01)
                && (payload[1] == 0x00 || (0x64..=0x9A).contains(&payload[3]))
                && payload[4] <= 1
        }
        SsProtocol::ArctisPro => payload.len() >= 4 && payload[0] == 0x40 && payload[1] == 0xAA,
        SsProtocol::Mouse | SsProtocol::Keyboard => payload.len() >= 3 && payload[0] == 0xD2,
    }
}

pub fn ss_scale8(step: i32) -> f32 {
    percent_01((step.clamp(0, 8) * 100 / 8).max(0))
}

pub fn ss_scale4(step: i32) -> f32 {
    percent_01((step.clamp(0, 4) * 100 / 4).max(0))
}

pub fn ss_parse(protocol: SsProtocol, raw: &[u8]) -> Option<SsParsed> {
    if !ss_valid_packet(protocol, raw) {
        return None;
    }
    let reply = ss_payload(protocol, raw);
    match protocol {
        SsProtocol::NovaPro => {
            let headset = i32::from(reply[6]);
            let spare = reply[7];
            let status = reply[15];
            if headset > 8 || !matches!(status, 0x01 | 0x02 | 0x08) {
                return None;
            }
            Some(SsParsed {
                level: ss_scale8(headset),
                charging: status == 0x02,
                connected: matches!(status, 0x02 | 0x08),
                spare: (spare <= 8).then(|| ss_scale8(i32::from(spare))),
            })
        }
        SsProtocol::Nova7 | SsProtocol::NovaDirect => {
            let raw_level = i32::from(reply[2]);
            let level = if protocol == SsProtocol::NovaDirect {
                if raw_level > 100 {
                    return None;
                }
                percent_01(raw_level)
            } else {
                if raw_level > 4 {
                    return None;
                }
                ss_scale4(raw_level)
            };
            Some(SsParsed {
                level,
                charging: reply[3] == 0x01,
                connected: reply[1] == 0x03,
                spare: None,
            })
        }
        SsProtocol::Arctis7Plus => {
            let connected = match reply[1] {
                0x02 | 0x03 => true,
                0x01 => false,
                _ => return None,
            };
            let step = i32::from(reply[2]);
            if step > 4 {
                return None;
            }
            Some(SsParsed {
                level: ss_scale4(step),
                charging: reply[3] == 0x01,
                connected,
                spare: None,
            })
        }
        SsProtocol::Nova5 => {
            let connected = match reply[1] {
                0x01 | 0x03 => true,
                0x02 => false,
                _ => return None,
            };
            let level = i32::from(reply[3]);
            if level > 100 {
                return None;
            }
            Some(SsParsed {
                level: percent_01(level),
                charging: reply[4] == 0x01,
                connected,
                spare: None,
            })
        }
        SsProtocol::ArctisLegacy => {
            let level = i32::from(reply[2]);
            // Level 0 is what the dongle reports while the headset is off.
            if level == 0 || level > 100 {
                return None;
            }
            Some(SsParsed {
                level: percent_01(level),
                charging: false,
                connected: true,
                spare: None,
            })
        }
        SsProtocol::Arctis9 => {
            if reply[1] != 0x01 {
                return Some(SsParsed {
                    level: 0.0,
                    charging: false,
                    connected: false,
                    spare: None,
                });
            }
            let raw_level = i32::from(reply[3]);
            if !(0x64..=0x9A).contains(&raw_level) {
                return None;
            }
            let percent = ((raw_level - 0x64) * 100 + (0x9A - 0x64) / 2) / (0x9A - 0x64);
            Some(SsParsed {
                level: percent_01(percent.clamp(0, 100)),
                charging: reply[4] == 0x01,
                connected: true,
                spare: None,
            })
        }
        SsProtocol::ArctisPro => {
            let headset = i32::from(reply[2]);
            if headset > 4 {
                return None;
            }
            let spare = reply[3];
            Some(SsParsed {
                // Step 0 is a genuine "critical" headset level, not a disconnect.
                level: ss_scale4(headset),
                charging: false,
                connected: true,
                spare: (spare <= 4).then(|| ss_scale4(i32::from(spare))),
            })
        }
        SsProtocol::Mouse | SsProtocol::Keyboard => {
            let raw = reply[1];
            let level = i32::from(raw & 0x7F);
            if level == 0 || level > 100 {
                return None;
            }
            Some(SsParsed {
                level: percent_01(level),
                charging: raw & 0x80 != 0,
                connected: true,
                spare: None,
            })
        }
    }
}

// ---------------------------------------------------------------------------
// Sağlayıcı 1: XInput (xinput1_4.dll, dinamik yükleme)
// ---------------------------------------------------------------------------

pub fn read_hid_capacity(
    device: &HidDevice,
    session: &HidSession,
    cap: &BatteryValueCap,
) -> Option<(f32, bool)> {
    let report_len = if cap.is_feature {
        device.feature_len.max(2)
    } else {
        device.input_len.max(2)
    };
    if !(2..=512).contains(&report_len) {
        return None;
    }
    let mut buffer = vec![0u8; report_len as usize];
    buffer[0] = cap.report_id;
    let read_ok = if cap.is_feature {
        session.get_feature(&mut buffer)
    } else {
        session.get_input_report(&mut buffer)
    };
    if !read_ok {
        return None;
    }
    // Descriptor extraction is mandatory: when `HidP_GetUsageValue` fails the cap is
    // skipped (the caller tries the next suitable cap) instead of guessing a byte.
    let (percent, _) = session
        .extract_usage_value(
            cap.is_feature,
            cap.usage_page,
            cap.link_collection,
            cap.usage,
            &buffer,
        )
        .and_then(|value| direct_byte_report(value, cap))?;
    // Prefer the Battery System `Charging` flag; `ACPresent` is only a fallback hint.
    let mut charge_caps: Vec<&BatteryValueCap> = device
        .battery_caps
        .iter()
        .filter(|c| {
            is_charging_cap(c) && c.is_feature == cap.is_feature && c.report_id == cap.report_id
        })
        .collect();
    charge_caps.sort_by_key(|c| u8::from(c.usage_page != 0x0085));
    let charging = charge_caps.iter().find_map(|charge_cap| {
        session
            .extract_usage_value(
                charge_cap.is_feature,
                charge_cap.usage_page,
                charge_cap.link_collection,
                charge_cap.usage,
                &buffer,
            )
            .map(|value| value != 0)
    });
    Some((percent_01(percent), charging.unwrap_or(false)))
}

pub fn probe_standard_hid(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    source: BatterySource,
    filter: impl Fn(&HidDevice) -> bool,
) -> Vec<WirelessReading> {
    let mut result = Vec::new();
    // One reading per physical device: the several HID collections of one device share
    // the container identity, while two devices with the same VID/PID do not.
    let mut seen = HashSet::new();
    let container_meta = hid_container_metadata(devices);
    for device in devices {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if !filter(device) || is_ignored_wired_product(&device.product) {
            continue;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        if !device.battery_caps.iter().any(is_capacity_cap) {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, true) else {
            continue;
        };
        let Some((level, charging)) = device
            .battery_caps
            .iter()
            .filter(|cap| is_capacity_cap(cap))
            .find_map(|cap| read_hid_capacity(device, &session, cap))
        else {
            continue;
        };
        let name = if device.product.trim().is_empty() {
            format!("HID Wireless ({:04X}:{:04X})", device.vid, device.pid)
        } else {
            device.product.trim().to_owned()
        };
        let prefix = match source {
            BatterySource::AsusRogHid => "rog",
            BatterySource::CorsairHid => "corsair",
            BatterySource::HyperXHid => "hyperx",
            BatterySource::GamepadHid => "gamepad",
            BatterySource::CompxAtkVxe => "compx",
            BatterySource::Keyboard24gHid => "keyboard24g",
            _ => "hid",
        };
        let id = device.id(prefix);
        let usage_hint =
            crate::wireless_vendors_ext::classify_hid_usage(device.usage_page, device.usage)
                .map(|_| (device.usage_page, device.usage))
                .or_else(|| {
                    let key = device.container.trim().to_ascii_uppercase();
                    container_meta.get(&key).and_then(|meta| meta.usage)
                });
        let hints = crate::wireless_vendors_ext::DeviceClassificationHints {
            hid_usage: usage_hint,
            ..Default::default()
        };
        let kind = crate::wireless_vendors_ext::classify_wireless_device_kind_with_hints(
            device.vid, device.pid, &name, source, &id, hints,
        );
        seen.insert(device.id("hid"));
        result.push(reading_with_meta(
            id, name, level, true, charging, source, kind, None,
        ));
    }
    result
}

// ---------------------------------------------------------------------------
// Sağlayıcı 3: Logitech HID++ 2.0
// ---------------------------------------------------------------------------

pub fn probe_steelseries(devices: &[HidDevice], cancel: &AtomicBool) -> Vec<WirelessReading> {
    let budget = Budget::new(1000);
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        // 0xFF43:0x0202 is the original (2017) Arctis 7 control collection.
        if device.vid != 0x1038
            || !matches!(device.usage_page, 0xFFC0 | 0xFF00 | 0xFF02 | 0xFF43)
            || !(8..=65).contains(&device.input_len)
            || !(8..=65).contains(&device.output_len)
        {
            continue;
        }
        let Some(protocol) = ss_protocol_for_pid(device.pid) else {
            continue;
        };
        if device.usage_page == 0xFF43
            && (protocol != SsProtocol::ArctisLegacy || device.usage != 0x0202)
        {
            continue;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let out_len = device.output_len as usize;
        let in_len = (device.input_len as usize).max(8);
        let try_query = |prepend_zero: bool| {
            drain_input_reports(&session, in_len);
            let request = ss_build_request(protocol, out_len, prepend_zero);
            let mut response = vec![0u8; in_len];
            session
                .transact(
                    &request,
                    &mut response,
                    250,
                    |packet| ss_valid_packet(protocol, packet),
                    cancel,
                )
                .and_then(|len| ss_parse(protocol, &response[..len]))
        };
        // `00 B0` / `00 20` already lead with report id 0; the other commands are tried as a
        // numbered report first and with a leading report id 0 second.
        let parsed = if ss_uses_report_id_zero(protocol) || protocol == SsProtocol::NovaPro {
            try_query(false)
        } else {
            try_query(false).or_else(|| try_query(true))
        };
        let Some(parsed) = parsed else { continue };
        if !parsed.connected {
            continue;
        }
        let name = if device.product.trim().is_empty() {
            ss_default_name(device.pid).to_owned()
        } else {
            device.product.trim().to_owned()
        };
        seen.insert(device.id("hid"));
        result.push(reading_with_meta(
            device.id("steelseries"),
            name,
            parsed.level,
            parsed.connected,
            parsed.charging,
            BatterySource::SteelSeriesHid,
            ss_device_kind(protocol),
            parsed.spare,
        ));
    }
    result
}

// ---------------------------------------------------------------------------
// Sağlayıcı 6: BLE GATT (WinRT yerine kayıt defteri önbelleği fallback'i)
// ---------------------------------------------------------------------------

pub const ASUS_VID: u16 = 0x0B05;
pub const ASUS_CMD_CATEGORY: u8 = 0x12;
pub const ASUS_CMD_GET_BATTERY: u8 = 0x07;
/// Keyboard power query; mice answer battery on [`ASUS_CMD_GET_BATTERY`] instead.
pub const ASUS_CMD_GET_KEYBOARD_POWER: u8 = 0x01;

/// ROG OMNI receivers: one dongle carries a keyboard and a mouse on separate collections.
const ASUS_OMNI_RECEIVER_PIDS: [u16; 2] = [0x1ACE, 0x1AD0];
/// Wireless-capable ROG products enumerate under these PIDs only while their USB cable is
/// attached. A cabled device is charging, not running on battery, so it gets no tile.
const ASUS_ROG_CABLED_PIDS: [u16; 20] = [
    0x1846, 0x1847, 0x185B, 0x1877, 0x1898, 0x18E1, 0x1910, 0x1958, 0x1A03, 0x1A88, 0x1A92, 0x1B63,
    0x1B67, 0x1C69, 0x1C7F, 0x1C8F, // mice
    0x1A83, 0x1C24, 0x1B3F, 0x1CEF, // Azoth, Azoth X, Azoth Extreme, Azoth Extreme SE
];
/// Keyboard-only wireless dongles (Azoth, Azoth X).
const ASUS_ROG_KEYBOARD_DONGLE_PIDS: [u16; 2] = [0x1A85, 0x1C25];

/// How one ROG vendor interface is asked for its battery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsusRogQuery {
    Mouse { report_id: u8 },
    Keyboard { report_id: u8 },
}

impl AsusRogQuery {
    fn report_id(self) -> u8 {
        match self {
            Self::Mouse { report_id } | Self::Keyboard { report_id } => report_id,
        }
    }

    fn command(self) -> u8 {
        match self {
            Self::Mouse { .. } => ASUS_CMD_GET_BATTERY,
            Self::Keyboard { .. } => ASUS_CMD_GET_KEYBOARD_POWER,
        }
    }

    pub fn device_kind(self) -> WirelessDeviceKind {
        match self {
            Self::Mouse { .. } => WirelessDeviceKind::Mouse,
            Self::Keyboard { .. } => WirelessDeviceKind::Keyboard,
        }
    }
}

pub fn is_asus_rog_cabled(pid: u16) -> bool {
    ASUS_ROG_CABLED_PIDS.contains(&pid)
}

pub fn is_asus_omni_receiver(pid: u16) -> bool {
    ASUS_OMNI_RECEIVER_PIDS.contains(&pid)
}

/// Picks the battery query for a ROG vendor interface; `None` means it has no battery to show
/// (a cabled device, or an OMNI receiver collection that carries no peripheral).
pub fn asus_rog_query(pid: u16, device_path: &str) -> Option<AsusRogQuery> {
    if is_asus_omni_receiver(pid) {
        let path = device_path.to_ascii_lowercase();
        return if path.contains("&mi_02&col02") {
            Some(AsusRogQuery::Keyboard { report_id: 0x02 })
        } else if path.contains("&mi_02&col03") {
            Some(AsusRogQuery::Mouse { report_id: 0x03 })
        } else {
            None
        };
    }
    if is_asus_rog_cabled(pid) {
        return None;
    }
    Some(if ASUS_ROG_KEYBOARD_DONGLE_PIDS.contains(&pid) {
        AsusRogQuery::Keyboard { report_id: 0 }
    } else {
        AsusRogQuery::Mouse { report_id: 0 }
    })
}

/// Pair-list query on an OMNI receiver's `mi_02&col01` collection; the reply lists the paired
/// peripherals as 4-byte slots from byte 5, each starting with a little-endian product id.
pub const ASUS_OMNI_PAIR_LIST_REQUEST: [u8; 4] = [0x01, 0xA0, 0x00, 0x00];

/// Peripheral product ids as an OMNI receiver reports them in its pair list.
const ASUS_OMNI_KEYBOARDS: [(u16, &str); 6] = [
    (0x1A85, "ROG Azoth"),
    (0x1B42, "ROG Azoth Extreme"),
    (0x1CF1, "ROG Azoth Extreme SE"),
    (0x1AB0, "ROG Strix Scope II 96"),
    (0x1B7A, "ROG Strix Scope II 96 RX"),
    (0x1B06, "ROG Falchion RX LP"),
];
const ASUS_OMNI_MICE: [(u16, &str); 12] = [
    (0x1B65, "ROG Harpe Ace Mini"),
    (0x1C0E, "ROG Keris II Origin"),
    (0x1D4E, "ROG Keris II Origin"),
    (0x1A94, "ROG Harpe Ace Aim Lab Edition"),
    (0x1AD7, "ROG Strix Impact III Wireless"),
    (0x1A72, "ROG Gladius III Aimpoint"),
    (0x1A68, "ROG Keris Wireless Aimpoint"),
    (0x1A6A, "ROG Keris Wireless Aimpoint"),
    (0x1B1A, "ROG Keris II Ace"),
    (0x1B18, "ROG Keris II Ace"),
    (0x1B68, "ROG Harpe Ace Extreme"),
    (0x1B69, "ROG Harpe Ace Extreme"),
];

/// Product ids of the peripherals paired with an OMNI receiver, from its pair-list reply.
pub fn parse_asus_omni_pair_list(reply: &[u8]) -> Vec<u16> {
    if reply.len() < 5 || reply[0] != ASUS_OMNI_PAIR_LIST_REQUEST[0] || reply[1] != 0xA0 {
        return Vec::new();
    }
    reply[5..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|slot| u16::from_le_bytes([slot[0], slot[1]]))
        .take_while(|&pid| pid != 0)
        .collect()
}

/// Model name of the paired peripheral that answers `query` on an OMNI receiver.
pub fn asus_omni_model_name(query: AsusRogQuery, paired: &[u16]) -> Option<&'static str> {
    let models: &[(u16, &str)] = match query {
        AsusRogQuery::Keyboard { .. } => &ASUS_OMNI_KEYBOARDS,
        AsusRogQuery::Mouse { .. } => &ASUS_OMNI_MICE,
    };
    paired
        .iter()
        .find_map(|pid| models.iter().find(|(model, _)| model == pid))
        .map(|(_, name)| *name)
}

/// Output report: report id, command category, command, zero padding.
pub fn build_asus_request(query: AsusRogQuery, report_len: usize) -> Vec<u8> {
    let mut packet = vec![0u8; report_len.max(64)];
    packet[0] = query.report_id();
    packet[1] = ASUS_CMD_CATEGORY;
    packet[2] = query.command();
    packet
}

/// Whether an input report answers `query` (an `FF AA` error reply does not).
pub fn is_asus_reply(query: AsusRogQuery, reply: &[u8]) -> bool {
    reply.len() > 10
        && reply[0] == query.report_id()
        && reply[1] == ASUS_CMD_CATEGORY
        && reply[2] == query.command()
}

/// `(level, charging)` from a reply to `query`. A zero level without charging is a peripheral
/// that is asleep or not paired, which reports nothing useful.
pub fn parse_asus_rog_reply(query: AsusRogQuery, reply: &[u8]) -> Option<(u8, bool)> {
    if !is_asus_reply(query, reply) {
        return None;
    }
    let (level, charging) = match query {
        AsusRogQuery::Mouse { .. } => (reply[5], reply[10] > 0),
        AsusRogQuery::Keyboard { .. } => (reply[6], reply[9] == 1),
    };
    (level <= 100 && (level > 0 || charging)).then_some((level, charging))
}

pub fn normalize_framing(reply: &[u8]) -> &[u8] {
    if reply.len() >= 7
        && reply[0] == 0
        && reply[1] == ASUS_CMD_CATEGORY
        && reply[2] == ASUS_CMD_GET_BATTERY
    {
        &reply[1..]
    } else {
        reply
    }
}

/// Parses a 64-byte ASUS ROG battery reply.
pub fn parse_asus_rog(reply: &[u8], id: &str, name: &str) -> Option<BatteryReading> {
    let r = normalize_framing(reply);
    if r.len() < 6 || r[0] != ASUS_CMD_CATEGORY || r[1] != ASUS_CMD_GET_BATTERY {
        return None;
    }
    let level = r[4];
    let state = if reply.len() == 65 && reply[0] == 0 {
        reply[10]
    } else {
        r[5]
    };
    if level > 100 || state > 3 || (level == 0 && state != 1 && state != 2) {
        return None;
    }
    Some(BatteryReading::new(
        id,
        if name.trim().is_empty() {
            "ASUS ROG Wireless"
        } else {
            name
        },
        level as u32,
        state == 1 || state == 2,
        BatterySource::AsusRogHid,
    ))
}

pub fn is_asus_interface(d: &HidInterfaceDescriptor) -> bool {
    d.vendor_id == ASUS_VID
        && matches!(d.usage_page, 0xFF00 | 0xFF01)
        && matches!(d.input_report_length, 64 | 65)
        && matches!(d.output_report_length, 64 | 65)
}

// ---------------------------------------------------------------------------------------------
// 2. Corsair (VID 0x1B1C, Bragi 0xFF42 property 0x000F/0x0010, legacy 0xFFC2)
// ---------------------------------------------------------------------------------------------

pub const CORSAIR_VID: u16 = 0x1B1C;
pub const BRAGI_USAGE_PAGE: u16 = 0xFF42;
pub const CORSAIR_LEGACY_USAGE_PAGE: u16 = 0xFFC2;
pub const BRAGI_PROPERTY_LEVEL: u16 = 0x000F;
pub const BRAGI_PROPERTY_STATUS: u16 = 0x0010;

pub fn build_bragi_request(endpoint: u8, property: u16, report_len: usize) -> Vec<u8> {
    let len = report_len.max(64);
    let mut packet = vec![0u8; len];
    let offset = usize::from(len == 65);
    packet[offset] = endpoint;
    packet[offset + 1] = 0x02;
    packet[offset + 2] = (property & 0xFF) as u8;
    packet[offset + 3] = (property >> 8) as u8;
    packet
}

/// Strips a leading report-id byte: `00`/`01`/`02` before a routed Bragi frame
/// (`<route|channel> 02 <status>`), or `00` before a legacy `C9 64` / `64 00` block.
pub fn corsair_framing(reply: &[u8]) -> &[u8] {
    if reply.len() >= 7 {
        let routed = matches!(reply[0], 0x00..=0x02)
            && matches!(reply[1], 0x00 | 0x01 | 0x08 | 0x09)
            && reply[2] == 0x02;
        let legacy =
            reply[0] == 0x00 && (reply[1] == 0xC9 || (reply[1] == 0x64 && reply[2] == 0x00));
        if routed || legacy {
            return &reply[1..];
        }
    }
    reply
}

pub fn valid_bragi(reply: &[u8]) -> bool {
    let r = corsair_framing(reply);
    r.len() >= 6 && r[1] == 0x02 && r[2] == 0
}

/// A Bragi `get property` reply for the given route: byte 0 is the route (`0x08` host /
/// `0x09` Slipstream child) or its channel (`route - 0x08`), byte 1 the `0x02` command echo,
/// byte 2 the status (`0x00` = OK; `0x05` no such property, `0x09` refused are rejected).
pub fn is_bragi_reply_for(reply: &[u8], endpoint: u8) -> bool {
    let r = corsair_framing(reply);
    r.len() >= 6
        && (r[0] == endpoint || r[0] == endpoint.wrapping_sub(0x08))
        && r[1] == 0x02
        && r[2] == 0x00
}

/// Little-endian 16-bit property value of a validated Bragi reply.
pub fn parse_bragi_value(reply: &[u8], endpoint: u8) -> Option<u16> {
    if !is_bragi_reply_for(reply, endpoint) {
        return None;
    }
    let r = corsair_framing(reply);
    Some(u16::from_le_bytes([r[3], r[4]]))
}

/// Property `0x000F` is the level in tenths of a percent (`0..=1000`); `0` is a real 0%.
pub fn bragi_level_percent(raw: u16) -> Option<u32> {
    (raw <= 1000).then(|| (u32::from(raw) + 5) / 10)
}

/// Property `0x0010` is the charge state: `1` = charging, `2` = on battery, `3` = full.
/// Anything else is not a charge state (and never a level).
pub fn bragi_charging_state(raw: u16) -> Option<bool> {
    match raw {
        1 => Some(true),
        2 | 3 => Some(false),
        _ => None,
    }
}

/// Level from a single Bragi `0x000F` reply (route-agnostic, used by [`probe_report`]).
pub fn parse_corsair_bragi_level(reply: &[u8]) -> Option<u32> {
    let r = corsair_framing(reply);
    if !valid_bragi(r) {
        return None;
    }
    bragi_level_percent(u16::from_le_bytes([r[3], r[4]]))
}

/// Charge state from a single Bragi `0x0010` reply.
pub fn parse_corsair_bragi_charging(reply: &[u8]) -> Option<bool> {
    let r = corsair_framing(reply);
    if !valid_bragi(r) {
        return None;
    }
    bragi_charging_state(u16::from_le_bytes([r[3], r[4]]))
}

/// Legacy Void / HS-series status block answering `C9 64`.
pub fn is_corsair_legacy_reply(reply: &[u8]) -> bool {
    let r = corsair_framing(reply);
    r.len() >= 5 && (r.starts_with(&[0x64, 0x00]) || r.starts_with(&[0xC9, 0x64]))
}

/// Legacy layout: `data[2] & 0x7F` = level (bit 7 is the mic-boom flag), `data[4]` = state
/// (`0` offline → rejected, `1`/`2` on battery, `4`/`5` charging).
pub fn parse_corsair_legacy(reply: &[u8], id: &str, name: &str) -> Option<BatteryReading> {
    if !is_corsair_legacy_reply(reply) {
        return None;
    }
    let r = corsair_framing(reply);
    let level = r[2] & 0x7f;
    let charging = matches!(r[4], 4 | 5);
    if !matches!(r[4], 1 | 2 | 4 | 5) || level > 100 {
        return None;
    }
    Some(BatteryReading::new(
        id,
        if name.trim().is_empty() {
            "Corsair Wireless Headset"
        } else {
            name
        },
        level as u32,
        charging,
        BatterySource::CorsairHid,
    ))
}

pub fn is_corsair_interface(d: &HidInterfaceDescriptor) -> bool {
    d.vendor_id == CORSAIR_VID
        && matches!(d.usage_page, BRAGI_USAGE_PAGE | CORSAIR_LEGACY_USAGE_PAGE)
        && matches!(d.input_report_length, 64 | 65)
}

// ---------------------------------------------------------------------------------------------
// 3. HyperX (VID 0x03F0 / Kingston 0x0951, four protocol families)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HyperXFamily {
    Ff00,
    Ff13,
    Ff90,
    Ffc0,
}

pub fn hyperx_family(usage_page: u16, vendor_id: u16) -> Option<HyperXFamily> {
    if !matches!(vendor_id, 0x03F0 | 0x0951) {
        return None;
    }
    match usage_page {
        0xFF00 => Some(HyperXFamily::Ff00),
        0xFF13 => Some(HyperXFamily::Ff13),
        0xFF90 => Some(HyperXFamily::Ff90),
        0xFFC0 => Some(HyperXFamily::Ffc0),
        _ => None,
    }
}

pub fn build_hyperx_request(family: HyperXFamily, report_len: usize) -> Vec<u8> {
    let len = report_len.max(64);
    let mut packet = vec![0u8; len];
    let offset = usize::from(len == 65);
    // Each family uses a distinct command prefix; the final byte is the battery query.
    (packet[offset], packet[offset + 1], packet[offset + 2]) = match family {
        HyperXFamily::Ff00 => (0x03, 0x00, 0x08),
        HyperXFamily::Ff13 => (0x05, 0x00, 0x08),
        HyperXFamily::Ff90 => (0x06, 0x00, 0x08),
        HyperXFamily::Ffc0 => (0xC0, 0x00, 0x08),
    };
    packet
}

pub fn valid_hyperx(family: HyperXFamily, r: &[u8]) -> bool {
    let expected = match family {
        HyperXFamily::Ff00 => 0x03,
        HyperXFamily::Ff13 => 0x05,
        HyperXFamily::Ff90 => 0x06,
        HyperXFamily::Ffc0 => 0xC0,
    };
    let start = usize::from(r.len() >= 65 && r[0] == 0);
    r.len() >= start + 4 && r[start] == expected && r[start + 2] == 0x08
}

/// Parses a HyperX reply for any of the four protocol families.
pub fn parse_hyperx(
    family: HyperXFamily,
    reply: &[u8],
    id: &str,
    name: &str,
) -> Option<BatteryReading> {
    let start = usize::from(reply.len() >= 65 && reply[0] == 0);
    let r = &reply[start..];
    if !valid_hyperx(family, r) {
        return None;
    }
    let level = r[3];
    let charging = r.get(4).is_some_and(|b| b & 0x01 != 0);
    if level == 0 || level > 100 {
        return None;
    }
    Some(BatteryReading::new(
        id,
        if name.trim().is_empty() {
            "HyperX Wireless"
        } else {
            name
        },
        level as u32,
        charging,
        BatterySource::HyperXHid,
    ))
}

// ---------------------------------------------------------------------------------------------
// 4. Compx / ATK / VXE / Mchose / Lamzu / Keychron ... (13+ VIDs, 17/64/65/9-byte reports)
// ---------------------------------------------------------------------------------------------

pub const COMPX_VENDORS: &[u16] = &[
    0x3554, 0x373B, 0x36A7, 0x36B0, 0x3710, 0x372E, 0x37B0, 0x3837, 0x5253, 0x359B, 0x248A, 0x3151,
    0x373E, 0x3434, 0x260D, 0x24AE,
];
pub const COMPX_REPORT_LEN: usize = 17;
pub const COMPX_QUERY_CMD: u8 = 0x04;

/// Compx checksum: `0x4D - sum(bytes[1..16])`.
pub fn compx_checksum(packet: &[u8]) -> u8 {
    let mut sum = 0u32;
    for &b in packet.iter().skip(1).take(COMPX_REPORT_LEN - 2) {
        sum = sum.wrapping_add(b as u32);
    }
    (0x4Du32.wrapping_sub(sum & 0xFF)) as u8
}

pub fn build_compx_request() -> [u8; COMPX_REPORT_LEN] {
    let mut packet = [0u8; COMPX_REPORT_LEN];
    packet[0] = 0x08;
    packet[1] = COMPX_QUERY_CMD;
    packet[16] = 0x49;
    packet
}

pub fn normalize_nordic(reply: &[u8]) -> &[u8] {
    if reply.len() >= 10 && reply[0] == 0 && matches!(reply[1], 0x08 | 0x04) {
        &reply[1..]
    } else {
        reply
    }
}

/// Standard 17-byte Compx/ATK/VXE report with checksum.
pub fn parse_compx17(reply: &[u8], id: &str, name: &str) -> Option<BatteryReading> {
    if reply.len() != COMPX_REPORT_LEN || reply[0] != 0x08 || reply[1] != COMPX_QUERY_CMD {
        return None;
    }
    if compx_checksum(reply) != reply[COMPX_REPORT_LEN - 1] {
        return None;
    }
    let level = reply[6];
    let charging = reply[7];
    let voltage = u16::from_be_bytes([reply[8], reply[9]]) as u32;
    if level > 100 || charging > 1 || (level == 0 && charging == 0 && voltage == 0) {
        return None;
    }
    let mut reading = BatteryReading::new(
        id,
        if name.trim().is_empty() {
            "ATK Wireless Mouse"
        } else {
            name
        },
        level as u32,
        charging == 1,
        BatterySource::CompxAtkVxe,
    );
    if voltage > 0 {
        reading.voltage_mv = Some(voltage);
    }
    Some(reading)
}

/// 64/65-byte Nordic-framed variant.
/// The framing is identified *before* any field validation: an exact 17-byte read is the
/// checksummed Compx frame; a 64/65-byte read is either the same `08 04` frame padded (its
/// 17-byte checksum must still hold) or the short Nordic `04` layout.
pub fn parse_compx_nordic(reply: &[u8], id: &str, name: &str) -> Option<BatteryReading> {
    if reply.len() == COMPX_REPORT_LEN {
        return parse_compx17(reply, id, name);
    }
    if !matches!(reply.len(), 64 | 65) {
        return None;
    }
    let r = normalize_nordic(reply);
    let base = if r.len() >= COMPX_REPORT_LEN && r[0] == 0x08 && r[1] == COMPX_QUERY_CMD {
        if compx_checksum(r) != r[COMPX_REPORT_LEN - 1] {
            return None;
        }
        6
    } else if r.len() >= 9 && r[0] == COMPX_QUERY_CMD {
        5
    } else {
        return None;
    };
    let level = *r.get(base)?;
    let charging = *r.get(base + 1)?;
    let voltage = u16::from_be_bytes([*r.get(base + 2)?, *r.get(base + 3)?]) as u32;
    if level > 100 || charging > 1 || (level == 0 && charging == 0 && voltage == 0) {
        return None;
    }
    let mut reading = BatteryReading::new(
        id,
        if name.trim().is_empty() {
            "Wireless Gaming Mouse"
        } else {
            name
        },
        level as u32,
        charging == 1,
        BatterySource::CompxAtkVxe,
    );
    if (2800..=4500).contains(&voltage) {
        reading.voltage_mv = Some(voltage);
    }
    Some(reading)
}

/// 9-byte ATK 1K dongle feature report (`0x82 0x08 0x02 0x00 0xFF 0x03 ... packed`).
pub fn parse_atk1k(reply: &[u8], id: &str, name: &str) -> Option<BatteryReading> {
    let r = if reply.len() >= 10 && reply[0] == 0 && reply[1] == 0x82 {
        &reply[1..]
    } else {
        reply
    };
    if r.len() < 9 || r[..6] != [0x82, 0x08, 0x02, 0x00, 0xFF, 0x03] {
        return None;
    }
    let packed = r[8];
    // The 7-bit field can encode up to 127: anything above 100 is rejected here, never
    // clamped into a fake 100%.
    let level = packed & 0x7F;
    let charging = packed & 0x80 != 0;
    if level > 100 || (level == 0 && !charging) {
        return None;
    }
    Some(BatteryReading::new(
        id,
        if name.trim().is_empty() {
            "ATK 1K Wireless Mouse"
        } else {
            name
        },
        level as u32,
        charging,
        BatterySource::CompxAtkVxe,
    ))
}

pub fn is_compx_vendor(vendor_id: u16) -> bool {
    COMPX_VENDORS.contains(&vendor_id)
}

// ---------------------------------------------------------------------------------------------
// 5. 2.4 GHz keyboards (Sinowealth/Compx/Akko receivers, 17/64/65-byte reports)
// ---------------------------------------------------------------------------------------------

pub fn normalize_keyboard_24g_framing(raw: &[u8]) -> &[u8] {
    if raw.len() >= 4 && raw[0] == 0x00 && matches!(raw[1], 0x08 | 0x04 | 0x83) {
        &raw[1..]
    } else {
        raw
    }
}

pub fn parse_keyboard_24g(
    reply: &[u8],
    report_len: usize,
    id: &str,
    name: &str,
) -> Option<BatteryReading> {
    if report_len == COMPX_REPORT_LEN {
        return parse_compx17(reply, id, name).map(|mut r| {
            r.source = BatterySource::Keyboard24gHid;
            r.device_kind = WirelessDeviceKind::Keyboard;
            r
        });
    }
    let r = normalize_keyboard_24g_framing(reply);
    if r.len() < 3 {
        return None;
    }
    let (level, charging) = if r.len() >= 10 && r[0] == 0x08 && r[1] == COMPX_QUERY_CMD {
        if r.len() >= COMPX_REPORT_LEN && compx_checksum(r) != r[COMPX_REPORT_LEN - 1] {
            return None;
        }
        let level = r[6];
        let charge_flag = r[7];
        let voltage_mv = u16::from_be_bytes([r[8], r[9]]);
        if level > 100 || charge_flag > 1 || (level == 0 && charge_flag == 0 && voltage_mv == 0) {
            return None;
        }
        (level, charge_flag == 1)
    } else if r.len() >= 9 && r[0] == COMPX_QUERY_CMD {
        let level = r[5];
        let charge_flag = r[6];
        let voltage_mv = u16::from_be_bytes([r[7], r[8]]);
        if level > 100 || charge_flag > 1 || (level == 0 && charge_flag == 0 && voltage_mv == 0) {
            return None;
        }
        (level, charge_flag == 1)
    } else if r[0] == 0x83 {
        // Sinowealth 64-byte keyboard battery response: [0x83, chargingFlag (0/1), batteryPercent (1..100), ...]
        if r[1] > 1 {
            return None;
        }
        let charging = r[1] == 1;
        let level = r[2];
        if level == 0 || level > 100 {
            return None;
        }
        (level, charging)
    } else {
        return None;
    };
    let clean_name = if name.trim().is_empty() {
        "2.4G Wireless Keyboard"
    } else {
        name.trim()
    };
    if is_ignored_wired(0, 0, clean_name) {
        return None;
    }
    let mut reading = BatteryReading::new(
        id,
        clean_name,
        u32::from(level),
        charging,
        BatterySource::Keyboard24gHid,
    );
    reading.device_kind = WirelessDeviceKind::Keyboard;
    Some(reading)
}

pub fn is_keyboard_24g(vendor_id: u16, product_id: u16) -> bool {
    if vendor_id == 0x258A && (0x2011..=0x2022).contains(&product_id) {
        return false;
    }
    matches!(vendor_id, 0x258A)
        || (vendor_id == 0x3554 && product_id == 0xFA09)
        || (vendor_id == 0x3151 && matches!(product_id, 0x4011 | 0x4015))
}

// ---------------------------------------------------------------------------------------------
// 6. Gamepads: DualSense (0x01 USB / 0x31 BT), DualShock4 (0x01 / 0x11), Switch Pro (0x30)
// ---------------------------------------------------------------------------------------------

/// `true` when everything after the report id is zero: a padded short report (e.g. the
/// Bluetooth "simple" `0x01` report read into a full-size buffer), never a real state.
pub fn is_zero_padded(report: &[u8]) -> bool {
    report.iter().skip(1).all(|&b| b == 0)
}

/// DualSense status byte (Linux `hid-playstation`): low nibble = capacity step, high nibble =
/// state (`0` discharging, `1` charging, `2` full; `0xA`/`0xB`/`0xF` are error states).
/// Framing is transport-specific: USB report `0x01` is exactly 64 bytes (status at 53),
/// Bluetooth extended report `0x31` is 78 bytes (status at 54).
pub fn parse_dualsense(report: &[u8], id: &str, name: &str) -> Option<BatteryReading> {
    let offset = match report.first() {
        Some(0x01) if report.len() == 64 => 53,
        Some(0x31) if report.len() == 78 => 54,
        _ => return None,
    };
    if is_zero_padded(report) {
        return None;
    }
    let raw = report[offset];
    let step = u32::from(raw & 0x0F);
    let (level, charging) = match (raw >> 4) & 0x0F {
        0x0 => ((step * 10 + 5).min(100), false),
        0x1 => ((step * 10 + 5).min(100), true),
        0x2 => (100, false),
        _ => return None,
    };
    Some(BatteryReading::new(
        id,
        if name.trim().is_empty() {
            "DualSense"
        } else {
            name
        },
        level,
        charging,
        BatterySource::GamepadHid,
    ))
}

/// DualShock 4 status byte (Linux `hid-playstation`): low nibble = capacity, bit 4 = cable.
/// On cable `0..=9` charging (midpoint), `10` charging at 100%, `11` full; other values are
/// errors. On battery `0..=9` midpoint, `10+` = 100%. USB report `0x01` is 64 bytes (status
/// at 30), Bluetooth report `0x11` is 78 bytes (status at 32).
pub fn parse_dualshock4(report: &[u8], id: &str, name: &str) -> Option<BatteryReading> {
    let offset = match report.first() {
        Some(0x01) if report.len() == 64 => 30,
        Some(0x11) if report.len() == 78 => 32,
        _ => return None,
    };
    if is_zero_padded(report) {
        return None;
    }
    let raw = report[offset];
    let cable = raw & 0x10 != 0;
    let step = u32::from(raw & 0x0F);
    let (level, charging) = if cable {
        match step {
            0..=9 => (step * 10 + 5, true),
            10 => (100, true),
            11 => (100, false),
            _ => return None,
        }
    } else if step < 10 {
        (step * 10 + 5, false)
    } else {
        (100, false)
    };
    Some(BatteryReading::new(
        id,
        if name.trim().is_empty() {
            "DualShock 4"
        } else {
            name
        },
        level,
        charging,
        BatterySource::GamepadHid,
    ))
}

/// Switch Pro full report `0x30`, byte 2 high nibble: bits 7..5 = capacity state
/// (`4` full, `3` medium, `2` low, `1` critical, `0` empty; `5..=7` reserved → rejected),
/// bit 4 = charging. Coarse states map to honest band values, empty stays 0%.
pub fn parse_switch_pro(report: &[u8], id: &str, name: &str) -> Option<BatteryReading> {
    if report.len() < 13 || report[0] != 0x30 || is_zero_padded(report) {
        return None;
    }
    let raw = report[2];
    let charging = raw & 0x10 != 0;
    let level = match (raw >> 5) & 0x07 {
        4 => 100,
        3 => 60,
        2 => 30,
        1 => 10,
        0 => 0,
        _ => return None,
    };
    Some(BatteryReading::new(
        id,
        if name.trim().is_empty() {
            "Nintendo Switch Pro"
        } else {
            name
        },
        level,
        charging,
        BatterySource::GamepadHid,
    ))
}

pub fn parse_gamepad(
    vendor: u16,
    product: u16,
    report: &[u8],
    id: &str,
    name: &str,
) -> Option<BatteryReading> {
    match (vendor, product) {
        (0x054C, 0x0CE6 | 0x0DF2) => parse_dualsense(report, id, name),
        (0x054C, 0x05C4 | 0x09CC) => parse_dualshock4(report, id, name),
        (0x057E, 0x2009) => parse_switch_pro(report, id, name),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// 7. Logitech G-Hub loopback JSON + HID++ battery feature parsers
// ---------------------------------------------------------------------------------------------

pub fn is_valid_ghub_uri(uri: &str) -> bool {
    let lower = uri.to_ascii_lowercase();
    lower.contains("127.0.0.1") || lower.contains("localhost") || lower.starts_with("http://[::1]")
}

/// Parses G-Hub loopback JSON into readings (`ParseGHubJson` / `ExtractGHubDevices`).
pub fn parse_ghub_json(json: &str) -> Vec<BatteryReading> {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    extract_loopback_devices(&root, BatterySource::LogitechGHub, &mut out);
    out
}

pub fn json_str<'a>(v: &'a serde_json::Value, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        if let Some(s) = v.get(k).and_then(|x| x.as_str()) {
            return Some(s);
        }
    }
    None
}

pub fn json_num(v: &serde_json::Value, keys: &[&str]) -> Option<f64> {
    keys.iter()
        .find_map(|k| json_percent(v.get(k)?).map(f64::from))
}

/// Battery percentage from a JSON number. Integers are always percentages (`1` = 1%, never
/// 100%); only an explicit floating-point value strictly between 0 and 1 is a fraction.
pub fn json_percent(value: &serde_json::Value) -> Option<u32> {
    let number = value.as_f64()?;
    if !number.is_finite() || !(0.0..=100.0).contains(&number) {
        return None;
    }
    let is_float = value.is_f64();
    let percent = if is_float && number > 0.0 && number < 1.0 {
        number * 100.0
    } else {
        number
    };
    Some(percent.round() as u32)
}

/// `/devices/list` reply -> `(deviceId, displayName)` for battery-capable devices.
pub fn parse_ghub_device_list(json: &str) -> Vec<(String, String)> {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let payload = root.get("payload").unwrap_or(&root);
    let Some(items) = payload
        .get("deviceInfos")
        .or_else(|| payload.get("devices"))
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };
    items
        .iter()
        .filter(|item| {
            item.get("capabilities")
                .and_then(|c| c.get("hasBatteryStatus"))
                .and_then(|b| b.as_bool())
                != Some(false)
        })
        .filter_map(|item| {
            let id = json_str(item, &["id", "deviceId"])?.trim().to_owned();
            if id.is_empty() || id.contains(['/', '?', '#']) {
                return None;
            }
            let name = json_str(item, &["extendedDisplayName", "displayName", "name"])
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .unwrap_or("Logitech Wireless")
                .to_owned();
            Some((id, name))
        })
        .collect()
}

/// `/battery/<deviceId>/state` reply -> `(percent, charging)`. A non-success result code or
/// a missing / out-of-range percentage yields `None`.
pub fn parse_ghub_battery_state(json: &str) -> Option<(u32, bool)> {
    let root = serde_json::from_str::<serde_json::Value>(json).ok()?;
    if let Some(code) = root
        .get("result")
        .and_then(|r| r.get("code"))
        .and_then(|c| c.as_str())
        && !code.eq_ignore_ascii_case("SUCCESS")
    {
        return None;
    }
    let payload = root.get("payload").unwrap_or(&root);
    let level = json_percent(payload.get("percentage")?)?;
    let charging = payload
        .get("charging")
        .and_then(|c| c.as_bool())
        .unwrap_or(false);
    Some((level, charging))
}

pub fn extract_loopback_devices(
    node: &serde_json::Value,
    source: BatterySource,
    out: &mut Vec<BatteryReading>,
) {
    match node {
        serde_json::Value::Array(items) => {
            for item in items {
                extract_loopback_devices(item, source, out);
            }
        }
        serde_json::Value::Object(map) => {
            let name = json_str(node, &["name", "deviceName", "displayName"])
                .unwrap_or(if source == BatterySource::SteelSeriesGg {
                    "SteelSeries Wireless"
                } else {
                    "Logitech Wireless"
                })
                .to_owned();
            let level = json_num(node, &["batteryLevel", "battery", "level", "percentage"])
                .or_else(|| {
                    json_num(
                        node.get("battery")?,
                        &["level", "percentage", "chargingLevel"],
                    )
                });
            if let Some(level) = level {
                // `json_num` already applied the integer-vs-fraction rule.
                let level = level.round() as u32;
                if level <= 100 {
                    let id = json_str(node, &["id", "deviceId", "serial"])
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("ghub:{name}"));
                    let charging = node
                        .get("charging")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(false);
                    out.push(BatteryReading::new(&id, &name, level, charging, source));
                    return;
                }
            }
            for value in map.values() {
                extract_loopback_devices(value, source, out);
            }
        }
        _ => {}
    }
}

/// HID++ `BatteryStatus` feature reply (0x1000) -> percent.
pub fn parse_hidpp_battery_status(reply: &[u8]) -> Option<(u32, bool)> {
    if reply.len() < 7 || reply[0] != 0x10 {
        return None;
    }
    let level = reply[2];
    if level > 100 {
        return None;
    }
    Some((level as u32, reply[3] & 0x01 != 0))
}

// ---------------------------------------------------------------------------------------------
// 8. SteelSeries GG coreProps loopback + HID parsers
// ---------------------------------------------------------------------------------------------

/// Finds a loopback endpoint in `coreProps.json` data (`"gcEndpoint": "http://127.0.0.1:..."`) .
pub fn parse_coreprops_endpoint(json: &str) -> Option<String> {
    let root: serde_json::Value = serde_json::from_str(json).ok()?;
    fn find(node: &serde_json::Value) -> Option<String> {
        match node {
            serde_json::Value::Object(map) => {
                for (k, v) in map {
                    let lower = k.to_ascii_lowercase();
                    if lower.contains("endpoint")
                        && lower.contains("gc")
                        && let Some(url) = v.as_str()
                    {
                        return Some(url.to_owned());
                    }
                }
                for v in map.values() {
                    if let Some(found) = find(v) {
                        return Some(found);
                    }
                }
                None
            }
            serde_json::Value::Array(items) => items.iter().find_map(find),
            _ => None,
        }
    }
    find(&root).filter(|u| is_valid_ss_endpoint(u))
}

pub fn is_valid_ss_endpoint(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.contains("127.0.0.1") || lower.contains("localhost") || lower.contains("[::1]"))
        && lower.starts_with("http")
}

/// Parses SteelSeries GG battery JSON (loopback `/battery` payload).
pub fn parse_steelseries_gg_json(json: &str) -> Vec<BatteryReading> {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    extract_loopback_devices(&root, BatterySource::SteelSeriesGg, &mut out);
    out
}

/// SteelSeries HID status byte map: 0x01 offline, 0x02 charging, 0x08 discharging.
pub fn parse_steelseries_hid(reply: &[u8], id: &str, name: &str) -> Option<BatteryReading> {
    if reply.len() < 4 {
        return None;
    }
    let status = reply[1];
    let level = reply[2];
    if !matches!(status, 0x01 | 0x02 | 0x08) || level > 100 {
        return None;
    }
    Some(BatteryReading::new(
        id,
        if name.trim().is_empty() {
            "SteelSeries Wireless"
        } else {
            name
        },
        level as u32,
        status == 0x02,
        BatterySource::SteelSeriesHid,
    ))
}

// ---------------------------------------------------------------------------------------------
// 9. BLE GATT BatteryLife / DevPkeyIsPresent / AepId filter
// ---------------------------------------------------------------------------------------------

/// True when a PnP association id looks like a BLE AEP id (`..._aep_...` / `BTHENUM` GATT).
pub fn is_ble_aep_id(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    lower.contains("aep")
        || (lower.contains("bthenum") && lower.contains("180f"))
        || lower.contains("blegatt")
}

/// Parses a BLE BatteryLevel characteristic payload (one byte) with optional PnP percentage.
pub fn parse_ble_gatt(payload: &[u8], id: &str, name: &str) -> Option<BatteryReading> {
    let &[level] = payload else {
        return None;
    };
    if level > 100 {
        return None;
    }
    Some(BatteryReading::new(
        id,
        if name.trim().is_empty() {
            "BLE Device"
        } else {
            name
        },
        level as u32,
        false,
        BatterySource::BluetoothGatt,
    ))
}

// ---------------------------------------------------------------------------------------------
// 10. Aggregator: cache, outlier guard, dedup, settings, diagnostics
// ---------------------------------------------------------------------------------------------
