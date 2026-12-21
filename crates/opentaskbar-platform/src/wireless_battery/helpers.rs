#![allow(clippy::redundant_closure_for_method_calls)]
use crate::wireless_battery::*;

/// Reads either this port's snake_case cache key or the reference PascalCase
/// `WirelessDeviceReading` property of the same name.
pub fn cache_field<'a>(
    value: &'a serde_json::Value,
    snake: &str,
    pascal: &str,
) -> Option<&'a serde_json::Value> {
    value.get(snake).or_else(|| value.get(pascal))
}

use opentaskbar_core::{civil_from_days, days_from_civil};

/// Parses the `DateTimeOffset` text reference writes for `SampledAt` into Unix seconds.
/// Fractional seconds are irrelevant at the 30-minute stale threshold.
pub fn reference_timestamp_secs(text: &str) -> Option<u64> {
    let digits = |at: usize, len: usize| -> Option<i64> { text.get(at..at + len)?.parse().ok() };
    let (year, month, day) = (digits(0, 4)?, digits(5, 2)?, digits(8, 2)?);
    let (hour, minute, second) = (digits(11, 2)?, digits(14, 2)?, digits(17, 2)?);
    let mut secs = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second;
    if let Some(offset_at) = text[19..].find(['+', '-']) {
        let sign_at = 19 + offset_at;
        let offset = &text[sign_at..];
        let offset_hour = offset.get(1..3)?.parse::<i64>().ok()?;
        let offset_minute = offset.get(4..6)?.parse::<i64>().ok()?;
        // Local time = UTC + offset, therefore UTC = local - offset.
        if offset.starts_with('-') {
            secs += offset_hour * 3_600 + offset_minute * 60;
        } else {
            secs -= offset_hour * 3_600 + offset_minute * 60;
        }
    }
    u64::try_from(secs).ok()
}

pub fn unix_secs_to_rfc3339(secs: u64) -> String {
    let secs = secs as i64;
    let (year, month, day) = civil_from_days(secs.div_euclid(86_400));
    let time = secs.rem_euclid(86_400);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        time / 3600,
        (time % 3600) / 60,
        time % 60
    )
}

/// XInput yalnızca kaba seviye verir; yüzde üretmek yerine arayüz bu metni göstermelidir.
pub fn coarse_level_text(source: BatterySource, level_01: f32) -> Option<&'static str> {
    if source != BatterySource::XInput {
        return None;
    }
    match level_01 {
        x if x <= 0.05 => Some("Empty"),
        x if x <= 0.20 => Some("Low"),
        x if x <= 0.60 => Some("Medium"),
        _ => Some("Full"),
    }
}

pub fn ascii_z(text: &str) -> Vec<u8> {
    text.bytes().chain(Some(0)).collect()
}

pub fn invalid(handle: Handle) -> bool {
    handle == 0 || handle == INVALID_HANDLE
}

