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
    /// Nova Pro Omni / Nova Elite: report id `0x01`, `01 B0`; 0..=99 (99 -> 100%) + spare 1..=100%.
    NovaProOmni,
    /// Nova 7 / 7X / 7P (Gen 1): `00 B0`, state in `r[3]` (`0` off, `1|2` charging, `3` discharging),
    /// `r[2]` `0..=4` scaled by 25% (or direct `%` if `5..=100`).
    Nova7,
    /// Nova 7 Gen 2 family: `00 B0`, state in `r[3]`, `r[2]` direct `0..=100%`.
    NovaDirect,
    /// Nova 4 / 4X (`12F0`, `12F2`, `12F6`): `00 B0`, `r[1] == 0x03` online, `r[2]` `0..=4` steps, `r[3]` charging.
    Nova4,
    /// Nova 5 / 5X / Nova 3P / Nova 3X: `00 B0`, reply `B0 <offline 02> _ <percent> <charging>`.
    Nova5,
    /// Arctis GameBuds / GameBuds X: `00 B0`, `r[3]/r[4] == 0x03` out of case, `r[5]/r[6]` L/R `%`.
    GameBuds,
    /// Arctis 7+ / 7P+ / 7X+ / 7+ Destiny: `00 B0`, reply `B0 <offline 01> <step 0..4> <charging>`.
    Arctis7Plus,
    /// Arctis 7 (2017-2019) / Arctis Pro 2019: report id `0x06`, `06 18`, reply `06 18 <percent>`.
    ArctisLegacy,
    /// Arctis 1 / 1 Xbox / 7P / 7X: report id `0x06`, `06 12`, `r[2] == 0x01` offline, `r[3]` `%`, `r[4]` charging.
    Arctis1,
    /// Arctis 9 (`12C2`, `12C4`): `00 20`, reply `AA <conn> _ <raw clamped 0x64..=0x9A> <charging>`.
    Arctis9,
    /// Arctis Pro Wireless base (`1290`): 3-step `41 AA` link, `40 AA` headset (0..4), `42 AA` spare (1..4).
    ArctisPro,
    Mouse,
    /// Second-generation mouse receiver: `00 D2`, reply `D2 <0 battery, 1 charging, 2 full> <percent>`.
    MouseDirectRx,
    /// Mouse receiver with a documented step scale: `00 D2`, reply `D2 <0x80 charging | step>`.
    MouseStepRx,
    /// The same mice on their cable: `00 92`, reply `92 <0x80 charging | step>`.
    MouseStepCable,
    Keyboard,
}

pub struct SsParsed {
    pub(crate) level: f32,
    pub(crate) charging: bool,
    pub(crate) connected: bool,
    pub(crate) spare: Option<f32>,
}

/// Extracts the USB interface number from a Windows HID path (`&mi_XX`).
pub fn hid_interface_number(path: &str) -> Option<u8> {
    let lower = path.to_ascii_lowercase();
    let after = lower.split_once("&mi_")?.1;
    let hex = after.get(..2)?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u8::from_str_radix(hex, 16).ok()
}

/// Checks whether a HID collection matches a known SteelSeries protocol's usage and report
/// length constraints. Shared by the live probe and `--dump-wireless-hid`.
pub fn ss_collection_match(device: &HidDevice) -> Result<SsProtocol, &'static str> {
    if device.vid != 0x1038 {
        return Err("vid");
    }
    if is_steelseries_apex_pid(device.pid) {
        return Err("apex_passive");
    }
    let Some(protocol) = ss_protocol_for_pid(device.pid) else {
        return Err("pid");
    };
    let io_64 = (64..=65).contains(&device.input_len) && (64..=65).contains(&device.output_len);
    let io_31_65 = (31..=65).contains(&device.input_len) && (31..=65).contains(&device.output_len);
    match protocol {
        SsProtocol::NovaPro
        | SsProtocol::NovaProOmni
        | SsProtocol::Arctis7Plus
        | SsProtocol::Nova4
        | SsProtocol::Nova5
        | SsProtocol::GameBuds
        | SsProtocol::Nova7
        | SsProtocol::NovaDirect => {
            if device.usage_page != 0xFFC0 || device.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if !io_64 {
                return Err("report_length");
            }
        }
        SsProtocol::ArctisLegacy | SsProtocol::Arctis1 => {
            let page_ok = (device.usage_page == 0xFFC0 && device.usage == 0x0001)
                || (device.usage_page == 0xFF43 && device.usage == 0x0202);
            if !page_ok {
                return Err("usage_page_or_usage");
            }
            if !io_31_65 {
                return Err("report_length");
            }
        }
        SsProtocol::ArctisPro => {
            if !matches!(device.usage_page, 0xFFC0 | 0xFF00) || device.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if !io_31_65 {
                return Err("report_length");
            }
        }
        SsProtocol::Arctis9 => {
            if !matches!(device.usage_page, 0xFFC0 | 0xFF00) || device.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if !io_64 {
                return Err("report_length");
            }
        }
        SsProtocol::MouseDirectRx | SsProtocol::MouseStepRx | SsProtocol::MouseStepCable => {
            if device.usage_page != 0xFFC0 || device.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if hid_interface_number(&device.path) != Some(3) {
                return Err("interface");
            }
            if !io_64 {
                return Err("report_length");
            }
        }
        SsProtocol::Mouse | SsProtocol::Keyboard => {
            if !matches!(device.usage_page, 0xFFC0 | 0xFF00 | 0xFF02) {
                return Err("usage_page_or_usage");
            }
            if !(8..=65).contains(&device.input_len) || !(8..=65).contains(&device.output_len) {
                return Err("report_length");
            }
        }
    }
    Ok(protocol)
}

/// Lower values are tried first when one physical SteelSeries device exposes multiple
/// eligible collections.
pub fn ss_collection_priority(protocol: SsProtocol, device: &HidDevice) -> u8 {
    let iface = hid_interface_number(&device.path);
    match protocol {
        SsProtocol::NovaPro => match (device.feature_len >= 1024, iface) {
            (true, Some(4)) => 0,
            (true, _) => 1,
            (false, Some(4)) => 2,
            (false, Some(3)) => 3,
            (false, _) => 4,
        },
        SsProtocol::NovaProOmni
        | SsProtocol::Arctis7Plus
        | SsProtocol::Nova4
        | SsProtocol::Nova5
        | SsProtocol::GameBuds
        | SsProtocol::Nova7
        | SsProtocol::NovaDirect => u8::from(iface != Some(3)),
        SsProtocol::ArctisLegacy => u8::from(iface != Some(5)),
        SsProtocol::Arctis1 => match iface {
            Some(3) => 0,
            Some(5) => 1,
            _ => 2,
        },
        SsProtocol::ArctisPro | SsProtocol::Arctis9 => {
            match (iface == Some(0), device.usage_page == 0xFFC0) {
                (true, true) => 0,
                (true, false) => 1,
                (false, true) => 2,
                (false, false) => 3,
            }
        }
        SsProtocol::Mouse
        | SsProtocol::MouseDirectRx
        | SsProtocol::MouseStepRx
        | SsProtocol::MouseStepCable
        | SsProtocol::Keyboard => 0,
    }
}