pub fn clamp01(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

pub fn percent_01(value: i32) -> f32 {
    clamp01(value as f32 / 100.0)
}

pub fn reading(
    id: String,
    name: String,
    level_01: f32,
    is_connected: bool,
    is_charging: bool,
    source: BatterySource,
) -> WirelessReading {
    let device_kind =
        crate::wireless_vendors_ext::classify_wireless_device_kind(0, 0, &name, source, &id);
    WirelessReading {
        id,
        name,
        level_01: clamp01(level_01),
        sampled_at: Instant::now(),
        is_connected,
        is_charging,
        source,
        stale: false,
        device_kind,
        secondary_level: None,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn reading_with_meta(
    id: String,
    name: String,
    level_01: f32,
    is_connected: bool,
    is_charging: bool,
    source: BatterySource,
    device_kind: WirelessDeviceKind,
    secondary_level: Option<f32>,
) -> WirelessReading {
    WirelessReading {
        id,
        name,
        level_01: clamp01(level_01),
        sampled_at: Instant::now(),
        is_connected,
        is_charging,
        source,
        stale: false,
        device_kind,
        secondary_level: secondary_level.map(clamp01),
    }
}

pub fn utf16_from_bytes(bytes: &[u8]) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let unit = u16::from_le_bytes([pair[0], pair[1]]);
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    String::from_utf16_lossy(&units)
}

pub fn utf16_from_detail(bytes: &[u8]) -> String {
    if bytes.len() <= 4 {
        return String::new();
    }
    utf16_from_bytes(&bytes[4..])
}

/// Kimlik normalize etme: VID:PID:serial, serial yoksa cihaz yolunun stabilize edilmiş hash'i.
pub fn build_device_id(prefix: &str, vid: u16, pid: u16, serial: &str, path: &str) -> String {
    let mut clean: String = serial
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if clean.len() > 16 {
        clean = clean[clean.len() - 16..].to_owned();
    }
    if clean.is_empty() {
        clean = format!("{:08X}", fnv1a_u32(path.as_bytes()));
    }
    format!(
        "{prefix}:{vid:04X}:{pid:04X}:{}",
        clean.to_ascii_uppercase()
    )
}

pub fn fnv1a_u32(bytes: &[u8]) -> u32 {
    let mut hash = 0x811C_9DC5u32;
    for &byte in bytes {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

pub fn normalize_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// Wired-only device filter: excludes empty names and the wired-only Wraith W75 keyboard.
/// USB-cabled wireless peripherals (which often include "Wired" in their USB descriptor while
/// charging) are intentionally allowed (Bug G1).
pub fn is_ignored_wired_device(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.is_empty() || lower.contains("wraith w75")
}

pub fn is_ignored_wired_product(product: &str) -> bool {
    !product.trim().is_empty() && is_ignored_wired_device(product)
}

pub fn is_ignored_wired_reading(reading: &WirelessReading) -> bool {
    if is_ignored_wired_device(&reading.name) {
        return true;
    }
    let upper = reading.id.to_ascii_uppercase();
    upper.contains("2E3C") && upper.contains("C368")
}

pub fn canonical_key(reading: &WirelessReading) -> String {
    physical_key(&reading.id)
}

/// Physical identity of a reading. HID ids (`<provider>:VVVV:PPPP:<serial|container>[:slot]`)
/// collapse across providers onto `hid:VVVV:PPPP:...`; Bluetooth ids are already physical
/// (`bt:<address>[#component]`). Display names never participate, so two identical-name
/// peripherals stay two rows.
pub fn physical_key(id: &str) -> String {
    let id = id.trim().to_ascii_lowercase();
    if let Some((_, rest)) = id.split_once(':')
        && rest
            .split(':')
            .take(2)
            .filter(|p| p.len() == 4 && p.bytes().all(|b| b.is_ascii_hexdigit()))
            .count()
            == 2
    {
        return format!("hid:{rest}");
    }
    id
}

pub fn source_priority(source: BatterySource) -> u8 {
    source.priority()
}

pub fn prefer(candidate: &WirelessReading, existing: &WirelessReading) -> bool {
    if candidate.is_connected != existing.is_connected {
        return candidate.is_connected;
    }
    if candidate.stale != existing.stale {
        return !candidate.stale;
    }
    let (c_known, e_known) = (
        candidate.level_percent_opt().is_some(),
        existing.level_percent_opt().is_some(),
    );
    if c_known != e_known {
        return c_known;
    }
    source_priority(candidate.source) < source_priority(existing.source)
}

/// Accepts only an explicitly loopback WebSocket/HTTP endpoint for the given port.
pub fn parse_loopback_endpoint(
    uri: &str,
    expected_port: u16,
    allow_websocket: bool,
) -> Option<String> {
    let lower = uri.to_ascii_lowercase();
    let scheme_end = lower.find("://")?;
    let scheme = &lower[..scheme_end];
    if !(scheme == "http" || (allow_websocket && scheme == "ws")) {
        return None;
    }
    let rest = &lower[scheme_end + 3..];
    let authority = rest.split('/').next()?.split('?').next()?;
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().ok()?),
        None => (authority, 80),
    };
    if port != expected_port || !matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
        return None;
    }
    Some(format!("{host}:{port}"))
}

/// Reads a 0..100 battery value from a registry value. Only the two exact encodings the
/// Bluetooth stack writes are accepted: a 1-byte `REG_BINARY` or a 4-byte `REG_DWORD`.
/// Arbitrary-length blobs (whose first byte is not a percentage) are rejected.
pub fn reg_percent(key: Handle, name: &str) -> Option<i32> {
    let mut buffer = [0u8; 64];
    let (kind, size) = reg_query_raw(key, name, &mut buffer)?;
    let value = match kind {
        REG_DWORD if size == 4 => i64::from(u32::from_le_bytes([
            buffer[0], buffer[1], buffer[2], buffer[3],
        ])),
        REG_BINARY if size == 1 => i64::from(buffer[0]),
        _ => return None,
    };
    (0..=100).contains(&value).then_some(value as i32)
}

pub fn url_port(url: &str) -> Option<u16> {
    let authority = url.split("://").nth(1)?.split('/').next()?;
    authority
        .rsplit_once(':')
        .map(|(_, port)| port.parse().ok())?
}

// ---------------------------------------------------------------------------
// Sağlayıcı 7-12: canlı çoklu-marka vendor HID protokolleri
// ---------------------------------------------------------------------------

pub fn source_to_id(source: BatterySource) -> u8 {
    match source {
        BatterySource::Bluetooth => 0,
        BatterySource::XInput => 1,
        BatterySource::SteelSeriesHid => 2,
        BatterySource::SteelSeriesGg => 3,
        BatterySource::LogitechHidPlusPlus => 4,
        BatterySource::LogitechGHub => 5,
        BatterySource::CompxAtkVxe => 6,
        BatterySource::RazerHid => 7,
        BatterySource::BluetoothGatt => 8,
        BatterySource::StandardHid => 9,
        BatterySource::HyperXHid => 10,
        BatterySource::CorsairHid => 11,
        BatterySource::AsusRogHid => 12,
        BatterySource::GamepadHid => 13,
        BatterySource::Keyboard24gHid => 14,
    }
}

pub fn source_from_id(id: u8) -> BatterySource {
    match id {
        0 => BatterySource::Bluetooth,
        1 => BatterySource::XInput,
        2 => BatterySource::SteelSeriesHid,
        3 => BatterySource::SteelSeriesGg,
        4 => BatterySource::LogitechHidPlusPlus,
        5 => BatterySource::LogitechGHub,
        6 => BatterySource::CompxAtkVxe,
        7 => BatterySource::RazerHid,
        8 => BatterySource::BluetoothGatt,
        9 => BatterySource::StandardHid,
        10 => BatterySource::HyperXHid,
        11 => BatterySource::CorsairHid,
        12 => BatterySource::AsusRogHid,
        13 => BatterySource::GamepadHid,
        14 => BatterySource::Keyboard24gHid,
        _ => BatterySource::Bluetooth,
    }
}