/// Filters and orders eligible SteelSeries HID collections, keeping distinct physical
/// devices in enumeration order while sorting each device's collections by priority.
pub fn ss_select_candidates(devices: &[HidDevice]) -> Vec<(&HidDevice, SsProtocol)> {
    let mut group_order: HashMap<String, usize> = HashMap::new();
    let mut selected: Vec<(usize, u8, &HidDevice, SsProtocol)> = Vec::new();
    for device in devices {
        let Ok(protocol) = ss_collection_match(device) else {
            continue;
        };
        let key = device.id("hid");
        let next_group = group_order.len();
        let group = *group_order.entry(key).or_insert(next_group);
        let priority = ss_collection_priority(protocol, device);
        selected.push((group, priority, device, protocol));
    }
    selected.sort_by_key(|(group, priority, _, _)| (*group, *priority));
    selected
        .into_iter()
        .map(|(_, _, device, protocol)| (device, protocol))
        .collect()
}

/// Stable logical id for a SteelSeries reading. Deduplicates Arctis Nova 4 USB-C cable
/// (`12F0`) and 2.4 GHz dongle (`12F2`) onto one logical device identity.
pub fn ss_logical_id(device: &HidDevice) -> String {
    if matches!(device.pid, 0x12F0 | 0x12F2) {
        "steelseries:1038:12F2:NOVA4".to_owned()
    } else {
        device.id("steelseries")
    }
}

/// Builds a [`WirelessReading`] from a decoded SteelSeries status reply. When the primary
/// headset is switched off but a live spare battery sits in the base station, emits a
/// non-stale disconnected row with `level_01 = -1.0` (unknown) and the live spare level.
pub fn ss_reading_from_parsed(
    device: &HidDevice,
    protocol: SsProtocol,
    parsed: &SsParsed,
) -> Option<WirelessReading> {
    if !parsed.connected && parsed.spare.is_none() {
        return None;
    }
    let id = ss_logical_id(device);
    let name = if device.product.trim().is_empty() {
        ss_default_name(device.pid).to_owned()
    } else {
        device.product.trim().to_owned()
    };
    if parsed.connected {
        Some(reading_with_meta(
            id,
            name,
            parsed.level,
            true,
            parsed.charging,
            BatterySource::SteelSeriesHid,
            ss_device_kind(protocol),
            parsed.spare,
        ))
    } else {
        let mut item = reading_with_meta(
            id,
            name,
            0.0,
            false,
            false,
            BatterySource::SteelSeriesHid,
            ss_device_kind(protocol),
            parsed.spare,
        );
        item.level_01 = -1.0;
        Some(item)
    }
}

/// Runs a SteelSeries probe pass over pre-filtered/ordered candidates, marking a physical
/// device seen as soon as any valid status reply arrives (even when the headset is off) so
/// secondary collections are never re-probed unnecessarily.
pub fn ss_probe_candidates(
    candidates: &[(&HidDevice, SsProtocol)],
    mut query_one: impl FnMut(&HidDevice, SsProtocol, usize) -> Option<SsParsed>,
) -> Vec<WirelessReading> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for (index, &(device, protocol)) in candidates.iter().enumerate() {
        let hid_id = device.id("hid");
        if seen.contains(&hid_id) {
            continue;
        }
        let mut remaining_physical = HashSet::new();
        for &(other, _) in &candidates[index..] {
            let other_id = other.id("hid");
            if !seen.contains(&other_id) {
                remaining_physical.insert(other_id);
            }
        }
        let Some(parsed) = query_one(device, protocol, remaining_physical.len().max(1)) else {
            continue;
        };
        seen.insert(hid_id);
        if let Some(reading) = ss_reading_from_parsed(device, protocol, &parsed) {
            result.push(reading);
        }
    }
    result
}

pub fn ss_protocol_for_pid(pid: u16) -> Option<SsProtocol> {
    match pid {
        0x12E0 | 0x12E2 | 0x12E5 | 0x12E6 | 0x225D => Some(SsProtocol::NovaPro),
        0x2290 | 0x2244 | 0x2270 => Some(SsProtocol::NovaProOmni),
        0x2258 | 0x227E | 0x22A1 | 0x229E | 0x22AD | 0x22A5 | 0x22A9 | 0x22A7 | 0x2298 | 0x22AB => {
            Some(SsProtocol::NovaDirect)
        }
        0x2202 | 0x2204 | 0x2206 | 0x2208 | 0x220A | 0x223A | 0x225A | 0x227A | 0x22A4 => {
            Some(SsProtocol::Nova7)
        }
        0x12F0 | 0x12F2 | 0x12F6 => Some(SsProtocol::Nova4),
        0x220E | 0x2212 | 0x2216 | 0x2236 => Some(SsProtocol::Arctis7Plus),
        0x2232 | 0x2234 | 0x223E | 0x2240 | 0x2242 | 0x2253 | 0x2264 | 0x2269 | 0x226D => {
            Some(SsProtocol::Nova5)
        }
        0x230A | 0x2317 => Some(SsProtocol::GameBuds),
        0x1260 | 0x12AD | 0x1252 => Some(SsProtocol::ArctisLegacy),
        0x12B3 | 0x12B6 | 0x12D5 | 0x12D7 => Some(SsProtocol::Arctis1),
        0x12C2 | 0x12C4 => Some(SsProtocol::Arctis9),
        0x1290 => Some(SsProtocol::ArctisPro),
        0x1624 | 0x1626 | 0x162C | 0x162E | 0x1630 | 0x1632 => Some(SsProtocol::Keyboard),
        0x1838 | 0x183A | 0x1852 | 0x1854 | 0x1858 | 0x185A | 0x185E | 0x1860 | 0x1842 | 0x1848
        | 0x1830 | 0x1832 | 0x172B => Some(SsProtocol::Mouse),
        0x1890 => Some(SsProtocol::MouseDirectRx),
        0x1840 | 0x1878 => Some(SsProtocol::MouseStepRx),
        0x187A => Some(SsProtocol::MouseStepCable),
        _ => None,
    }
}

pub fn ss_default_name(pid: u16) -> &'static str {
    match pid {
        0x12E0 | 0x12E2 | 0x12E6 | 0x225D => "Arctis Nova Pro Wireless",
        0x12E5 => "Arctis Nova Pro Wireless X",
        0x2290 => "Arctis Nova Pro Omni",
        0x2244 | 0x2270 => "Arctis Nova Elite",
        0x2258 | 0x229E | 0x22AD | 0x22A5 => "Arctis Nova 7X Wireless Gen 2",
        0x227E | 0x22A1 => "Arctis Nova 7 Wireless Gen 2",
        0x22A9 => "Arctis Nova 7 Diablo IV Gen 2",
        0x22A7 | 0x2298 => "Arctis Nova 7P Wireless Gen 2",
        0x22AB => "Arctis Nova 7 WoW Edition Gen 2",
        0x2202 | 0x2204 | 0x2208 | 0x225A => "Arctis Nova 7 Wireless",
        0x2206 | 0x22A4 => "Arctis Nova 7X Wireless",
        0x220A => "Arctis Nova 7P Wireless",
        0x223A => "Arctis Nova 7 Diablo IV",
        0x227A => "Arctis Nova 7 WoW Edition",
        0x12F0 | 0x12F2 => "Arctis Nova 4 Wireless",
        0x12F6 => "Arctis Nova 4X Wireless",
        0x2269 => "Arctis Nova 3P Wireless",
        0x226D => "Arctis Nova 3X Wireless",
        0x2232 | 0x2234 | 0x223E | 0x2240 | 0x2242 => "Arctis Nova 5 Wireless",
        0x2253 | 0x2264 => "Arctis Nova 5X Wireless",
        0x230A => "Arctis GameBuds",
        0x2317 => "Arctis GameBuds X",
        0x2236 => "Arctis 7+ Destiny Wireless",
        0x12B3 => "Arctis 1 Wireless",
        0x12B6 => "Arctis 1 Wireless Xbox",
        0x12D5 => "Arctis 7P Wireless",
        0x12D7 => "Arctis 7X Wireless",
        0x220E | 0x2212 | 0x2216 => "Arctis 7+ Wireless",
        0x1260 | 0x12AD => "Arctis 7 Wireless",
        0x1252 => "Arctis Pro Wireless (2019)",
        0x12C2 | 0x12C4 => "Arctis 9 Wireless",
        0x1290 => "Arctis Pro Wireless",
        0x1624 | 0x1626 => "Apex Pro Mini Wireless",
        0x162C | 0x162E | 0x1630 | 0x1632 => "Apex Pro TKL Wireless",
        0x1838 | 0x183A | 0x1852 | 0x1854 => "Aerox 3 Wireless",
        0x1878 | 0x187A => "Aerox 3 Wireless CS2 Dragon Lore",
        0x1890 => "Aerox 3 Wireless Gen 2",
        0x1858 | 0x185A => "Aerox 5 Wireless",
        0x185E | 0x1860 => "Aerox 9 Wireless",
        0x1840 | 0x1842 => "Prime Wireless",
        0x1848 => "Prime Mini Wireless",
        0x1830 | 0x1832 => "Rival 3 Wireless",
        0x172B => "Rival 650 Wireless",
        _ => "SteelSeries Wireless",
    }
}

pub fn ss_device_kind(protocol: SsProtocol) -> WirelessDeviceKind {
    match protocol {
        SsProtocol::Mouse
        | SsProtocol::MouseDirectRx
        | SsProtocol::MouseStepRx
        | SsProtocol::MouseStepCable => WirelessDeviceKind::Mouse,
        SsProtocol::Keyboard => WirelessDeviceKind::Keyboard,
        SsProtocol::NovaPro
        | SsProtocol::NovaProOmni
        | SsProtocol::Nova7
        | SsProtocol::NovaDirect
        | SsProtocol::Nova4
        | SsProtocol::Nova5
        | SsProtocol::GameBuds
        | SsProtocol::Arctis7Plus
        | SsProtocol::ArctisLegacy
        | SsProtocol::Arctis1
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
            | SsProtocol::Nova4
            | SsProtocol::Nova5
            | SsProtocol::GameBuds
            | SsProtocol::Arctis7Plus
            | SsProtocol::Arctis9
            | SsProtocol::MouseDirectRx
            | SsProtocol::MouseStepRx
            | SsProtocol::MouseStepCable
    )
}

/// First payload byte the reply echoes (after the Windows report-id byte).
pub fn ss_echo(protocol: SsProtocol) -> Option<u8> {
    match protocol {
        SsProtocol::Nova7
        | SsProtocol::NovaDirect
        | SsProtocol::Nova4
        | SsProtocol::Nova5
        | SsProtocol::GameBuds
        | SsProtocol::Arctis7Plus => Some(0xB0),
        SsProtocol::NovaPro | SsProtocol::NovaProOmni => None,
        SsProtocol::ArctisLegacy | SsProtocol::Arctis1 => Some(0x06),
        SsProtocol::Arctis9 => Some(0xAA),
        SsProtocol::ArctisPro => None,
        SsProtocol::Mouse
        | SsProtocol::MouseDirectRx
        | SsProtocol::MouseStepRx
        | SsProtocol::Keyboard => Some(0xD2),
        SsProtocol::MouseStepCable => Some(0x92),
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
    if protocol == SsProtocol::NovaProOmni {
        return if raw.len() >= 3 && raw[0] == 0 && raw[1] == 0x01 && raw[2] == 0xB0 {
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

/// Builds one Arctis Pro Wireless (`1290`) command (`0x41` link, `0x40` headset, `0x42` spare).
pub fn ss_build_arctis_pro_request(cmd: u8, report_len: usize, prepend_zero: bool) -> Vec<u8> {
    let length = report_len.max(8);
    let mut buffer = vec![0u8; length];
    let offset = usize::from(prepend_zero);
    buffer[offset] = cmd;
    buffer[offset + 1] = 0xAA;
    buffer
}

/// Strips the leading Windows report-id `0x00` byte on an Arctis Pro Wireless (`1290`) reply
/// when `strip_zero` is set or a 65-byte unnumbered buffer was read.
pub fn ss_arctis_pro_payload(raw: &[u8], strip_zero: bool) -> &[u8] {
    if (strip_zero || raw.len() == 65) && raw.len() >= 2 && raw[0] == 0x00 {
        &raw[1..]
    } else {
        raw
    }
}

/// Parses Arctis Pro Wireless (`1290`) `41 AA` link reply: `0x02` offline, `0x04` online.
pub fn ss_arctis_pro_parse_link(raw: &[u8], strip_zero: bool) -> Option<bool> {
    match ss_arctis_pro_payload(raw, strip_zero).first().copied()? {
        0x02 => Some(false),
        0x04 => Some(true),
        _ => None,
    }
}

/// Parses Arctis Pro Wireless (`1290`) `40 AA` headset battery reply: raw `r[0]` in `0..=4`.
pub fn ss_arctis_pro_parse_headset(raw: &[u8], strip_zero: bool) -> Option<f32> {
    let step = ss_arctis_pro_payload(raw, strip_zero).first().copied()?;
    (step <= 4).then(|| ss_scale4(i32::from(step)))
}

/// Parses Arctis Pro Wireless (`1290`) `42 AA` spare battery reply: `0` = empty, `1..=4` -> 25% steps.
pub fn ss_arctis_pro_parse_spare(raw: &[u8], strip_zero: bool) -> Option<Option<f32>> {
    match ss_arctis_pro_payload(raw, strip_zero).first().copied()? {
        0 => Some(None),
        step @ 1..=4 => Some(Some(ss_scale4(i32::from(step)))),
        _ => None,
    }
}

/// `prepend_zero` only applies to protocols whose first request byte is itself a report id
/// (`06 18`, `06 12`, `40 AA`, `D2`): on devices without numbered reports Windows wants a leading 0.
pub fn ss_build_request(protocol: SsProtocol, report_len: usize, prepend_zero: bool) -> Vec<u8> {
    let length = report_len.max(8);
    let mut buffer = vec![0u8; length];
    let offset = usize::from(prepend_zero);
    match protocol {
        SsProtocol::NovaPro => {
            buffer[0] = 0x06;
            buffer[1] = 0xB0;
        }
        SsProtocol::NovaProOmni => {
            buffer[0] = 0x01;
            buffer[1] = 0xB0;
        }
        SsProtocol::Nova7
        | SsProtocol::NovaDirect
        | SsProtocol::Nova4
        | SsProtocol::Nova5
        | SsProtocol::GameBuds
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
        SsProtocol::Arctis1 => {
            buffer[offset] = 0x06;
            buffer[offset + 1] = 0x12;
        }
        SsProtocol::ArctisPro => {
            buffer[offset] = 0x40;
            buffer[offset + 1] = 0xAA;
        }
        SsProtocol::MouseDirectRx | SsProtocol::MouseStepRx => buffer[1] = 0xD2,
        SsProtocol::MouseStepCable => buffer[1] = 0x92,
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
        SsProtocol::NovaProOmni => payload.len() >= 16 && payload[0] == 0x01 && payload[1] == 0xB0,
        SsProtocol::Nova7 | SsProtocol::NovaDirect => {
            // Do not reject `r[1] == 0x00`; power/charge state is carried in `r[3]`.
            payload.len() >= 7 && payload[0] == 0xB0 && payload[3] <= 0x03
        }
        SsProtocol::Nova4 => {
            payload.len() >= 7 && payload[0] == 0xB0 && matches!(payload[1], 0x01..=0x03)
        }
        SsProtocol::Arctis7Plus => {
            payload.len() >= 7 && payload[0] == 0xB0 && matches!(payload[1], 0x01..=0x03)
        }
        SsProtocol::Nova5 => {
            payload.len() >= 7 && payload[0] == 0xB0 && matches!(payload[1], 0x01..=0x03)
        }
        SsProtocol::GameBuds => payload.len() >= 7 && payload[0] == 0xB0,
        SsProtocol::ArctisLegacy => payload.len() >= 8 && payload[0] == 0x06 && payload[1] == 0x18,
        SsProtocol::Arctis1 => {
            payload.len() >= 4
                && payload[0] == 0x06
                && payload[1] == 0x12
                && !(payload[2] == 0x00
                    && payload[3] == 0x00
                    && payload.get(4).copied().unwrap_or(0) == 0x00)
        }
        SsProtocol::Arctis9 => {
            payload.len() >= 5
                && payload[0] == 0xAA
                && matches!(payload[1], 0x00 | 0x01)
                && payload[4] <= 1
        }
        SsProtocol::ArctisPro => !payload.is_empty() && payload[0] <= 4,
        SsProtocol::MouseDirectRx => payload.len() >= 3 && payload[0] == 0xD2 && payload[1] <= 2,
        SsProtocol::MouseStepRx => payload.len() >= 3 && payload[0] == 0xD2,
        SsProtocol::MouseStepCable => payload.len() >= 3 && payload[0] == 0x92,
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
            let connected = match status {
                0x01 => false,
                0x02 | 0x08 => true,
                _ => return None,
            };
            if connected && headset > 8 {
                return None;
            }
            Some(SsParsed {
                level: if connected { ss_scale8(headset) } else { 0.0 },
                charging: status == 0x02,
                connected,
                // On the Nova Pro base station, `0` means the spare charging bay is empty;
                // valid spare levels are `1..=8`.
                spare: (1..=8)
                    .contains(&spare)
                    .then(|| ss_scale8(i32::from(spare))),
            })
        }
        SsProtocol::NovaProOmni => {
            let connected = reply[14] == 0x08 && reply[15] != 0x01;
            let raw_headset = i32::from(reply[6]);
            if connected && raw_headset > 100 {
                return None;
            }
            let level = if connected {
                let clamped = raw_headset.min(99);
                percent_01(if clamped == 99 { 100 } else { clamped })
            } else {
                0.0
            };
            let spare = reply[7];
            Some(SsParsed {
                level,
                charging: connected && reply[15] == 0x02,
                connected,
                spare: (1..=100)
                    .contains(&spare)
                    .then(|| percent_01(i32::from(spare))),
            })
        }
        SsProtocol::Nova7 | SsProtocol::NovaDirect => {
            let (connected, charging) = match reply[3] {
                0x00 => (false, false),
                0x01 | 0x02 => (true, true),
                0x03 => (true, false),
                _ => return None,
            };
            if !connected {
                return Some(SsParsed {
                    level: 0.0,
                    charging: false,
                    connected: false,
                    spare: None,
                });
            }
            let raw_level = i32::from(reply[2]);
            let level = if protocol == SsProtocol::NovaDirect {
                if raw_level > 100 {
                    return None;
                }
                percent_01(raw_level)
            } else if raw_level <= 4 {
                ss_scale4(raw_level)
            } else if raw_level <= 100 {
                percent_01(raw_level)
            } else {
                return None;
            };
            Some(SsParsed {
                level,
                charging,
                connected: true,
                spare: None,
            })
        }
        SsProtocol::Nova4 => {
            let connected = reply[1] == 0x03;
            let step = i32::from(reply[2]);
            if connected && step > 4 {
                return None;
            }
            Some(SsParsed {
                level: if connected { ss_scale4(step) } else { 0.0 },
                charging: connected && reply[3] == 0x01,
                connected,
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
            if connected && step > 4 {
                return None;
            }
            Some(SsParsed {
                level: if connected { ss_scale4(step) } else { 0.0 },
                charging: connected && reply[3] == 0x01,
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
            if connected && level > 100 {
                return None;
            }
            Some(SsParsed {
                level: if connected { percent_01(level) } else { 0.0 },
                charging: connected && reply[4] == 0x01,
                connected,
                spare: None,
            })
        }
        SsProtocol::GameBuds => {
            let left = (reply[3] == 0x03).then_some(reply[5]).filter(|&v| v <= 100);
            let right = (reply[4] == 0x03).then_some(reply[6]).filter(|&v| v <= 100);
            if (reply[3] == 0x03 && left.is_none()) || (reply[4] == 0x03 && right.is_none()) {
                return None;
            }
            let min_level = match (left, right) {
                (Some(l), Some(r)) => Some(l.min(r)),
                (Some(l), None) => Some(l),
                (None, Some(r)) => Some(r),
                (None, None) => None,
            };
            match min_level {
                Some(level) => Some(SsParsed {
                    level: percent_01(i32::from(level)),
                    charging: false,
                    connected: true,
                    spare: None,
                }),
                None => Some(SsParsed {
                    level: 0.0,
                    charging: false,
                    connected: false,
                    spare: None,
                }),
            }
        }
        SsProtocol::ArctisLegacy => {
            let level = i32::from(reply[2]);
            if level == 0 {
                return Some(SsParsed {
                    level: 0.0,
                    charging: false,
                    connected: false,
                    spare: None,
                });
            }
            if level > 100 {
                return None;
            }
            Some(SsParsed {
                level: percent_01(level),
                charging: false,
                connected: true,
                spare: None,
            })
        }
        SsProtocol::Arctis1 => {
            if reply[2] == 0x01 {
                return Some(SsParsed {
                    level: 0.0,
                    charging: false,
                    connected: false,
                    spare: None,
                });
            }
            let level = i32::from(reply[3]);
            if level > 100 {
                return None;
            }
            let charging = reply.get(4).copied().unwrap_or(0) == 0x01;
            Some(SsParsed {
                level: percent_01(level),
                charging,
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
            let raw_level = i32::from(reply[3]).clamp(0x64, 0x9A);
            let percent = ((raw_level - 0x64) * 100 + (0x9A - 0x64) / 2) / (0x9A - 0x64);
            Some(SsParsed {
                level: percent_01(percent.clamp(0, 100)),
                charging: reply[4] == 0x01,
                connected: true,
                spare: None,
            })
        }
        SsProtocol::ArctisPro => {
            let headset = i32::from(reply[0]);
            if headset > 4 {
                return None;
            }
            Some(SsParsed {
                // Step 0 is a genuine "critical" headset level, not a disconnect.
                level: ss_scale4(headset),
                charging: false,
                connected: true,
                spare: None,
            })
        }
        // `FF` means that the level is not known yet.
        SsProtocol::MouseDirectRx => (1..=100).contains(&reply[2]).then(|| SsParsed {
            level: percent_01(i32::from(reply[2])),
            charging: reply[1] != 0,
            connected: true,
            spare: None,
        }),
        SsProtocol::MouseStepRx | SsProtocol::MouseStepCable => {
            // Steps of five percent, one-based. A switched-off mouse answers `7F`.
            let step = i32::from(reply[1] & 0x7F);
            (1..=21).contains(&step).then(|| SsParsed {
                level: percent_01((step - 1) * 5),
                charging: reply[1] & 0x80 != 0,
                connected: true,
                spare: None,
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
        if !filter(device)
            || is_ignored_wired_product(&device.product)
            || is_playstation_bluetooth(device)
            || is_nintendo_bluetooth(device)
        {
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
    let mut seen = HashSet::new();
    // Bug SS1: Apex Pro Mini / TKL 2023 use listen-only GetInputReport(0) on FFC1:0001
    // and must NEVER receive mouse 0xD2 writes.
    let mut result = probe_steelseries_apex_keyboards(devices, cancel, &budget, &mut seen);
    let candidates = ss_select_candidates(devices);
    result.extend(ss_probe_candidates(
        &candidates,
        |device, protocol, remaining_devices| {
            if budget.expired(cancel)
                || is_steelseries_apex_pid(device.pid)
                || seen.contains(&device.id("hid"))
            {
                return None;
            }
            let session = HidSession::open(&device.path, false)?;
            let out_len = device.output_len as usize;
            let in_len = (device.input_len as usize).max(8);

            if protocol == SsProtocol::ArctisPro {
                let per_step = budget.remaining_ms().min(220);
                if per_step < 40 {
                    return None;
                }
                let try_link = |prepend_zero: bool| -> Option<(bool, bool)> {
                    if budget.expired(cancel) {
                        return None;
                    }
                    drain_input_reports(&session, in_len);
                    let req = ss_build_arctis_pro_request(0x41, out_len, prepend_zero);
                    let mut resp = vec![0u8; in_len];
                    let len = session.transact(
                        &req,
                        &mut resp,
                        per_step.min(budget.remaining_ms()),
                        |pkt| ss_arctis_pro_parse_link(pkt, prepend_zero).is_some(),
                        cancel,
                    )?;
                    ss_arctis_pro_parse_link(&resp[..len], prepend_zero)
                        .map(|on| (on, prepend_zero))
                };
                let (connected, prepend_zero) = try_link(false).or_else(|| try_link(true))?;
                let level = if connected && !budget.expired(cancel) {
                    let req = ss_build_arctis_pro_request(0x40, out_len, prepend_zero);
                    let mut resp = vec![0u8; in_len];
                    session
                        .transact(
                            &req,
                            &mut resp,
                            per_step.min(budget.remaining_ms()),
                            |pkt| ss_arctis_pro_parse_headset(pkt, prepend_zero).is_some(),
                            cancel,
                        )
                        .and_then(|len| ss_arctis_pro_parse_headset(&resp[..len], prepend_zero))
                } else {
                    None
                };
                let spare = if !budget.expired(cancel) {
                    let req = ss_build_arctis_pro_request(0x42, out_len, prepend_zero);
                    let mut resp = vec![0u8; in_len];
                    session
                        .transact(
                            &req,
                            &mut resp,
                            per_step.min(budget.remaining_ms()),
                            |pkt| ss_arctis_pro_parse_spare(pkt, prepend_zero).is_some(),
                            cancel,
                        )
                        .and_then(|len| ss_arctis_pro_parse_spare(&resp[..len], prepend_zero))
                        .flatten()
                } else {
                    None
                };
                if connected {
                    let level = level?;
                    return Some(SsParsed {
                        level,
                        charging: false,
                        connected: true,
                        spare,
                    });
                }
                return Some(SsParsed {
                    level: 0.0,
                    charging: false,
                    connected: false,
                    spare,
                });
            }

            let (timeout_ms, max_reads) =
                if matches!(protocol, SsProtocol::NovaPro | SsProtocol::NovaProOmni) {
                    let slice = budget.remaining_ms() / (remaining_devices as u32).max(1);
                    (slice.clamp(250, 900).min(budget.remaining_ms()), 64usize)
                } else {
                    (budget.remaining_ms().min(250), 4usize)
                };
            let try_query = |prepend_zero: bool| {
                if budget.expired(cancel) {
                    return None;
                }
                drain_input_reports(&session, in_len);
                let request = ss_build_request(protocol, out_len, prepend_zero);
                let mut response = vec![0u8; in_len];
                let effective_timeout = timeout_ms.min(budget.remaining_ms());
                if effective_timeout < 40 {
                    return None;
                }
                session
                    .transact_bounded(
                        &request,
                        &mut response,
                        effective_timeout,
                        max_reads,
                        |packet| ss_valid_packet(protocol, packet),
                        cancel,
                    )
                    .and_then(|len| ss_parse(protocol, &response[..len]))
            };
            // `00 B0` / `00 20` already lead with report id 0; `06 B0` / `01 B0` carry their own
            // report id; the remaining commands are tried numbered first, then report-id-0 prefixed.
            if ss_uses_report_id_zero(protocol)
                || matches!(protocol, SsProtocol::NovaPro | SsProtocol::NovaProOmni)
            {
                try_query(false)
            } else {
                try_query(false).or_else(|| try_query(true))
            }
        },
    ));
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

/// ROG OMNI / SpeedNova receivers: one dongle carries a keyboard and a mouse on separate collections.
const ASUS_OMNI_RECEIVER_PIDS: [u16; 2] = [ASUS_OMNI_PID, ASUS_SPEEDNOVA_PID];

/// How one ROG vendor interface is asked for its battery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsusRogQuery {
    Mouse { report_id: u8 },
    Keyboard { report_id: u8 },
    RaikiriController,
}

impl AsusRogQuery {
    pub(crate) fn report_id(self) -> u8 {
        match self {
            Self::Mouse { report_id } | Self::Keyboard { report_id } => report_id,
            Self::RaikiriController => 0xB0,
        }
    }

    pub(crate) fn command(self) -> u8 {
        match self {
            Self::Mouse { .. } => ASUS_CMD_GET_BATTERY,
            Self::Keyboard { .. } => ASUS_CMD_GET_KEYBOARD_POWER,
            Self::RaikiriController => 0x04,
        }
    }

    pub fn device_kind(self) -> WirelessDeviceKind {
        match self {
            Self::Mouse { .. } => WirelessDeviceKind::Mouse,
            Self::Keyboard { .. } => WirelessDeviceKind::Keyboard,
            Self::RaikiriController => WirelessDeviceKind::Gamepad,
        }
    }
}

pub fn is_asus_omni_receiver(pid: u16) -> bool {
    ASUS_OMNI_RECEIVER_PIDS.contains(&pid)
}

/// Picks the battery query for a listed ROG vendor interface; `None` means it is not a
/// listed mouse/keyboard/controller interface (headsets, deferred Claymore II `1A05`,
/// wrong interface index, or OMNI control collection). Cabled wireless ROG devices are
/// allowed so their charging level is reported (Bug A4).
pub fn asus_rog_query(pid: u16, device_path: &str) -> Option<AsusRogQuery> {
    if !is_asus_supported_pid(pid) {
        return None;
    }
    if pid == ASUS_RAIKIRI_II_PID {
        let mi_ok = hid_interface_index(device_path).is_none_or(|mi| mi == 4);
        return mi_ok.then_some(AsusRogQuery::RaikiriController);
    }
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
    if is_asus_rog_keyboard_pid(pid) {
        let mi = hid_interface_index(device_path);
        let lower = device_path.to_ascii_lowercase();
        if ASUS_OMNI_CAPABLE_KEYBOARD_DONGLES.contains(&pid)
            && mi == Some(2)
            && (lower.contains("&col02") || !lower.contains("&col"))
        {
            return Some(AsusRogQuery::Keyboard { report_id: 0x02 });
        }
        return (ASUS_ANY_IFACE_KEYBOARDS.contains(&pid) || mi.is_none_or(|m| m == 1))
            .then_some(AsusRogQuery::Keyboard { report_id: 0 });
    }
    let req_mi = asus_required_interface(pid);
    if hid_interface_index(device_path).is_some_and(|mi| mi != req_mi) {
        return None;
    }
    Some(AsusRogQuery::Mouse { report_id: 0 })
}

/// Pair-list query on an OMNI receiver's `mi_02&col01` collection; the reply lists the paired
/// peripherals as 4-byte slots from byte 5, each starting with a little-endian product id.
pub const ASUS_OMNI_PAIR_LIST_REQUEST: [u8; 4] = [0x01, 0xA0, 0x00, 0x00];

/// Product ids of the peripherals paired with an OMNI receiver, from its pair-list reply
/// (4-byte LE records starting at byte 5: `off = 5, 9, 13, ...`, stopping at `0x0000`).
pub fn parse_asus_omni_pair_list(reply: &[u8]) -> Vec<u16> {
    if reply.len() < 7 || reply[0] != ASUS_OMNI_PAIR_LIST_REQUEST[0] || reply[1] != 0xA0 {
        return Vec::new();
    }
    let mut pids = Vec::new();
    let mut off = 5usize;
    while off + 1 < reply.len() {
        let pid = u16::from_le_bytes([reply[off], reply[off + 1]]);
        if pid == 0 {
            break;
        }
        pids.push(pid);
        off += 4;
    }
    pids
}

/// Model name of the paired peripheral that answers `query` on an OMNI receiver.
pub fn asus_omni_model_name(query: AsusRogQuery, paired: &[u16]) -> Option<&'static str> {
    asus_omni_paired_pid(query, paired).map(|(_, name)| name)
}

/// Output report: report id, command category, command, zero padding.
pub fn build_asus_request(query: AsusRogQuery, report_len: usize) -> Vec<u8> {
    if query == AsusRogQuery::RaikiriController {
        return build_raikiri_ii_request(report_len);
    }
    let mut packet = vec![0u8; report_len.max(64)];
    packet[0] = query.report_id();
    packet[1] = ASUS_CMD_CATEGORY;
    packet[2] = query.command();
    packet
}

/// Whether an input report answers `query` (an `FF AA` error reply does not).
pub fn is_asus_reply(query: AsusRogQuery, reply: &[u8]) -> bool {
    if query == AsusRogQuery::RaikiriController {
        return parse_raikiri_ii_reply(reply).is_some();
    }
    reply.len() >= 10
        && ((reply[0] == query.report_id()
            && reply[1] == ASUS_CMD_CATEGORY
            && reply[2] == query.command())
            || (query.report_id() == 0
                && reply[0] == ASUS_CMD_CATEGORY
                && reply[1] == query.command()))
}

/// `(level, charging)` from a reply to `query`. A zero level without charging is a peripheral
/// that is asleep or not paired, which reports nothing useful.
pub fn parse_asus_rog_reply(query: AsusRogQuery, reply: &[u8]) -> Option<(u8, bool)> {
    parse_asus_rog_reply_for_pid(0, query, reply)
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
// 2. Corsair (VID 0x1B1C, Bragi 0xFF42 property 0x000F/0x0010, legacy 0xFFC5)
// ---------------------------------------------------------------------------------------------

pub const CORSAIR_VID: u16 = 0x1B1C;
pub const BRAGI_USAGE_PAGE: u16 = 0xFF42;
pub const CORSAIR_LEGACY_USAGE_PAGE: u16 = 0xFFC5;
pub const BRAGI_PROPERTY_LEVEL: u16 = 0x000F;
pub const BRAGI_PROPERTY_STATUS: u16 = 0x0010;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CorsairHeadsetProtocol {
    /// Legacy Void / Void Pro / Void Elite / HS70 (`0xFFC5:0x0001`, fallback `0xFF00`).
    LegacyVoid,
    /// Bragi Report-ID-`0x02` headsets on `0xFF42:0x0001`.
    BragiHeadset {
        routes: &'static [u8],
        required_iface: Option<u8>,
        wired: bool,
        value_32bit: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CorsairHeadsetProfile {
    pub pid: u16,
    pub default_name: &'static str,
    pub protocol: CorsairHeadsetProtocol,
}

const fn ch_legacy(pid: u16, default_name: &'static str) -> CorsairHeadsetProfile {
    CorsairHeadsetProfile {
        pid,
        default_name,
        protocol: CorsairHeadsetProtocol::LegacyVoid,
    }
}

const fn ch_bragi(
    pid: u16,
    default_name: &'static str,
    routes: &'static [u8],
    required_iface: Option<u8>,
    wired: bool,
    value_32bit: bool,
) -> CorsairHeadsetProfile {
    CorsairHeadsetProfile {
        pid,
        default_name,
        protocol: CorsairHeadsetProtocol::BragiHeadset {
            routes,
            required_iface,
            wired,
            value_32bit,
        },
    }
}

pub const CORSAIR_HEADSET_PROFILES: &[CorsairHeadsetProfile] = &[
    // Legacy Void / Void Pro / Void Elite / HS70 (`0xFFC5:0x0001`, fallback `0xFF00`)
    ch_legacy(0x0A14, "Corsair Void Wireless"),
    ch_legacy(0x0A16, "Corsair Void Pro Wireless"),
    ch_legacy(0x0A17, "Corsair Void Pro RGB Wireless"),
    ch_legacy(0x0A1A, "Corsair Void Pro RGB Wireless SE"),
    ch_legacy(0x0A1D, "Corsair Void RGB Wireless"),
    ch_legacy(0x0A2B, "Corsair Void Pro Wireless"),
    ch_legacy(0x0A38, "Corsair HS70 Wireless"),
    ch_legacy(0x0A4F, "Corsair HS70 Pro Wireless"),
    ch_legacy(0x0A51, "Corsair Void Elite Wireless"),
    ch_legacy(0x0A52, "Corsair Void Elite Wireless"),
    ch_legacy(0x0A55, "Corsair Void Elite Wireless"),
    ch_legacy(0x0A56, "Corsair Void Elite RGB Wireless"),
    ch_legacy(0x0A75, "Corsair HS70 Wireless"),
    ch_legacy(0x1B23, "Corsair Void Wireless"),
    ch_legacy(0x1B27, "Corsair Void Wireless"),
    ch_legacy(0x1B29, "Corsair Void Wireless"),
    ch_legacy(0x1B2A, "Corsair Void Wireless"),
    // Bragi Report-ID-0x02 Headsets (`0xFF42:0x0001`)
    ch_bragi(
        0x0A3D,
        "Corsair Virtuoso RGB Wireless SE",
        &[0x08, 0x09],
        None,
        true,
        false,
    ),
    ch_bragi(
        0x0A3E,
        "Corsair Virtuoso RGB Wireless SE",
        &[0x09, 0x08],
        None,
        false,
        false,
    ),
    ch_bragi(
        0x0A3F,
        "Corsair Virtuoso RGB Wireless SE",
        &[0x08, 0x09],
        None,
        true,
        false,
    ),
    ch_bragi(
        0x0A40,
        "Corsair Virtuoso RGB Wireless SE",
        &[0x09, 0x08],
        None,
        false,
        false,
    ),
    ch_bragi(
        0x0A41,
        "Corsair Virtuoso RGB Wireless",
        &[0x08, 0x09],
        None,
        true,
        true,
    ),
    ch_bragi(
        0x0A42,
        "Corsair Virtuoso RGB Wireless",
        &[0x09, 0x08],
        None,
        false,
        false,
    ),
    ch_bragi(
        0x0A43,
        "Corsair Virtuoso RGB Wireless",
        &[0x08, 0x09],
        None,
        true,
        true,
    ),
    ch_bragi(
        0x0A44,
        "Corsair Virtuoso RGB Wireless",
        &[0x09, 0x08],
        None,
        false,
        false,
    ),
    ch_bragi(
        0x0A62,
        "Corsair Virtuoso RGB Wireless XT",
        &[0x08, 0x09],
        None,
        true,
        true,
    ),
    ch_bragi(
        0x0A64,
        "Corsair Virtuoso RGB Wireless XT",
        &[0x09, 0x08],
        None,
        false,
        false,
    ),
    ch_bragi(
        0x0A69,
        "Corsair HS80 RGB Wireless",
        &[0x08],
        None,
        true,
        false,
    ),
    ch_bragi(
        0x0A6A,
        "Corsair HS80 RGB Wireless",
        &[0x08],
        None,
        true,
        false,
    ),
    ch_bragi(
        0x0A6B,
        "Corsair HS80 RGB Wireless",
        &[0x09],
        None,
        false,
        false,
    ),
    ch_bragi(
        0x0A73,
        "Corsair HS80 RGB Wireless",
        &[0x09],
        None,
        false,
        false,
    ),
    ch_bragi(
        0x0A97,
        "Corsair HS80 Max Wireless",
        &[0x09],
        Some(4),
        false,
        false,
    ),
    ch_bragi(
        0x2A0F,
        "Corsair HS80 Max Wireless",
        &[0x09],
        Some(4),
        false,
        false,
    ),
    ch_bragi(
        0x2A02,
        "Corsair Virtuoso Max Wireless",
        &[0x09],
        Some(4),
        false,
        false,
    ),
    ch_bragi(
        0x2A03,
        "Corsair Virtuoso Max Wireless",
        &[0x09],
        Some(4),
        false,
        false,
    ),
    ch_bragi(
        0x2A08,
        "Corsair Void v2 Wireless",
        &[0x09],
        Some(4),
        false,
        false,
    ),
    ch_bragi(
        0x2A0C,
        "Corsair HS80 Max Wireless",
        &[0x09],
        Some(3),
        false,
        false,
    ),
    ch_bragi(
        0x2A1A,
        "Corsair HS80 Max v2 Wireless",
        &[0x09],
        Some(3),
        false,
        false,
    ),
    ch_bragi(
        0x2A12,
        "Corsair Void Max Wireless v2",
        &[0x09],
        Some(3),
        false,
        false,
    ),
    ch_bragi(
        0x2A05,
        "Corsair Void Max Wireless v2",
        &[0x09],
        Some(3),
        false,
        false,
    ),
];

pub fn corsair_headset_profile(pid: u16) -> Option<CorsairHeadsetProfile> {
    CORSAIR_HEADSET_PROFILES
        .iter()
        .copied()
        .find(|p| p.pid == pid)
}

/// Checks whether a HID collection matches a Corsair headset or peripheral rule.
/// Shared by `probe_corsair` and `--dump-wireless-hid`.
pub fn corsair_collection_match(device: &HidDevice) -> Result<&'static str, &'static str> {
    if device.vid != CORSAIR_VID {
        return Err("vid");
    }
    if let Some(profile) = corsair_headset_profile(device.pid) {
        return match profile.protocol {
            CorsairHeadsetProtocol::LegacyVoid => {
                let page_ok = (device.usage_page == CORSAIR_LEGACY_USAGE_PAGE
                    && device.usage == 0x0001)
                    || device.usage_page == 0xFF00;
                if !page_ok {
                    return Err("usage_page_or_usage");
                }
                if device.input_len < 5 || device.output_len < 2 {
                    return Err("report_length");
                }
                Ok(if device.usage_page == CORSAIR_LEGACY_USAGE_PAGE {
                    "ffc5+length"
                } else {
                    "ff00_fallback+length"
                })
            }
            CorsairHeadsetProtocol::BragiHeadset { required_iface, .. } => {
                if device.usage_page != BRAGI_USAGE_PAGE || device.usage != 0x0001 {
                    return Err("usage_page_or_usage");
                }
                if !matches!(device.input_len, 64 | 65) || !matches!(device.output_len, 64 | 65) {
                    return Err("report_length");
                }
                if let Some(expected) = required_iface
                    && let Some(actual) = hid_interface_number(&device.path)
                    && actual != expected
                {
                    return Err("interface");
                }
                Ok("bragi_headset+length")
            }
        };
    }
    let io64 = matches!(device.input_len, 64 | 65) && matches!(device.output_len, 64 | 65);
    if is_corsair_compx_collection(device) {
        Ok("compx17")
    } else if is_corsair_slipstream_v2_collection(device) {
        Ok("slipstream_v2")
    } else if is_corsair_bragi_v1_collection(device) {
        Ok("usage+length")
    } else if device.usage_page == CORSAIR_LEGACY_USAGE_PAGE {
        if io64 {
            Ok("usage+length")
        } else {
            Err("report_length")
        }
    } else if is_corsair_bragi_v1_pid(device.pid) || is_corsair_slipstream_v2_pid(device.pid) {
        if device.usage_page != BRAGI_USAGE_PAGE || device.usage != BRAGI_USAGE {
            Err("usage_page_or_usage")
        } else {
            Err("report_length")
        }
    } else if is_corsair_compx_pid(device.pid) {
        if device.usage_page != 0xFF02 || device.usage != 0x0002 {
            Err("usage_page_or_usage")
        } else {
            Err("report_length")
        }
    } else {
        Err("pid")
    }
}

/// Filters and orders Corsair HID collections: skips legacy `0xFF00` fallback whenever
/// `0xFFC5:0x0001` exists on the same physical headset, and prefers non-zero interfaces for
/// multi-interface Bragi headsets.
pub fn corsair_select_candidates(devices: &[HidDevice]) -> Vec<&HidDevice> {
    let has_ffc5: HashSet<String> = devices
        .iter()
        .filter(|d| {
            d.vid == CORSAIR_VID
                && d.usage_page == CORSAIR_LEGACY_USAGE_PAGE
                && d.usage == 0x0001
                && d.input_len >= 5
                && d.output_len >= 2
                && corsair_headset_profile(d.pid)
                    .is_some_and(|p| matches!(p.protocol, CorsairHeadsetProtocol::LegacyVoid))
        })
        .map(|d| d.id("hid"))
        .collect();

    let mut group_order: HashMap<String, usize> = HashMap::new();
    let mut selected: Vec<(usize, u8, &HidDevice)> = Vec::new();
    for device in devices {
        if is_ignored_wired_product(&device.product) || corsair_collection_match(device).is_err() {
            continue;
        }
        let key = device.id("hid");
        if device.usage_page == 0xFF00 && has_ffc5.contains(&key) {
            continue;
        }
        let next_group = group_order.len();
        let group = *group_order.entry(key).or_insert(next_group);
        let priority = match corsair_headset_profile(device.pid).map(|p| p.protocol) {
            Some(CorsairHeadsetProtocol::LegacyVoid) => {
                u8::from(device.usage_page != CORSAIR_LEGACY_USAGE_PAGE)
            }
            Some(CorsairHeadsetProtocol::BragiHeadset {
                required_iface: None,
                ..
            }) => u8::from(hid_interface_number(&device.path) == Some(0)),
            _ => 0,
        };
        selected.push((group, priority, device));
    }
    selected.sort_by_key(|(group, priority, _)| (*group, *priority));
    selected.into_iter().map(|(_, _, d)| d).collect()
}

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

/// Bragi headset `GET` request carrying Report ID `0x02`:
/// `[0x02, route, 0x02, prop_lo, ...]` for numbered 64-byte collections or
/// `[0x00, 0x02, route, 0x02, prop_lo, ...]` for unnumbered 65-byte collections.
pub fn build_bragi_headset_request(route: u8, property: u16, report_len: usize) -> Vec<u8> {
    let len = report_len.max(64);
    let mut packet = vec![0u8; len];
    let offset = usize::from(len == 65);
    packet[offset] = 0x02;
    packet[offset + 1] = route;
    packet[offset + 2] = 0x02;
    packet[offset + 3] = (property & 0xFF) as u8;
    packet[offset + 4] = (property >> 8) as u8;
    packet
}

/// Strips a leading Windows `0x00` report-id byte from a 65-byte Bragi headset reply.
pub fn corsair_bragi_headset_payload(reply: &[u8]) -> &[u8] {
    if reply.len() >= 7 && reply[0] == 0x00 && reply[1] == 0x01 {
        &reply[1..]
    } else {
        reply
    }
}

/// Validates a Bragi headset `GET` reply: Report ID `0x01`, channel `route - 0x08`,
/// command echo `0x02`, status `0x00` (`0x05`/`0x09` rejected).
pub fn is_bragi_headset_reply(reply: &[u8], route: u8) -> bool {
    let r = corsair_bragi_headset_payload(reply);
    r.len() >= 6 && r[0] == 0x01 && r[1] == route.wrapping_sub(0x08) && r[2] == 0x02 && r[3] == 0x00
}

/// Extracts `(raw_value, reply_prefix_6)` from a validated Bragi headset reply.
pub fn parse_bragi_headset_value(
    reply: &[u8],
    route: u8,
    value_32bit: bool,
) -> Option<(u32, [u8; 6])> {
    if !is_bragi_headset_reply(reply, route) {
        return None;
    }
    let r = corsair_bragi_headset_payload(reply);
    let value = if value_32bit {
        if r.len() < 8 {
            return None;
        }
        u32::from_le_bytes([r[4], r[5], r[6], r[7]])
    } else {
        u32::from(u16::from_le_bytes([r[4], r[5]]))
    };
    let prefix = [r[0], r[1], r[2], r[3], r[4], r[5]];
    Some((value, prefix))
}

/// Late-reply guard for Bragi property `0x10` (charge status): replies do not echo the
/// property id, so if bytes `0..6` match the immediately preceding `0x0F` level reply,
/// skip it so a late `0..=3` tenths-of-a-percent packet is never misread as charge state.
pub fn is_bragi_headset_charge_reply(
    reply: &[u8],
    route: u8,
    previous_level_prefix: &[u8; 6],
) -> bool {
    if !is_bragi_headset_reply(reply, route) {
        return false;
    }
    let r = corsair_bragi_headset_payload(reply);
    &r[..6] != previous_level_prefix
}

/// Strips a leading report-id byte: double-header `00 01 <slot> 02`, single-header
/// `00`/`01`/`02` before a routed Bragi frame (`<route|channel> 02 <status>`), or `00`
/// before a legacy `C9 64` / `64 ...` block.
pub fn corsair_framing(reply: &[u8]) -> &[u8] {
    corsair_framing_v2(reply)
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

/// Property `0x0010` is the charge state: `1` = charging, `2` = on battery, `3` = full (charging).
/// Anything else is not a charge state (and never a level).
pub fn bragi_charging_state(raw: u16) -> Option<bool> {
    match raw {
        1 | 3 => Some(true),
        2 => Some(false),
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

/// Legacy Void / HS70 status block answering `C9 64`: byte 0 == `0x64` (after optional
/// leading `0x00`).
pub fn is_corsair_legacy_reply(reply: &[u8]) -> bool {
    let r = corsair_framing(reply);
    r.len() >= 5 && r[0] == 0x64
}

/// Legacy Void / HS70 layout: `r[0] == 0x64`, `r[2] & 0x7F` = level (`<= 100`, bit 7 is
/// mic-boom flag), `r[3] == 0xB1` (rejects disconnected link codes `49`/`51`/`52` and other
/// non-`0xB1` replies), `r[4]` = state (`0` offline, `1`/`2`/`3` on battery / critical,
/// `4`/`5` charging).
pub fn parse_corsair_legacy(reply: &[u8], id: &str, name: &str) -> Option<BatteryReading> {
    if !is_corsair_legacy_reply(reply) {
        return None;
    }
    let r = corsair_framing(reply);
    if r[3] != 0xB1 {
        return None;
    }
    let level = r[2] & 0x7f;
    let charging = matches!(r[4], 4 | 5);
    if !matches!(r[4], 1..=5) || level > 100 {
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
    if d.vendor_id != CORSAIR_VID {
        return false;
    }
    (d.usage_page == BRAGI_USAGE_PAGE && matches!(d.input_report_length, 64 | 65))
        || (d.usage_page == CORSAIR_LEGACY_USAGE_PAGE && d.input_report_length >= 5)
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
    if (vendor_id == 0x258A && (0x2011..=0x2022).contains(&product_id))
        || crate::wireless_battery::mice::is_catalog_pid(vendor_id, product_id)
    {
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

pub fn parse_gamepad(
    vendor: u16,
    product: u16,
    report: &[u8],
    id: &str,
    name: &str,
) -> Option<BatteryReading> {
    match (vendor, product) {
        (SONY_VID, DUALSENSE_PID | DUALSENSE_EDGE_PID) => parse_dualsense(report, id, name),
        (SONY_VID, DS4_V1_PID | DS4_ALT_PID | DS4_V2_PID | DS4_DONGLE_PID) => {
            parse_dualshock4_for_pid(product, report, id, name)
        }
        (NINTENDO_VID, SWITCH_PRO_PID | JOYCON_L_PID | JOYCON_R_PID) => {
            parse_nintendo_report(product, report, id, name)
        }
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
