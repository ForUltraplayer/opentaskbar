//! Extended wireless peripheral vendor protocols, model catalogs, and device-kind
//! classification (`Glorious`, `Endgame Gear`, `Finalmouse`, `Zowie / BenQ`,
//! `Keychron Raw HID`, verified 3-family `HyperX`, and multi-brand VID/PID tables).
//!
//! All functions in this module are pure builders, parsers, and lookup tables with
//! zero background threads and zero OS I/O; live HID sessions run inside
//! [`super::wireless_battery`]'s bounded `ALL_SOURCES` probe workers.
#![allow(clippy::cast_lossless, clippy::unnested_or_patterns)]

use super::wireless_battery::{
    BatteryReading, BatterySource, WirelessDeviceKind, compx_checksum, parse_compx_nordic,
    parse_compx17,
};

// ---------------------------------------------------------------------------
// Extended vendor IDs & protocol constants
// ---------------------------------------------------------------------------

pub const HP_HYPERX_VID: u16 = 0x03F0;
pub const KINGSTON_HYPERX_VID: u16 = 0x0951;

pub const GLORIOUS_VID_SINOWEALTH: u16 = 0x258A;
pub const GLORIOUS_VID_GMMK: u16 = 0x320F;
pub const GLORIOUS_VID_PIXART: u16 = 0x093A;

pub const ENDGAME_GEAR_VID: u16 = 0x3367;
pub const FINALMOUSE_VID: u16 = 0x361D;
pub const WLMOUSE_VID: u16 = 0x36A7;
pub const PULSAR_VID: u16 = 0x3710;
pub const LAMZU_VID_V2: u16 = 0x37B0;
pub const MCHOSE_VID: u16 = 0x3837;
pub const MCHOSE_REALTEK_VID: u16 = 0x5253;
pub const NUPHY_VID: u16 = 0x19F5;
pub const ZOWIE_BENQ_VID: u16 = 0x3057;
pub const ZOWIE_ENHANCED_RX_VID: u16 = 0x1EA7;
/// BenQ corporate VID used by the newer ZOWIE EC-CW / U2 / DW receivers.
pub const ZOWIE_BENQ_RX_VID: u16 = 0x04A5;
pub const KEYCHRON_VID: u16 = 0x3434;

pub const KEYCHRON_RAW_HID_USAGE_PAGE: u16 = 0xFF60;
pub const KEYCHRON_VENDOR_USAGE_PAGE: u16 = 0xFFC1;

// ---------------------------------------------------------------------------
// 1. HyperX verified 3-family protocols (HP 0x03F0 + Kingston 0x0951)
// ---------------------------------------------------------------------------

/// Exact per-PID HyperX battery protocols. Each variant owns its collection filter,
/// request bytes, reply echo, and field offsets; a PID is never probed with another
/// family's command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HyperXDeviceProtocol {
    /// Cloud III Wireless & Cloud II Core (`05B7`, `0C9D`, `0FCC`, `069F`): 62-byte `66 89`
    /// -> level byte 4 (`0` = offline), charging byte 5 (`1`).
    HpCloudHeadset64,
    /// Cloud III S / Stinger 3 / Cloud MIX 2 (`02CC`, `06BE`, `03C6`, `0FAE`): `01C0:0001`
    /// report `0x0C` (`0C 02 03 01 00 06`), level byte 6 (`>100` = off), optional BE mV bytes 7..9.
    HpCloudIIIS,
    /// HP Cloud II Wireless / Stinger 2 / Cloud Flight PS (`018B`, `0696`, `0D93`, `0C8C`):
    /// `FF90:0303` `06 FF BB 01` link, `02` level (byte 7), `03` charge state (byte 4).
    HpCloudII,
    /// Kingston Cloud II Wireless (`0951:1718`) & Cloud Flight S (`0951:16EA`):
    /// 62-byte `06 00 02 ... BB 02/03` -> reply `0B _ BB <cmd>`, level byte 7, charging byte 4.
    KingstonCloud20,
    /// Cloud Alpha Wireless (`03F0:098D`, `0951:1743`, `0951:1765`): `FF43:0202` `21 BB 03`
    /// link (`r[3] == 01`), `21 BB 0B` level (byte 3), `21 BB 0C` charge state (byte 3).
    CloudAlpha,
    /// Cloud Alpha 2 Wireless (`03F0:08BE`): `FF13:FF00` `52 01` link -> `53 01 LL`,
    /// `50 02` battery -> `51 02 LL CC _ _ VV_lo VV_hi`.
    CloudAlpha2,
    /// Cloud Flight Wireless (`0951:16C4`, `1723`, `1749`, `03F0:0E90`): `FF53`/`FF00`
    /// `21 FF 05` -> BE millivolts bytes 3..5 (`0x0D..=0x0F` discharging curve, `0x10..=0x11` & `r[4] < 20` charging).
    CloudFlightVoltage,
    /// Cloud Flight 2 (`03F0:0AC1`): passive read-only listener on `FF90:FF00` (`FB 13`/`51 02`/`FB 09`/`FB 0A`).
    CloudFlight2,
    /// Instant Pair 3-in-1 receivers (`03F0:01BF`, `03F0:01C5`): `FFA0` read + `FF90` write
    /// (`70 02` paired table + `50 (02 | slot<<6)` slot battery).
    InstantPair,
    /// Cloud Stinger Core / Cloud Core (`0951:170B`, `1713`, `173F`, `03F0:0A93`, `0B93`, `0A8E`):
    /// `FF00:0001` Feature report `0xFF` link + battery voltage curves.
    StingerCoreFeature,
    /// Pulsefire Haste 2 / Dart mice on `04 03`: level byte 4, state byte 5.
    PulsefireMouse64,
    /// Pulsefire Haste 2 (`0D97`, `0F98`) mice: `50 02` -> `51 02 <level> <charging>`.
    HpVendor50,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HyperXDeviceProfile {
    pub vendor_id: u16,
    pub product_id: u16,
    pub default_name: &'static str,
    pub device_kind: WirelessDeviceKind,
    pub protocol: HyperXDeviceProtocol,
}

const fn hx(
    vendor_id: u16,
    product_id: u16,
    default_name: &'static str,
    device_kind: WirelessDeviceKind,
    protocol: HyperXDeviceProtocol,
) -> HyperXDeviceProfile {
    HyperXDeviceProfile {
        vendor_id,
        product_id,
        default_name,
        device_kind,
        protocol,
    }
}

const HEADSET: WirelessDeviceKind = WirelessDeviceKind::Headphones;
const MOUSE: WirelessDeviceKind = WirelessDeviceKind::Mouse;

pub const HYPERX_PROFILES: &[HyperXDeviceProfile] = &[
    // Cloud III Wireless & Cloud II Core (62B `66 89`, level @ r[4], charging @ r[5])
    hx(
        HP_HYPERX_VID,
        0x05B7,
        "HyperX Cloud III Wireless",
        HEADSET,
        HyperXDeviceProtocol::HpCloudHeadset64,
    ),
    hx(
        HP_HYPERX_VID,
        0x0C9D,
        "HyperX Cloud III Wireless",
        HEADSET,
        HyperXDeviceProtocol::HpCloudHeadset64,
    ),
    hx(
        HP_HYPERX_VID,
        0x0FCC,
        "HyperX Cloud III Wireless",
        HEADSET,
        HyperXDeviceProtocol::HpCloudHeadset64,
    ),
    hx(
        HP_HYPERX_VID,
        0x069F,
        "HyperX Cloud II Core Wireless",
        HEADSET,
        HyperXDeviceProtocol::HpCloudHeadset64,
    ),
    // Cloud III S / Stinger 3 / Cloud MIX 2 (`01C0:0001` report `0x0C`)
    hx(
        HP_HYPERX_VID,
        0x02CC,
        "HyperX Cloud III S Wireless",
        HEADSET,
        HyperXDeviceProtocol::HpCloudIIIS,
    ),
    hx(
        HP_HYPERX_VID,
        0x06BE,
        "HyperX Cloud III S Wireless",
        HEADSET,
        HyperXDeviceProtocol::HpCloudIIIS,
    ),
    hx(
        HP_HYPERX_VID,
        0x03C6,
        "HyperX Cloud Stinger 3 Wireless",
        HEADSET,
        HyperXDeviceProtocol::HpCloudIIIS,
    ),
    hx(
        HP_HYPERX_VID,
        0x0FAE,
        "HyperX Cloud MIX 2",
        HEADSET,
        HyperXDeviceProtocol::HpCloudIIIS,
    ),
    // Cloud Alpha Wireless (`FF43:0202`, `21 BB 03/0B/0C`)
    hx(
        HP_HYPERX_VID,
        0x098D,
        "HyperX Cloud Alpha Wireless",
        HEADSET,
        HyperXDeviceProtocol::CloudAlpha,
    ),
    hx(
        KINGSTON_HYPERX_VID,
        0x1743,
        "HyperX Cloud Alpha Wireless",
        HEADSET,
        HyperXDeviceProtocol::CloudAlpha,
    ),
    hx(
        KINGSTON_HYPERX_VID,
        0x1765,
        "HyperX Cloud Alpha Wireless",
        HEADSET,
        HyperXDeviceProtocol::CloudAlpha,
    ),
    // Cloud Alpha 2 Wireless (`FF13:FF00`, `52 01` + `50 02`)
    hx(
        HP_HYPERX_VID,
        0x08BE,
        "HyperX Cloud Alpha 2 Wireless",
        HEADSET,
        HyperXDeviceProtocol::CloudAlpha2,
    ),
    // Cloud II Wireless HP / Stinger 2 / Cloud Flight PS (`FF90:0303`, `06 FF BB 01/02/03`)
    hx(
        HP_HYPERX_VID,
        0x018B,
        "HyperX Cloud II Wireless",
        HEADSET,
        HyperXDeviceProtocol::HpCloudII,
    ),
    hx(
        HP_HYPERX_VID,
        0x0696,
        "HyperX Cloud II Wireless",
        HEADSET,
        HyperXDeviceProtocol::HpCloudII,
    ),
    hx(
        HP_HYPERX_VID,
        0x0D93,
        "HyperX Cloud Stinger 2 Wireless",
        HEADSET,
        HyperXDeviceProtocol::HpCloudII,
    ),
    hx(
        HP_HYPERX_VID,
        0x0C8C,
        "HyperX Cloud Flight (PlayStation)",
        HEADSET,
        HyperXDeviceProtocol::HpCloudII,
    ),
    // Kingston Cloud II Wireless & Cloud Flight S (62B `06 00 02 ... BB 02/03` -> `0B .. BB`)
    hx(
        KINGSTON_HYPERX_VID,
        0x1718,
        "HyperX Cloud II Wireless",
        HEADSET,
        HyperXDeviceProtocol::KingstonCloud20,
    ),
    hx(
        KINGSTON_HYPERX_VID,
        0x16EA,
        "HyperX Cloud Flight S",
        HEADSET,
        HyperXDeviceProtocol::KingstonCloud20,
    ),
    // Cloud Flight Wireless (`FF53`/`FF00`, `21 FF 05` voltage/charging)
    hx(
        KINGSTON_HYPERX_VID,
        0x16C4,
        "HyperX Cloud Flight Wireless",
        HEADSET,
        HyperXDeviceProtocol::CloudFlightVoltage,
    ),
    hx(
        KINGSTON_HYPERX_VID,
        0x1723,
        "HyperX Cloud Flight Wireless",
        HEADSET,
        HyperXDeviceProtocol::CloudFlightVoltage,
    ),
    hx(
        KINGSTON_HYPERX_VID,
        0x1749,
        "HyperX Cloud Flight Wireless",
        HEADSET,
        HyperXDeviceProtocol::CloudFlightVoltage,
    ),
    hx(
        HP_HYPERX_VID,
        0x0E90,
        "HyperX Cloud Flight Wireless",
        HEADSET,
        HyperXDeviceProtocol::CloudFlightVoltage,
    ),
    // Cloud Flight 2 (passive read-only `FF90:FF00`)
    hx(
        HP_HYPERX_VID,
        0x0AC1,
        "HyperX Cloud Flight 2",
        HEADSET,
        HyperXDeviceProtocol::CloudFlight2,
    ),
    // Instant Pair 3-in-1 Receivers (`FFA0` read + `FF90` write)
    hx(
        HP_HYPERX_VID,
        0x01BF,
        "HyperX Instant Pair Receiver",
        HEADSET,
        HyperXDeviceProtocol::InstantPair,
    ),
    hx(
        HP_HYPERX_VID,
        0x01C5,
        "HyperX Instant Pair Receiver",
        HEADSET,
        HyperXDeviceProtocol::InstantPair,
    ),
    // Cloud Stinger Core / Cloud Core (`FF00:0001` Feature Report `0xFF`)
    hx(
        KINGSTON_HYPERX_VID,
        0x170B,
        "HyperX Cloud Stinger Core Wireless",
        HEADSET,
        HyperXDeviceProtocol::StingerCoreFeature,
    ),
    hx(
        KINGSTON_HYPERX_VID,
        0x1713,
        "HyperX Cloud Stinger Core Wireless",
        HEADSET,
        HyperXDeviceProtocol::StingerCoreFeature,
    ),
    hx(
        KINGSTON_HYPERX_VID,
        0x173F,
        "HyperX Cloud Core Wireless",
        HEADSET,
        HyperXDeviceProtocol::StingerCoreFeature,
    ),
    hx(
        HP_HYPERX_VID,
        0x0A93,
        "HyperX Cloud Stinger Core Wireless",
        HEADSET,
        HyperXDeviceProtocol::StingerCoreFeature,
    ),
    hx(
        HP_HYPERX_VID,
        0x0B93,
        "HyperX Cloud Stinger Core Wireless",
        HEADSET,
        HyperXDeviceProtocol::StingerCoreFeature,
    ),
    hx(
        HP_HYPERX_VID,
        0x0A8E,
        "HyperX Cloud Stinger Core Wireless DTS",
        HEADSET,
        HyperXDeviceProtocol::StingerCoreFeature,
    ),
    // Pulsefire Haste 2 (50 02 receivers) / Haste 2 / Haste 2 Mini / Dart (04 03)
    hx(
        HP_HYPERX_VID,
        0x0D97,
        "HyperX Pulsefire Haste 2 Wireless",
        MOUSE,
        HyperXDeviceProtocol::HpVendor50,
    ),
    hx(
        HP_HYPERX_VID,
        0x0F98,
        "HyperX Pulsefire Haste 2 Wireless",
        MOUSE,
        HyperXDeviceProtocol::HpVendor50,
    ),
    hx(
        HP_HYPERX_VID,
        0x02B8,
        "HyperX Pulsefire Haste 2 Wireless",
        MOUSE,
        HyperXDeviceProtocol::PulsefireMouse64,
    ),
    hx(
        HP_HYPERX_VID,
        0x0F8E,
        "HyperX Pulsefire Haste 2 Wireless",
        MOUSE,
        HyperXDeviceProtocol::PulsefireMouse64,
    ),
    hx(
        HP_HYPERX_VID,
        0x0A97,
        "HyperX Pulsefire Haste 2 Mini Wireless",
        MOUSE,
        HyperXDeviceProtocol::PulsefireMouse64,
    ),
    hx(
        KINGSTON_HYPERX_VID,
        0x16E1,
        "HyperX Pulsefire Dart Wireless",
        MOUSE,
        HyperXDeviceProtocol::PulsefireMouse64,
    ),
];

pub fn hyperx_profile(vendor_id: u16, product_id: u16) -> Option<HyperXDeviceProfile> {
    HYPERX_PROFILES
        .iter()
        .copied()
        .find(|p| p.vendor_id == vendor_id && p.product_id == product_id)
}

/// Checks whether a HID collection matches a listed HyperX profile's exact usage page,
/// usage, and report lengths. Shared by `probe_hyperx` and `--dump-wireless-hid`.
pub fn hyperx_collection_match(
    vendor_id: u16,
    product_id: u16,
    usage_page: u16,
    usage: u16,
    input_len: u16,
    output_len: u16,
    feature_len: u16,
) -> Result<HyperXDeviceProfile, &'static str> {
    if !matches!(vendor_id, HP_HYPERX_VID | KINGSTON_HYPERX_VID) {
        return Err("vid");
    }
    let Some(profile) = hyperx_profile(vendor_id, product_id) else {
        return Err("pid");
    };
    let (page_ok, len_ok) = match profile.protocol {
        HyperXDeviceProtocol::HpCloudIIIS => (
            usage_page == 0x01C0 && usage == 0x0001,
            (7..=65).contains(&input_len) && (64..=65).contains(&output_len),
        ),
        HyperXDeviceProtocol::HpCloudHeadset64 => (
            usage_page >= 0xFF00,
            (62..=65).contains(&input_len) && (62..=65).contains(&output_len),
        ),
        HyperXDeviceProtocol::HpCloudII => (
            usage_page == 0xFF90 && usage == 0x0303,
            (64..=65).contains(&input_len) && (64..=65).contains(&output_len),
        ),
        HyperXDeviceProtocol::KingstonCloud20 => {
            let page_ok = if product_id == 0x16EA {
                usage_page == 0xFF13 && usage == 0x0001
            } else {
                usage_page >= 0xFF00
            };
            (
                page_ok,
                (8..=65).contains(&input_len) && (62..=65).contains(&output_len),
            )
        }
        HyperXDeviceProtocol::CloudAlpha => (
            usage_page == 0xFF43 && usage == 0x0202,
            (32..=65).contains(&input_len) && (32..=65).contains(&output_len),
        ),
        HyperXDeviceProtocol::CloudAlpha2 => (
            usage_page == 0xFF13 && usage == 0xFF00,
            (64..=65).contains(&input_len) && (64..=65).contains(&output_len),
        ),
        HyperXDeviceProtocol::CloudFlightVoltage => (
            matches!(usage_page, 0xFF53 | 0xFF00),
            (20..=65).contains(&input_len) && (20..=65).contains(&output_len),
        ),
        HyperXDeviceProtocol::CloudFlight2 => (
            usage_page == 0xFF90 && usage == 0xFF00,
            (64..=65).contains(&input_len),
        ),
        HyperXDeviceProtocol::InstantPair => match usage_page {
            0xFFA0 => (true, input_len >= 27),
            0xFF90 => (true, output_len >= 2),
            _ => (false, false),
        },
        HyperXDeviceProtocol::StingerCoreFeature => {
            (usage_page == 0xFF00 && usage == 0x0001, feature_len >= 20)
        }
        HyperXDeviceProtocol::PulsefireMouse64 | HyperXDeviceProtocol::HpVendor50 => (
            matches!(usage_page, 0xFF00 | 0xFF13 | 0xFF90 | 0xFFC0),
            (20..=65).contains(&input_len) && (20..=65).contains(&output_len),
        ),
    };
    if !page_ok {
        return Err("usage_page_or_usage");
    }
    if !len_ok {
        return Err("report_length");
    }
    Ok(profile)
}

const KINGSTON_CLOUD2_BAT_CMD: [u8; 16] = [
    0x06, 0x00, 0x02, 0x00, 0x9A, 0x00, 0x00, 0x68, 0x4A, 0x8E, 0x0A, 0x00, 0x00, 0x00, 0xBB, 0x02,
];
const KINGSTON_CLOUD2_CHG_CMD: [u8; 16] = [
    0x06, 0x00, 0x02, 0x00, 0x9A, 0x00, 0x00, 0x68, 0x4A, 0x8E, 0x0A, 0x00, 0x00, 0x00, 0xBB, 0x03,
];

/// Feature Report `0xFF` link query for Stinger Core / Cloud Core headsets.
pub const HYPERX_STINGER_CORE_LINK_CMD: [u8; 20] = [
    0xFF, 0x07, 0x00, 0xFD, 0x04, 0x00, 0x00, 0x02, 0x82, 0x03, 0x05, 0x29, 0x0F, 0x00, 0x00, 0x03,
    0x68, 0x10, 0x00, 0x00,
];
/// Feature Report `0xFF` battery query for Stinger Core / Cloud Core headsets.
pub const HYPERX_STINGER_CORE_BATTERY_CMD: [u8; 12] = [
    0xFF, 0x07, 0x00, 0xFD, 0x04, 0x0C, 0xF1, 0x02, 0x01, 0x04, 0xF0, 0x0C,
];

fn hyperx_level_command(protocol: HyperXDeviceProtocol) -> &'static [u8] {
    match protocol {
        HyperXDeviceProtocol::HpCloudHeadset64 => &[0x66, 0x89],
        HyperXDeviceProtocol::HpCloudIIIS => &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x06],
        HyperXDeviceProtocol::HpCloudII => &[0x06, 0xFF, 0xBB, 0x02],
        HyperXDeviceProtocol::KingstonCloud20 => &KINGSTON_CLOUD2_BAT_CMD,
        HyperXDeviceProtocol::CloudAlpha => &[0x21, 0xBB, 0x0B],
        HyperXDeviceProtocol::CloudAlpha2 | HyperXDeviceProtocol::HpVendor50 => &[0x50, 0x02],
        HyperXDeviceProtocol::CloudFlightVoltage => &[0x21, 0xFF, 0x05],
        HyperXDeviceProtocol::PulsefireMouse64 => &[0x04, 0x03],
        HyperXDeviceProtocol::InstantPair => &[0x70, 0x02],
        HyperXDeviceProtocol::StingerCoreFeature => &HYPERX_STINGER_CORE_BATTERY_CMD,
        HyperXDeviceProtocol::CloudFlight2 => &[],
    }
}

fn hyperx_link_command(protocol: HyperXDeviceProtocol) -> Option<&'static [u8]> {
    match protocol {
        HyperXDeviceProtocol::HpCloudII => Some(&[0x06, 0xFF, 0xBB, 0x01]),
        HyperXDeviceProtocol::CloudAlpha => Some(&[0x21, 0xBB, 0x03]),
        HyperXDeviceProtocol::CloudAlpha2 => Some(&[0x52, 0x01]),
        HyperXDeviceProtocol::StingerCoreFeature => Some(&HYPERX_STINGER_CORE_LINK_CMD),
        _ => None,
    }
}

fn hyperx_charging_command(protocol: HyperXDeviceProtocol) -> Option<&'static [u8]> {
    match protocol {
        HyperXDeviceProtocol::HpCloudII => Some(&[0x06, 0xFF, 0xBB, 0x03]),
        HyperXDeviceProtocol::KingstonCloud20 => Some(&KINGSTON_CLOUD2_CHG_CMD),
        HyperXDeviceProtocol::CloudAlpha => Some(&[0x21, 0xBB, 0x0C]),
        _ => None,
    }
}

fn hyperx_packet(command: &[u8], report_len: usize) -> Vec<u8> {
    let min_len = command.len().max(2);
    let len = report_len.max(min_len).min(128);
    let mut packet = vec![0u8; len];
    packet[..command.len()].copy_from_slice(command);
    packet
}

pub fn build_hyperx_protocol_request(protocol: HyperXDeviceProtocol, report_len: usize) -> Vec<u8> {
    let min_len = match protocol {
        HyperXDeviceProtocol::HpCloudHeadset64 | HyperXDeviceProtocol::KingstonCloud20 => 62,
        HyperXDeviceProtocol::HpCloudIIIS => 64,
        HyperXDeviceProtocol::InstantPair => 2,
        HyperXDeviceProtocol::CloudFlight2 => return Vec::new(),
        _ => 20,
    };
    hyperx_packet(hyperx_level_command(protocol), report_len.max(min_len))
}

/// Optional link-state query for protocols that expose one (`HpCloudII`, `CloudAlpha`,
/// `CloudAlpha2`, `StingerCoreFeature`).
pub fn build_hyperx_link_request(
    protocol: HyperXDeviceProtocol,
    report_len: usize,
) -> Option<Vec<u8>> {
    let min_len = match protocol {
        HyperXDeviceProtocol::StingerCoreFeature => 20,
        _ => 20,
    };
    hyperx_link_command(protocol).map(|command| hyperx_packet(command, report_len.max(min_len)))
}

/// Separate charge-state query for the protocols that have one.
pub fn build_hyperx_charging_request(
    protocol: HyperXDeviceProtocol,
    report_len: usize,
) -> Option<Vec<u8>> {
    let min_len = match protocol {
        HyperXDeviceProtocol::KingstonCloud20 => 62,
        _ => 20,
    };
    hyperx_charging_command(protocol).map(|command| hyperx_packet(command, report_len.max(min_len)))
}

/// Builds an Instant Pair (`01BF`/`01C5`) slot battery request: `[0x50, 0x02 | (slot << 6)]`.
pub fn build_hyperx_instant_pair_slot_request(slot: u8, report_len: usize) -> Option<Vec<u8>> {
    if !(1..=3).contains(&slot) {
        return None;
    }
    Some(hyperx_packet(
        &[0x50, 0x02 | (slot << 6)],
        report_len.max(2),
    ))
}

fn normalize_hyperx_protocol_framing(raw: &[u8]) -> &[u8] {
    if raw.len() >= 4
        && raw[0] == 0x00
        && matches!(
            raw[1],
            0x66 | 0x21 | 0x04 | 0x06 | 0x0B | 0x0C | 0x0D | 0x51 | 0x53 | 0x71 | 0xFB | 0xFF
        )
    {
        &raw[1..]
    } else {
        raw
    }
}

pub fn is_valid_hyperx_link_reply(protocol: HyperXDeviceProtocol, raw: &[u8]) -> bool {
    let payload = normalize_hyperx_protocol_framing(raw);
    match protocol {
        HyperXDeviceProtocol::HpCloudII => {
            payload.len() >= 5 && payload[..4] == [0x06, 0xFF, 0xBB, 0x01]
        }
        HyperXDeviceProtocol::CloudAlpha => {
            payload.len() >= 4 && payload[..3] == [0x21, 0xBB, 0x03]
        }
        HyperXDeviceProtocol::CloudAlpha2 => payload.len() >= 3 && payload[..2] == [0x53, 0x01],
        HyperXDeviceProtocol::StingerCoreFeature => payload.len() >= 12 && payload[0] == 0xFF,
        _ => false,
    }
}

/// Returns `Some(true)` when linked/online, `Some(false)` when explicitly offline, `None`
/// on an unrelated or malformed packet.
pub fn parse_hyperx_link_reply(protocol: HyperXDeviceProtocol, raw: &[u8]) -> Option<bool> {
    if !is_valid_hyperx_link_reply(protocol, raw) {
        return None;
    }
    let payload = normalize_hyperx_protocol_framing(raw);
    match protocol {
        HyperXDeviceProtocol::HpCloudII => Some(payload[4] != 0),
        HyperXDeviceProtocol::CloudAlpha => Some(payload[3] == 0x01),
        HyperXDeviceProtocol::CloudAlpha2 => Some(payload[2] != 0),
        HyperXDeviceProtocol::StingerCoreFeature => {
            if is_hyperx_stinger_core_stale(payload) {
                return None;
            }
            Some(payload[11] == 0x01)
        }
        _ => None,
    }
}

/// PlayStation Stinger Core receivers (`1713`/`173F`/`0A93`/`0B93`/`0A8E`) may return a
/// stale `[0xFF, 0x01, 0x00, ...]` feature report until the fresh status arrives.
pub fn is_hyperx_stinger_core_stale(raw: &[u8]) -> bool {
    let payload = normalize_hyperx_protocol_framing(raw);
    payload.len() >= 3 && payload[0] == 0xFF && payload[1] == 0x01 && payload[2] == 0x00
}

pub fn is_hyperx_stinger_core_ps_retry_pid(vendor_id: u16, product_id: u16) -> bool {
    matches!(
        (vendor_id, product_id),
        (KINGSTON_HYPERX_VID, 0x1713 | 0x173F) | (HP_HYPERX_VID, 0x0A93 | 0x0B93 | 0x0A8E)
    )
}

pub fn is_valid_hyperx_protocol_reply(protocol: HyperXDeviceProtocol, raw: &[u8]) -> bool {
    let payload = normalize_hyperx_protocol_framing(raw);
    match protocol {
        HyperXDeviceProtocol::HpCloudHeadset64 => {
            payload.len() >= 6 && payload[..2] == [0x66, 0x89]
        }
        HyperXDeviceProtocol::HpCloudIIIS => {
            payload.len() >= 7 && payload[..6] == [0x0C, 0x02, 0x03, 0x01, 0x00, 0x06]
        }
        HyperXDeviceProtocol::HpCloudII => {
            payload.len() >= 8 && payload[..4] == [0x06, 0xFF, 0xBB, 0x02]
        }
        HyperXDeviceProtocol::KingstonCloud20 => {
            payload.len() >= 8 && payload[0] == 0x0B && payload[2] == 0xBB && payload[3] == 0x02
        }
        HyperXDeviceProtocol::CloudFlightVoltage => {
            payload.len() >= 5 && payload[..3] == [0x21, 0xFF, 0x05]
        }
        HyperXDeviceProtocol::CloudAlpha => {
            payload.len() >= 4 && payload[..3] == [0x21, 0xBB, 0x0B]
        }
        HyperXDeviceProtocol::CloudAlpha2 | HyperXDeviceProtocol::HpVendor50 => {
            payload.len() >= 4 && payload[..2] == [0x51, 0x02]
        }
        HyperXDeviceProtocol::PulsefireMouse64 => {
            payload.len() >= 6 && payload[..2] == [0x04, 0x03]
        }
        HyperXDeviceProtocol::InstantPair => payload.len() >= 27 && payload[..2] == [0x71, 0x02],
        HyperXDeviceProtocol::StingerCoreFeature => {
            payload.len() >= 13 && payload[..3] == [0xFF, 0x12, 0x05]
        }
        HyperXDeviceProtocol::CloudFlight2 => parse_hyperx_flight2_event(raw).is_some(),
    }
}

pub fn is_valid_hyperx_charging_reply(protocol: HyperXDeviceProtocol, raw: &[u8]) -> bool {
    let payload = normalize_hyperx_protocol_framing(raw);
    match protocol {
        HyperXDeviceProtocol::HpCloudII => {
            payload.len() >= 5 && payload[..4] == [0x06, 0xFF, 0xBB, 0x03]
        }
        HyperXDeviceProtocol::KingstonCloud20 => {
            payload.len() >= 5 && payload[0] == 0x0B && payload[2] == 0xBB && payload[3] == 0x03
        }
        HyperXDeviceProtocol::CloudAlpha => {
            payload.len() >= 4 && payload[..3] == [0x21, 0xBB, 0x0C]
        }
        _ => false,
    }
}

/// Charge state from a validated charging reply (`1` = charging, `0` = on battery).
pub fn parse_hyperx_charging_reply(protocol: HyperXDeviceProtocol, raw: &[u8]) -> Option<bool> {
    if !is_valid_hyperx_charging_reply(protocol, raw) {
        return None;
    }
    let payload = normalize_hyperx_protocol_framing(raw);
    let state = match protocol {
        HyperXDeviceProtocol::HpCloudII | HyperXDeviceProtocol::KingstonCloud20 => payload[4],
        HyperXDeviceProtocol::CloudAlpha => payload[3],
        _ => return None,
    };
    (state <= 1).then_some(state == 1)
}

/// Unsolicited Cloud III S (`0x0D`) event frames observed on `01C0:0001`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HyperXCloudIIISPush {
    Charging(bool),
    Power(bool),
}

pub fn parse_hyperx_cloud3s_event(raw: &[u8]) -> Option<HyperXCloudIIISPush> {
    let payload = normalize_hyperx_protocol_framing(raw);
    if payload.len() < 6 || payload[..4] != [0x0D, 0x02, 0x03, 0x00] {
        return None;
    }
    match payload[4] {
        0x0A if payload[5] <= 1 => Some(HyperXCloudIIISPush::Charging(payload[5] == 1)),
        0x0C if payload[5] <= 1 => Some(HyperXCloudIIISPush::Power(payload[5] != 0)),
        _ => None,
    }
}

/// Pushed reports observed passively on Cloud Flight 2 (`03F0:0AC1`, `FF90:FF00`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HyperXFlight2Event {
    Battery(u8),
    Charging(bool),
    Power(bool),
    Heartbeat,
}

pub fn parse_hyperx_flight2_event(raw: &[u8]) -> Option<HyperXFlight2Event> {
    let payload = normalize_hyperx_protocol_framing(raw);
    if payload.len() >= 4 && payload[0] == 0xFB && payload[1] == 0x13 && payload[3] <= 100 {
        return Some(HyperXFlight2Event::Battery(payload[3]));
    }
    if payload.len() >= 3 && payload[0] == 0x51 && payload[1] == 0x02 && payload[2] <= 100 {
        return Some(HyperXFlight2Event::Battery(payload[2]));
    }
    if payload.len() >= 3 && payload[0] == 0xFB && payload[1] == 0x09 && payload[2] <= 1 {
        return Some(HyperXFlight2Event::Charging(payload[2] == 1));
    }
    if payload.len() >= 3 && payload[0] == 0xFB && payload[1] == 0x0A && payload[2] <= 1 {
        return Some(HyperXFlight2Event::Power(payload[2] != 0));
    }
    if payload.len() >= 2 && payload[0] == 0x45 && payload[1] == 0x02 {
        return Some(HyperXFlight2Event::Heartbeat);
    }
    None
}

/// One connected slot decoded from an Instant Pair 3-in-1 (`01BF`/`01C5`) `71 02` reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InstantPairSlot {
    pub slot: u8,
    pub vendor_id: u16,
    pub product_id: u16,
}

/// Parses the three 8-byte paired slots starting at byte 3 of a `71 02` Instant Pair table.
pub fn parse_hyperx_instant_pair_table(raw: &[u8]) -> Option<Vec<InstantPairSlot>> {
    let payload = normalize_hyperx_protocol_framing(raw);
    if payload.len() < 27 || payload[..2] != [0x71, 0x02] {
        return None;
    }
    let mut connected = Vec::new();
    for index in 0..3u8 {
        let base = 3 + usize::from(index) * 8;
        let slot_bytes = &payload[base..base + 8];
        if slot_bytes[1] == 1 {
            connected.push(InstantPairSlot {
                slot: index + 1,
                vendor_id: u16::from_le_bytes([slot_bytes[2], slot_bytes[3]]),
                product_id: u16::from_le_bytes([slot_bytes[4], slot_bytes[5]]),
            });
        }
    }
    Some(connected)
}

/// Parses an Instant Pair slot battery reply (`51 (02 | slot<<6) <level> <charging>`).
pub fn parse_hyperx_instant_pair_slot_battery(slot: u8, raw: &[u8]) -> Option<(u8, bool)> {
    if !(1..=3).contains(&slot) {
        return None;
    }
    let payload = normalize_hyperx_protocol_framing(raw);
    let expected = 0x02 | (slot << 6);
    if payload.len() < 4 || payload[0] != 0x51 || payload[1] != expected {
        return None;
    }
    let level = payload[2];
    let state = payload[3];
    if level > 100 || state > 2 {
        return None;
    }
    Some((level, state == 1))
}

pub fn hyperx_instant_pair_child_info(
    child_vid: u16,
    child_pid: u16,
) -> (&'static str, WirelessDeviceKind) {
    match child_pid {
        0x05BE => (
            "HyperX Cloud III S Wireless",
            WirelessDeviceKind::Headphones,
        ),
        0x0BC1 => ("HyperX Cloud Flight 2", WirelessDeviceKind::Headphones),
        _ => hyperx_profile(child_vid, child_pid).map_or(
            ("HyperX Instant Pair Device", WirelessDeviceKind::Headphones),
            |p| (p.default_name, p.device_kind),
        ),
    }
}

/// Interpolates a descending 11-point (`100%..=0%` in 10% steps) millivolt table.
fn interpolate_descending_10pct_curve(mv: u32, table: &[u32; 11]) -> u32 {
    if mv >= table[0] {
        return 100;
    }
    if mv <= table[10] {
        return 0;
    }
    for (idx, pair) in table.windows(2).enumerate() {
        let (hi_mv, lo_mv) = (pair[0], pair[1]);
        if mv >= lo_mv && hi_mv > lo_mv {
            let lo_pct = (9 - idx as u32) * 10;
            let num = (mv - lo_mv) * 10;
            let den = hi_mv - lo_mv;
            return (lo_pct + (num + den / 2) / den).min(100);
        }
    }
    0
}

/// Voltage curve for Cloud Stinger Core / Cloud Core Feature `0xFF` reports.
pub fn hyperx_stinger_core_percent_from_mv(mv: u32, charging: bool) -> u32 {
    const DISCHARGING: [u32; 11] = [
        4121, 4042, 3954, 3905, 3838, 3785, 3763, 3738, 3700, 3651, 3517,
    ];
    const CHARGING: [u32; 11] = [
        4130, 4090, 4050, 4000, 3967, 3946, 3930, 3916, 3871, 3831, 3400,
    ];
    interpolate_descending_10pct_curve(mv, if charging { &CHARGING } else { &DISCHARGING })
}

/// Minimum-interval + exponential-backoff gate for Cloud Stinger 2 (`03F0:0D93`) so frequent
/// polling never destabilizes the dongle.
#[derive(Clone, Debug)]
pub struct Stinger2PollGate {
    next_allowed: std::time::Instant,
    consecutive_timeouts: u32,
    pub last_reading: Option<BatteryReading>,
}

impl Stinger2PollGate {
    pub const MIN_INTERVAL_SECS: u64 = 60;
    pub const MAX_BACKOFF_SECS: u64 = 900;

    pub fn new(now: std::time::Instant) -> Self {
        Self {
            next_allowed: now,
            consecutive_timeouts: 0,
            last_reading: None,
        }
    }

    pub fn is_due(&self, now: std::time::Instant) -> bool {
        now >= self.next_allowed
    }

    pub fn record_success(&mut self, now: std::time::Instant, reading: Option<BatteryReading>) {
        self.consecutive_timeouts = 0;
        self.next_allowed = now + std::time::Duration::from_secs(Self::MIN_INTERVAL_SECS);
        self.last_reading = reading;
    }

    pub fn record_timeout(&mut self, now: std::time::Instant) {
        let shift = self.consecutive_timeouts.min(4);
        let delay = (Self::MIN_INTERVAL_SECS << shift).min(Self::MAX_BACKOFF_SECS);
        self.consecutive_timeouts = self.consecutive_timeouts.saturating_add(1);
        self.next_allowed = now + std::time::Duration::from_secs(delay);
        self.last_reading = None;
    }
}

/// Li-ion discharge curve for the Cloud Flight's millivolt report (`<=3350 mV -> 0%`,
/// `>=4100 mV -> 100%`).
pub fn hyperx_flight_percent_from_mv(mv: u32) -> u32 {
    const CURVE: [(u32, u32); 9] = [
        (3350, 0),
        (3500, 5),
        (3600, 10),
        (3700, 30),
        (3750, 45),
        (3800, 60),
        (3900, 75),
        (4000, 85),
        (4100, 100),
    ];
    if mv <= CURVE[0].0 {
        return 0;
    }
    for pair in CURVE.windows(2) {
        let ((v0, p0), (v1, p1)) = (pair[0], pair[1]);
        if mv <= v1 {
            return p0 + (mv - v0) * (p1 - p0) / (v1 - v0);
        }
    }
    100
}

pub fn parse_hyperx_protocol(
    protocol: HyperXDeviceProtocol,
    raw_reply: &[u8],
    id: &str,
    name: &str,
    kind: WirelessDeviceKind,
) -> Option<BatteryReading> {
    if !is_valid_hyperx_protocol_reply(protocol, raw_reply) {
        return None;
    }
    let reply = normalize_hyperx_protocol_framing(raw_reply);
    let mut voltage_mv = None;
    let (level, charging) = match protocol {
        HyperXDeviceProtocol::HpCloudHeadset64 => {
            let level = reply[4];
            let status = reply[5];
            if level == 0 || level > 100 || status > 2 {
                return None;
            }
            (u32::from(level), status == 1)
        }
        HyperXDeviceProtocol::PulsefireMouse64 => {
            let level = reply[4];
            let status = reply[5];
            if level > 100 || status > 2 {
                return None;
            }
            let charging = status == 1;
            if level == 0 && !charging {
                return None;
            }
            (u32::from(level), charging)
        }
        HyperXDeviceProtocol::HpCloudIIIS => {
            let level = reply[6];
            if level > 100 {
                return None;
            }
            if reply.len() >= 9 {
                let mv = u32::from(u16::from_be_bytes([reply[7], reply[8]]));
                if (2500..=4600).contains(&mv) {
                    voltage_mv = Some(mv);
                }
            }
            (u32::from(level), false)
        }
        HyperXDeviceProtocol::KingstonCloud20 => {
            let level = reply[7];
            if level > 100 {
                return None;
            }
            (u32::from(level), false)
        }
        HyperXDeviceProtocol::HpCloudII => {
            if reply[7] > 100 {
                return None;
            }
            (u32::from(reply[7]), false)
        }
        HyperXDeviceProtocol::CloudAlpha => {
            if reply[3] > 100 {
                return None;
            }
            (u32::from(reply[3]), false)
        }
        HyperXDeviceProtocol::CloudAlpha2 => {
            let (level, state) = (reply[2], reply[3]);
            if level > 100 || state > 2 {
                return None;
            }
            if reply.len() >= 8 {
                let mv = u32::from(u16::from_le_bytes([reply[6], reply[7]]));
                if (2500..=4600).contains(&mv) {
                    voltage_mv = Some(mv);
                }
            }
            (u32::from(level), state == 1)
        }
        HyperXDeviceProtocol::CloudFlightVoltage => {
            let mv = u32::from(u16::from_be_bytes([reply[3], reply[4]]));
            if mv == 0 {
                return None;
            }
            if matches!(reply[3], 0x10 | 0x11) && reply[4] < 20 {
                let full = reply[3] == 0x11 && reply[4] >= 10;
                let level = if full {
                    100
                } else {
                    hyperx_flight_percent_from_mv(mv)
                };
                voltage_mv = Some(mv);
                (level, true)
            } else if matches!(reply[3], 0x0D..=0x0F) {
                voltage_mv = Some(mv);
                (hyperx_flight_percent_from_mv(mv), false)
            } else {
                return None;
            }
        }
        HyperXDeviceProtocol::StingerCoreFeature => {
            let state = reply[9];
            let mv = u32::from(u16::from_le_bytes([reply[11], reply[12]]));
            match state {
                0x03 => {
                    if !(2500..=4600).contains(&mv) {
                        return None;
                    }
                    voltage_mv = Some(mv);
                    (hyperx_stinger_core_percent_from_mv(mv, false), false)
                }
                0x05 => {
                    if !(2500..=4600).contains(&mv) {
                        return None;
                    }
                    voltage_mv = Some(mv);
                    (hyperx_stinger_core_percent_from_mv(mv, true), true)
                }
                0x06 => {
                    if (2500..=4600).contains(&mv) {
                        voltage_mv = Some(mv);
                    }
                    (100, false)
                }
                _ => return None,
            }
        }
        HyperXDeviceProtocol::HpVendor50 => {
            let (level, state) = (reply[2], reply[3]);
            if level > 100 || state > 1 {
                return None;
            }
            (u32::from(level), state == 1)
        }
        HyperXDeviceProtocol::CloudFlight2 | HyperXDeviceProtocol::InstantPair => return None,
    };
    let clean_name = if name.trim().is_empty() {
        "HyperX Wireless"
    } else {
        name.trim()
    };
    let mut reading =
        BatteryReading::new(id, clean_name, level, charging, BatterySource::HyperXHid);
    reading.device_kind = kind;
    reading.voltage_mv = voltage_mv;
    Some(reading)
}

// ---------------------------------------------------------------------------
// 2. Glorious Wireless Mice & GMMK Keyboards (0x258A / 0x320F / 0x093A)
// ---------------------------------------------------------------------------

pub fn glorious_model_name(vid: u16, pid: u16) -> Option<&'static str> {
    match (vid, pid) {
        (GLORIOUS_VID_SINOWEALTH, 0x2011) => Some("Glorious Model O Wireless"),
        (GLORIOUS_VID_SINOWEALTH, 0x2012) => Some("Glorious Model D Wireless"),
        (GLORIOUS_VID_SINOWEALTH, 0x2013) => Some("Glorious Model O- Wireless"),
        (GLORIOUS_VID_SINOWEALTH, 0x2014) => Some("Glorious Model D- Wireless"),
        (GLORIOUS_VID_SINOWEALTH, 0x2015) => Some("Glorious Model I 2 Wireless"),
        (GLORIOUS_VID_SINOWEALTH, 0x2016) => Some("Glorious Model O 2 Wireless"),
        (GLORIOUS_VID_SINOWEALTH, 0x2017) => Some("Glorious Model O PRO"),
        (GLORIOUS_VID_SINOWEALTH, 0x2018) => Some("Glorious Series One PRO"),
        (GLORIOUS_VID_SINOWEALTH, 0x2019) => Some("Glorious Model D 2 Wireless"),
        (GLORIOUS_VID_SINOWEALTH, 0x2020) => Some("Glorious Model D 2 PRO"),
        // 258A:2022 is the original Model O Wireless 2.4 GHz receiver.
        (GLORIOUS_VID_SINOWEALTH, 0x2022) => Some("Glorious Model O Wireless"),
        (GLORIOUS_VID_PIXART, 0x821A) => Some("Glorious Model O Wireless"),
        (GLORIOUS_VID_PIXART, 0x822A) => Some("Glorious Model D Wireless"),
        (GLORIOUS_VID_PIXART, 0x823A) => Some("Glorious Model O- Wireless"),
        (GLORIOUS_VID_PIXART, 0x824A) => Some("Glorious Model I 2 Wireless"),
        (GLORIOUS_VID_GMMK, 0x5044 | 0x5046) => Some("Glorious GMMK PRO Wireless"),
        // 0x5088 is shared with incompatible EVision keyboards (Bug GL1); only claim 0x5092 unconditionally.
        (GLORIOUS_VID_GMMK, 0x5092) => Some("Glorious GMMK 3 Wireless"),
        _ => None,
    }
}

pub fn is_glorious_keyboard(vid: u16, pid: u16, product: &str) -> bool {
    if vid != GLORIOUS_VID_GMMK {
        return false;
    }
    if pid == 0x5088 {
        let lower = product.to_ascii_lowercase();
        return lower.contains("gmmk") || lower.contains("glorious");
    }
    if glorious_model_name(vid, pid).is_some() {
        return true;
    }
    product.to_ascii_lowercase().contains("gmmk")
}

pub fn is_glorious_device(vid: u16, pid: u16, product: &str) -> bool {
    if vid == GLORIOUS_VID_GMMK && pid == 0x5088 {
        return is_glorious_keyboard(vid, pid, product);
    }
    if glorious_model_name(vid, pid).is_some() {
        return true;
    }
    if !matches!(
        vid,
        GLORIOUS_VID_SINOWEALTH | GLORIOUS_VID_GMMK | GLORIOUS_VID_PIXART
    ) {
        return false;
    }
    let lower = product.to_ascii_lowercase();
    lower.contains("glorious")
        || lower.contains("gmmk")
        || lower.contains("model o")
        || lower.contains("model d")
        || lower.contains("model i")
}

/// Glorious wireless battery function id.
pub const GLORIOUS_FN_BATTERY: u8 = 0x83;
/// First reply byte while the mouse is asleep / out of range.
pub const GLORIOUS_ASLEEP: u8 = 0xA4;

/// Builds the 64/65-byte Glorious battery query feature report:
/// `[report 00] 00 00 02 02 00 83`.
pub fn build_glorious_request(report_len: usize) -> Vec<u8> {
    let len = report_len.max(64);
    let mut packet = vec![0u8; len];
    let offset = usize::from(len >= 65);
    packet[offset + 2] = 0x02;
    packet[offset + 3] = 0x02;
    packet[offset + 5] = GLORIOUS_FN_BATTERY;
    packet
}

/// Parses a 64/65-byte Glorious wireless mouse / GMMK keyboard feature report reply.
pub fn parse_glorious_reply(
    raw: &[u8],
    vid: u16,
    pid: u16,
    id: &str,
    name: &str,
) -> Option<BatteryReading> {
    let payload = if raw.len() >= 65 && raw[0] == 0x00 {
        &raw[1..]
    } else {
        raw
    };
    if payload.len() < 9 {
        return None;
    }
    let (level, charging) = if !is_glorious_keyboard(vid, pid, name) {
        crate::wireless_battery::glorious_power(payload)?
    } else if payload[0] == 0x04 && payload[1] == 0x02 {
        // Alternate GMMK Wireless 64-byte status reply: [0x04, 0x02, level, charging]
        let level = payload[2];
        let status = payload[3];
        if level > 100 || status > 2 {
            return None;
        }
        let charging = status == 1;
        if level == 0 && !charging {
            return None;
        }
        (level, charging)
    } else {
        return None;
    };

    let clean_name = if name.trim().is_empty() {
        glorious_model_name(vid, pid).unwrap_or("Glorious Wireless")
    } else {
        name.trim()
    };
    let keyboard = is_glorious_keyboard(vid, pid, clean_name);
    let source = if keyboard {
        BatterySource::Keyboard24gHid
    } else {
        BatterySource::CompxAtkVxe
    };
    let mut reading = BatteryReading::new(id, clean_name, u32::from(level), charging, source);
    reading.device_kind = if keyboard {
        WirelessDeviceKind::Keyboard
    } else {
        WirelessDeviceKind::Mouse
    };
    Some(reading)
}

// ---------------------------------------------------------------------------
// 3. Endgame Gear (VID 0x3367: OP1we, XM2we, XM2w 4k, OP1w 4k)
// ---------------------------------------------------------------------------

pub fn endgame_gear_model_name(pid: u16) -> &'static str {
    match pid {
        0x194C | 0x194D => "Endgame Gear XM2we",
        0x1954 | 0x1955 => "Endgame Gear OP1we",
        0x1964 | 0x1965 => "Endgame Gear XM2w 4k",
        0x1968 | 0x1969 => "Endgame Gear OP1w 4k",
        _ => "Endgame Gear Wireless Mouse",
    }
}

/// XM2we family: the command collection (feature report `0x08`) and the answer collection
/// (input report `0x09`) are separate top-level collections of one physical device.
pub const ENDGAME_GEAR_FEATURE_USAGE_PAGE: u16 = 0xFF02;
pub const ENDGAME_GEAR_INPUT_USAGE_PAGE: u16 = 0xFF01;
const ENDGAME_FRAME_LEN: usize = 17;

/// Compx-style 17-byte command frame sent as feature report `0x08`: `08 <cmd> 00.. <sum>`,
/// where the checksum is `0x4D - sum(bytes[1..16])` (report-id independent). `0x03` asks
/// the radio link state, `0x04` the battery.
pub fn build_endgame_gear_feature_request(command: u8, feature_len: usize) -> Vec<u8> {
    let mut packet = vec![0u8; feature_len.max(ENDGAME_FRAME_LEN)];
    packet[0] = 0x08;
    packet[1] = command;
    packet[ENDGAME_FRAME_LEN - 1] = compx_checksum(&packet[..ENDGAME_FRAME_LEN]);
    packet
}

/// A checksummed input report `0x09` answering `command`.
pub fn is_endgame_gear_input_frame(raw: &[u8], command: u8) -> bool {
    raw.len() >= ENDGAME_FRAME_LEN
        && raw[0] == 0x09
        && raw[1] == command
        && compx_checksum(&raw[..ENDGAME_FRAME_LEN]) == raw[ENDGAME_FRAME_LEN - 1]
}

/// Radio link state answer (`09 03 ...`): byte 6 non-zero = mouse linked to the receiver.
pub fn parse_endgame_gear_link_input(raw: &[u8]) -> Option<bool> {
    is_endgame_gear_input_frame(raw, 0x03).then(|| raw[6] != 0)
}

/// Battery answer (`09 04 ...`): byte 6 = percent, byte 7 = charging (0/1), bytes 8..10 =
/// big-endian millivolts.
pub fn parse_endgame_gear_battery_input(
    raw: &[u8],
    pid: u16,
    id: &str,
    name: &str,
) -> Option<BatteryReading> {
    if !is_endgame_gear_input_frame(raw, 0x04) {
        return None;
    }
    let level = raw[6];
    let charge_flag = raw[7];
    let voltage = u32::from(u16::from_be_bytes([raw[8], raw[9]]));
    if level > 100 || charge_flag > 1 || (level == 0 && charge_flag == 0 && voltage == 0) {
        return None;
    }
    let clean_name = if name.trim().is_empty() {
        endgame_gear_model_name(pid)
    } else {
        name.trim()
    };
    let mut reading = BatteryReading::new(
        id,
        clean_name,
        u32::from(level),
        charge_flag == 1,
        BatterySource::CompxAtkVxe,
    );
    reading.voltage_mv = Some(voltage).filter(|mv| (2800..=4500).contains(mv));
    reading.device_kind = WirelessDeviceKind::Mouse;
    Some(reading)
}

pub fn build_endgame_gear_request(report_len: usize) -> Vec<u8> {
    if report_len == 17 {
        let mut packet = vec![0u8; 17];
        packet[0] = 0x08;
        packet[1] = 0x04;
        packet[16] = 0x49;
        return packet;
    }
    let len = report_len.max(64);
    let mut packet = vec![0u8; len];
    let offset = usize::from(len >= 65);
    packet[offset] = 0x04;
    packet[offset + 1] = 0x02;
    packet
}

pub fn is_valid_endgame_gear_reply(raw: &[u8]) -> bool {
    let payload = if raw.len() >= 10 && raw[0] == 0x00 && matches!(raw[1], 0x04 | 0x08) {
        &raw[1..]
    } else {
        raw
    };
    (payload.len() >= 10 && payload[0] == 0x08 && payload[1] == 0x04)
        || (payload.len() >= 4 && payload[0] == 0x04 && payload[1] == 0x02)
}

pub fn parse_endgame_gear_reply(
    raw: &[u8],
    pid: u16,
    id: &str,
    name: &str,
) -> Option<BatteryReading> {
    let clean_name = if name.trim().is_empty() {
        endgame_gear_model_name(pid)
    } else {
        name.trim()
    };
    if let Some(mut r) = parse_compx17(raw, id, clean_name) {
        r.device_kind = WirelessDeviceKind::Mouse;
        return Some(r);
    }
    let payload = if raw.len() >= 5 && raw[0] == 0x00 && raw[1] == 0x04 {
        &raw[1..]
    } else {
        raw
    };
    if payload.len() >= 4 && payload[0] == 0x04 && payload[1] == 0x02 {
        let status = payload[2];
        let level = payload[3];
        if level > 100 || status > 2 {
            return None;
        }
        let charging = status == 1;
        let voltage_mv = payload
            .get(4..6)
            .map(|b| u16::from_be_bytes([b[0], b[1]]) as u32)
            .filter(|mv| (2800..=4500).contains(mv));
        if level == 0 && !charging && voltage_mv.is_none() {
            return None;
        }
        let mut reading = BatteryReading::new(
            id,
            clean_name,
            u32::from(level),
            charging,
            BatterySource::CompxAtkVxe,
        );
        reading.voltage_mv = voltage_mv;
        reading.device_kind = WirelessDeviceKind::Mouse;
        return Some(reading);
    }
    if let Some(mut r) = parse_compx_nordic(raw, id, clean_name) {
        r.device_kind = WirelessDeviceKind::Mouse;
        return Some(r);
    }
    None
}

// ---------------------------------------------------------------------------
// 4. Finalmouse (VID 0x361D: UltralightX / Starlight-12)
// ---------------------------------------------------------------------------

pub fn finalmouse_model_name(pid: u16) -> &'static str {
    match pid {
        // 361D:0100 is the UltralightX 8K receiver.
        0x0100 => "Finalmouse UltralightX",
        0x0101 => "Finalmouse Starlight Pro",
        0x0200 | 0x0201 => "Finalmouse UltralightX",
        0x0202 | 0x0203 => "Finalmouse UltralightX Pro",
        0x0204 => "Finalmouse UltralightX Competition",
        _ => "Finalmouse Wireless",
    }
}

/// ULX receiver framing: the command goes out as report `0x04` (`04 02` = battery) and the
/// answer comes back as report `0x05` (`05 02 <level> <charging> <mV be>`).
pub fn build_finalmouse_request(report_len: usize) -> Vec<u8> {
    let len = report_len.max(64);
    let mut packet = vec![0u8; len];
    let offset = usize::from(len >= 65);
    packet[offset] = 0x04;
    packet[offset + 1] = 0x02;
    packet
}

fn finalmouse_payload(raw: &[u8]) -> &[u8] {
    if raw.len() >= 5 && raw[0] == 0x00 && matches!(raw[1], 0x04 | 0x05) {
        &raw[1..]
    } else {
        raw
    }
}

/// Accepts the `05 02` answer; an `04 02` frame only counts when it carries data (a bare
/// echo of our own request is not an answer).
pub fn is_valid_finalmouse_reply(raw: &[u8]) -> bool {
    let payload = finalmouse_payload(raw);
    payload.len() >= 4
        && payload[1] == 0x02
        && (payload[0] == 0x05 || (payload[0] == 0x04 && payload[2..].iter().any(|&b| b != 0)))
}

pub fn parse_finalmouse_reply(
    raw: &[u8],
    pid: u16,
    id: &str,
    name: &str,
) -> Option<BatteryReading> {
    if !is_valid_finalmouse_reply(raw) {
        return None;
    }
    let payload = finalmouse_payload(raw);
    let level = payload[2];
    let charge_flag = payload[3];
    if level > 100 || charge_flag > 2 {
        return None;
    }
    let charging = charge_flag == 1;
    let voltage_mv = payload.get(4..6).and_then(|b| {
        let be = u16::from_be_bytes([b[0], b[1]]) as u32;
        if (2800..=4500).contains(&be) {
            return Some(be);
        }
        let le = u16::from_le_bytes([b[0], b[1]]) as u32;
        (2800..=4500).contains(&le).then_some(le)
    });
    if level == 0 && !charging && voltage_mv.is_none() {
        return None;
    }
    let clean_name = if name.trim().is_empty() {
        finalmouse_model_name(pid)
    } else {
        name.trim()
    };
    let mut reading = BatteryReading::new(
        id,
        clean_name,
        u32::from(level),
        charging,
        BatterySource::CompxAtkVxe,
    );
    reading.voltage_mv = voltage_mv;
    reading.device_kind = WirelessDeviceKind::Mouse;
    Some(reading)
}

// ---------------------------------------------------------------------------
// 5. Zowie / BenQ (VID 0x3057 / 0x1EA7: U2, EC-CW, FK2-DW, ZA13-DW)
// ---------------------------------------------------------------------------

pub fn zowie_model_name(vid: u16, pid: u16) -> &'static str {
    match (vid, pid) {
        (ZOWIE_BENQ_VID, 0x0201 | 0x0202) => "ZOWIE EC1-CW",
        (ZOWIE_BENQ_VID, 0x0203 | 0x0204) => "ZOWIE EC2-CW",
        (ZOWIE_BENQ_VID, 0x0205 | 0x0206) => "ZOWIE EC3-CW",
        (ZOWIE_BENQ_VID, 0x0210 | 0x0211) => "ZOWIE U2 Wireless",
        (ZOWIE_BENQ_VID, 0x0212 | 0x0213) => "ZOWIE FK2-DW",
        (ZOWIE_BENQ_VID, 0x0214 | 0x0215) => "ZOWIE ZA13-DW",
        (ZOWIE_BENQ_VID, 0x0216 | 0x0217) => "ZOWIE S2-DW",
        (ZOWIE_BENQ_VID, 0x0218 | 0x0219) => "ZOWIE EC2-DW",
        (ZOWIE_ENHANCED_RX_VID, 0x0907 | 0x0908) => "ZOWIE Enhanced Receiver",
        (ZOWIE_BENQ_RX_VID, _) => "ZOWIE Wireless Receiver",
        _ => "ZOWIE Wireless Mouse",
    }
}

fn has_product_token(lower: &str, token: &str) -> bool {
    let bytes = lower.as_bytes();
    for (start, _) in lower.match_indices(token) {
        let end = start + token.len();
        let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
    }
    false
}

fn is_zowie_product(product: &str) -> bool {
    const ZOWIE_MODELS: &[&str] = &[
        "ec1-cw", "ec2-cw", "ec3-cw", "ec1-dw", "ec2-dw", "ec3-dw", "fk2-dw", "za13-dw", "s2-dw",
        "u2-dw", "u2",
    ];
    let lower = product.to_ascii_lowercase();
    lower.contains("zowie")
        || ZOWIE_MODELS
            .iter()
            .any(|model| has_product_token(&lower, model))
}

pub fn is_zowie_device(vid: u16, pid: u16, product: &str) -> bool {
    match vid {
        ZOWIE_BENQ_VID => true,
        ZOWIE_ENHANCED_RX_VID => matches!(pid, 0x0907 | 0x0908) || is_zowie_product(product),
        // 0x04A5 is BenQ's corporate VID (monitors, ScreenBar, etc.): only explicit ZOWIE
        // branding or token-bounded ZOWIE wireless mouse models may match.
        ZOWIE_BENQ_RX_VID => is_zowie_product(product),
        _ => false,
    }
}

/// ZOWIE battery exchanges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZowieProtocol {
    /// 0x3057 / 0x1EA7 receivers: `05 01 02` -> `05 01 02 <level> <charging>` or the
    /// 4-step `05 02 <step> <charging>` indicator.
    Legacy,
    /// 0x04A5 EC-CW receivers: output `00 A5 03` -> `A5 03 <level> <charging>`.
    EcCw,
    /// 0x04A5 U2 / *-DW receivers: feature `08 B4 15`, answered as input report `09 B4 15
    /// <level> <charging>` on the receiver's `0x09` collection.
    U2Dw,
}

pub fn zowie_protocol(vid: u16, pid: u16, product: &str) -> Option<ZowieProtocol> {
    if !is_zowie_device(vid, pid, product) {
        return None;
    }
    if vid != ZOWIE_BENQ_RX_VID {
        return Some(ZowieProtocol::Legacy);
    }
    let lower = product.to_ascii_lowercase();
    if has_product_token(&lower, "u2")
        || has_product_token(&lower, "u2-dw")
        || lower.contains("-dw")
        || has_product_token(&lower, "dw")
    {
        Some(ZowieProtocol::U2Dw)
    } else {
        Some(ZowieProtocol::EcCw)
    }
}

pub fn build_zowie_request(report_len: usize) -> Vec<u8> {
    let len = report_len.max(64);
    let mut packet = vec![0u8; len];
    let offset = usize::from(len >= 65);
    packet[offset] = 0x05;
    packet[offset + 1] = 0x01;
    packet[offset + 2] = 0x02;
    packet
}

/// EC-CW (0x04A5): report id `0x00` followed by `A5 03`.
pub fn build_zowie_ec_cw_request(report_len: usize) -> Vec<u8> {
    let mut packet = vec![0u8; report_len.max(64)];
    packet[1] = 0xA5;
    packet[2] = 0x03;
    packet
}

/// U2 / DW (0x04A5): feature report `0x08` carrying `B4 15`.
pub fn build_zowie_dw_feature_request(report_len: usize) -> Vec<u8> {
    let mut packet = vec![0u8; report_len.max(3)];
    packet[0] = 0x08;
    packet[1] = 0xB4;
    packet[2] = 0x15;
    packet
}

fn zowie_payload(raw: &[u8]) -> &[u8] {
    if raw.len() >= 5 && raw[0] == 0x00 && matches!(raw[1], 0x05 | 0xA5) {
        &raw[1..]
    } else {
        raw
    }
}

pub fn is_valid_zowie_reply(raw: &[u8]) -> bool {
    let payload = zowie_payload(raw);
    (payload.len() >= 5 && payload[..3] == [0x05, 0x01, 0x02])
        || (payload.len() >= 4 && payload[..2] == [0x05, 0x02])
        || (payload.len() >= 4 && payload[..2] == [0xA5, 0x03])
        || (payload.len() >= 5 && payload[..3] == [0x09, 0xB4, 0x15])
}

pub fn parse_zowie_reply(
    raw: &[u8],
    vid: u16,
    pid: u16,
    id: &str,
    name: &str,
) -> Option<BatteryReading> {
    if !is_valid_zowie_reply(raw) {
        return None;
    }
    let payload = zowie_payload(raw);
    let percent = |level: u8, charge_flag: u8| -> Option<(u8, bool)> {
        if level > 100 || charge_flag > 1 {
            return None;
        }
        let charging = charge_flag == 1;
        if level == 0 && !charging {
            return None;
        }
        Some((level, charging))
    };
    let (level, charging) = match (payload[0], payload[1]) {
        (0x05, 0x01) => percent(payload[3], payload[4])?,
        (0x05, 0x02) => {
            // 4-step enhanced receiver LED battery indicator (1..=4 -> 25/50/75/100%).
            let step = payload[2];
            let charge_flag = payload[3];
            if !(1..=4).contains(&step) || charge_flag > 1 {
                return None;
            }
            (step * 25, charge_flag == 1)
        }
        (0xA5, 0x03) => percent(payload[2], payload[3])?,
        (0x09, 0xB4) => percent(payload[3], payload[4])?,
        _ => return None,
    };

    let clean_name = if name.trim().is_empty() {
        zowie_model_name(vid, pid)
    } else {
        name.trim()
    };
    let mut reading = BatteryReading::new(
        id,
        clean_name,
        u32::from(level),
        charging,
        BatterySource::CompxAtkVxe,
    );
    reading.device_kind = WirelessDeviceKind::Mouse;
    Some(reading)
}

// ---------------------------------------------------------------------------
// 6. Keychron Wireless Keyboards (VID 0x3434, Raw HID 0xFF60 / 0xFFC1)
// ---------------------------------------------------------------------------
//
// There is deliberately no Keychron raw-HID battery *probe*: `07 xx` on the VIA raw-HID
// channel is VIA's custom *set*-value command, so writing it to a keyboard could change a
// setting. Keychron batteries come from the BLE Battery Service (BLE mode) or the Standard
// HID battery usages (2.4 GHz receiver); this parser only decodes the Compx/Nordic battery
// frame a Keychron receiver may push on its own.

pub fn is_keychron_keyboard(vid: u16, pid: u16, product: &str, usage_page: u16) -> bool {
    if vid != KEYCHRON_VID {
        return false;
    }
    let lower = product.to_ascii_lowercase();
    if lower.contains("mouse") || lower.contains("keychron m") || (pid & 0xFF00) == 0xD000 {
        return false;
    }
    matches!(
        usage_page,
        KEYCHRON_RAW_HID_USAGE_PAGE | KEYCHRON_VENDOR_USAGE_PAGE
    ) && ((0x0100..=0x0FFF).contains(&pid)
        || lower.contains("keychron")
        || lower.contains("lemokey")
        || lower.contains("keyboard"))
}

pub fn keychron_model_name(pid: u16, product: &str) -> &'static str {
    if !product.trim().is_empty() {
        return "Keychron Wireless Keyboard";
    }
    match pid & 0xFF00 {
        0x0100..=0x02FF => "Keychron K Pro Wireless",
        0x0300..=0x04FF => "Keychron K Max Wireless",
        0x0500..=0x06FF => "Keychron Q Pro Wireless",
        0x0700..=0x08FF => "Keychron Q Max Wireless",
        0x0900..=0x0AFF => "Keychron V Max Wireless",
        0xD000 => "Keychron Wireless Mouse",
        _ => "Keychron Wireless Keyboard",
    }
}

/// Decodes only the Compx/Nordic battery frame (`08 04 ...` / `04 ...`) a Keychron 2.4 GHz
/// receiver reports. The VIA `07 01` raw-HID form is intentionally not parsed (and never
/// requested): `07` is VIA's custom *set*-value command.
pub fn parse_keychron_raw_hid_reply(
    raw: &[u8],
    pid: u16,
    id: &str,
    name: &str,
) -> Option<BatteryReading> {
    let clean_name = if name.trim().is_empty() {
        keychron_model_name(pid, name)
    } else {
        name.trim()
    };
    let mut reading = parse_compx_nordic(raw, id, clean_name)?;
    reading.source = BatterySource::Keyboard24gHid;
    reading.device_kind = WirelessDeviceKind::Keyboard;
    Some(reading)
}

// ---------------------------------------------------------------------------
// 6b. WLMouse Wireless Gaming Mice (VID 0x36A7: Beast X / Sword X / YING / Miao)
// ---------------------------------------------------------------------------

/// Maps known WLMouse (`0x36A7`) 8K/1K receiver & wired PIDs to display names.
pub fn wlmouse_model_name(pid: u16) -> &'static str {
    match pid {
        0xA856 => "WLMouse Beast X V2 8K",
        0xA860 | 0xA861 => "WLMouse Beast G",
        0xA866 | 0xA867 => "WLMouse Miao 8K",
        0xA874 | 0xA875 => "WLMouse YING 8K",
        0xA880 | 0xA882 => "WLMouse Beast X Max",
        0xA884 | 0xA887 => "WLMouse Beast X 8K",
        0xA885 => "WLMouse Beast X Mini",
        _ => "WLMouse Wireless Mouse",
    }
}

/// WLMouse 65-byte feature-report battery query command (`0x83` at offset 6 / payload[5]).
pub const WLMOUSE_CMD_BATTERY: u8 = 0x83;
/// WLMouse status byte indicating the mouse is asleep / out of range.
pub const WLMOUSE_ASLEEP: u8 = 0xA4;
pub const WLMOUSE_BUSY: u8 = 0xA2;

/// Builds the 64/65-byte WLMouse HID feature report querying battery status:
/// `[report 00] 00 00 02 02 00 83 ...` (command `0x83` at byte 6 of a 65-byte report).
pub fn build_wlmouse_request(report_len: usize) -> Vec<u8> {
    let len = report_len.max(64);
    let mut packet = vec![0u8; len];
    let offset = usize::from(len >= 65);
    packet[offset + 2] = 0x02;
    packet[offset + 3] = 0x02;
    packet[offset + 5] = WLMOUSE_CMD_BATTERY;
    packet
}

/// Parses a 64/65-byte WLMouse (`0x36A7`) HID feature report reply.
///
/// A1 is ready. Older Beast X receivers also have a nonzero A0 fixture.
/// A zero status can be the request itself, even with stale trailing bytes.
pub fn parse_wlmouse_reply(raw: &[u8], pid: u16, id: &str, name: &str) -> Option<BatteryReading> {
    let payload = match raw {
        [0, payload @ ..] if payload.len() == 64 => payload,
        payload if payload.len() == 64 => payload,
        _ => return None,
    };
    let level = payload[7];
    match payload[0] {
        0xA1 if payload[1..6] == [0, 2, 2, 0, WLMOUSE_CMD_BATTERY] => {}
        0xA0 if level > 0 && payload[1..6] == [0, 0, 2, 0, WLMOUSE_CMD_BATTERY] => {}
        _ => return None,
    }
    let charging = payload[6] == 1;
    if payload[6] > 1 || level > 100 {
        return None;
    }
    let clean_name = if name.trim().is_empty() {
        wlmouse_model_name(pid)
    } else {
        name.trim()
    };
    let mut reading = BatteryReading::new(
        id,
        clean_name,
        u32::from(level),
        charging,
        BatterySource::CompxAtkVxe,
    );
    reading.device_kind = WirelessDeviceKind::Mouse;
    Some(reading)
}

// ---------------------------------------------------------------------------
// 6c. NuPhy 2.4G Wireless Keyboards (VID 0x19F5: Air75 V2 / Halo75 V2 / NuPhyIO)
// ---------------------------------------------------------------------------

pub fn nuphy_model_name(pid: u16) -> &'static str {
    match pid {
        0x3245 | 0x3246 => "NuPhy Air75 V2",
        0x32F5 => "NuPhy Halo75 V2",
        0x3247 => "NuPhy Halo96 V2",
        0x2620 => "NuPhy Kick75 IO",
        0x324A | 0xA011 => "NuPhy WH80",
        _ => "NuPhy Wireless Keyboard",
    }
}

/// Builds the 64/65-byte NuPhy `GetFunc` battery query (`55 05 00 21 01 20 00 00 ...`).
pub fn build_nuphy_request(report_len: usize) -> Vec<u8> {
    let len = report_len.max(64);
    let mut packet = vec![0u8; len];
    let offset = usize::from(len >= 65);
    packet[offset] = 0x55;
    packet[offset + 1] = 0x05;
    packet[offset + 2] = 0x00;
    packet[offset + 3] = 0x21;
    packet[offset + 4] = 0x01;
    packet[offset + 5] = 0x20;
    packet
}

fn nuphy_payload(raw: &[u8]) -> &[u8] {
    if raw.len() >= 65 && raw[0] == 0x00 && raw[1] == 0xAA {
        &raw[1..]
    } else {
        raw
    }
}

/// Validates a 64-byte NuPhyIO reply (Bug K3): requires header `AA 05 00`,
/// checksum `payload[3] == sum(payload[4..64]) & 0xFF`, and echo `payload[4..8] == [01, 20, 00, 00]`.
pub fn is_valid_nuphy_reply(raw: &[u8]) -> bool {
    let payload = nuphy_payload(raw);
    if payload.len() < 64
        || payload[0] != 0xAA
        || payload[1] != 0x05
        || payload[2] != 0x00
        || payload[4..8] != [0x01, 0x20, 0x00, 0x00]
    {
        return false;
    }
    let expected = payload[4..64]
        .iter()
        .fold(0u8, |acc, &b| acc.wrapping_add(b));
    payload[3] == expected
}

/// Parses a NuPhy `AA 05 ...` 64/65-byte battery reply.
///
/// Byte 8 encodes `level = byte & 0x7F` (0..=100) and `charging = (byte & 0x80) != 0`.
pub fn parse_nuphy_reply(raw: &[u8], pid: u16, id: &str, name: &str) -> Option<BatteryReading> {
    if !is_valid_nuphy_reply(raw) {
        return None;
    }
    let payload = nuphy_payload(raw);
    let packed = payload[8];
    let level = packed & 0x7F;
    let charging = (packed & 0x80) != 0;
    if level > 100 || (level == 0 && !charging) {
        return None;
    }
    let clean_name = if name.trim().is_empty() {
        nuphy_model_name(pid)
    } else {
        name.trim()
    };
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

// ---------------------------------------------------------------------------
// 7. Compx / ATK / VXE / MCHOSE / Lamzu / WLMouse / Scyrox model name lookup
// ---------------------------------------------------------------------------

pub fn compx_default_model_name(vendor_id: u16, product_id: u16) -> &'static str {
    match (vendor_id, product_id) {
        (0x373B, 0x1119) => "ATK A9 Ultra",
        (0x373B, 0x1101) => "ATK F1 Pro Max",
        (0x373B, 0x1102) => "ATK X1 Ultra",
        (0x373B, 0x1108) => "ATK Z1 Ultra",
        (0x373B, 0x10F0) => "ATK 1K Wireless Mouse",
        (0x373B, _) => "ATK Wireless Mouse",
        (WLMOUSE_VID, pid) => wlmouse_model_name(pid),
        (MCHOSE_VID, 0x100C) => "MCHOSE A5 Wireless",
        (MCHOSE_VID, 0x1015) => "MCHOSE A7 Wireless",
        (MCHOSE_VID, _) => "MCHOSE Wireless Mouse",
        (MCHOSE_REALTEK_VID, 0x1020) => "MCHOSE L7 Pro",
        (MCHOSE_REALTEK_VID, _) => "MCHOSE Wireless Mouse",
        (0x36B0, _) => "Scyrox Wireless Mouse",
        (PULSAR_VID, 0x1403) => "Pulsar X2H Wireless",
        (PULSAR_VID, 0x3401) => "Pulsar Xlite V4 Wireless",
        (PULSAR_VID, _) => "Pulsar Wireless Mouse",
        (0x372E, _) => "Lamzu Wireless Mouse",
        (LAMZU_VID_V2, _) => "Lamzu 8K Wireless Mouse",
        (0x359B, _) => "Ninjutso Sora Wireless",
        (0x248A, _) => "Ajazz / Attack Shark Wireless Mouse",
        (0x3151, _) => "Darmoshark / Zaopin Wireless Mouse",
        (0x373E, _) => "Lamzu / Pulsar 8K Wireless Mouse",
        (0x3434, _) => "Keychron Wireless Mouse",
        (0x260D, _) => "Dareu Wireless Mouse",
        (0x7768, _) => "AJAZZ Wireless Mouse",
        (0x2022 | 0x2023, _) => "Darmoshark Wireless Mouse",
        (0x3662, _) => "Pwnage Wireless Mouse",
        (0x35AB, _) => "Higround Wireless Mouse",
        (0x25AA, _) => "Philips Evnia Wireless Mouse",
        (0x35BB, _) => "HECATE Wireless Mouse",
        (0x3738 | 0x3299, _) => "ENDORFY Wireless Mouse",
        (0x12D1, _) => "HUAWEI Wireless Mouse",
        (0x047D, _) => "Kensington Wireless Trackball",
        (0x25A7 | 0x14A5 | 0x363C | 0x369B | 0x379A, _) => "2.4G Wireless Mouse",
        (0x24AE, _) => "Rapoo Wireless Mouse",
        (0x3554, 0xF507) => "Pulsar X2 V2 Wireless",
        (0x3554, 0xF508) => "Pulsar X2H Wireless",
        (0x3554, 0xF509) => "Pulsar Xlite V3 Wireless",
        (0x3554, 0xF50D) => "Lamzu Atlantis Wireless",
        (0x3554, 0xF50F | 0xF510) => "Lamzu Maya / Atlantis Wireless",
        (0x3554, 0xF58A) => "VXE Dragonfly R1 Pro",
        (0x3554, 0xF58B) => "VXE MAD R Major",
        (0x3554, 0xF505) => "VGN Dragonfly F1 MOBA",
        _ => "VXE Wireless Mouse",
    }
}

pub fn keyboard_24g_default_name(vendor_id: u16, product_id: u16) -> &'static str {
    match (vendor_id, product_id) {
        (0x258A, 0x010C) => "AULA F75 Wireless Keyboard",
        (0x258A, 0x013C) => "AULA F99 Wireless Keyboard",
        (0x258A, 0x0152) => "Weikav NUT75 Wireless Keyboard",
        (0x258A, 0x00B5) => "Royal Kludge Wireless Keyboard",
        (0x3554, 0xFA09) => "2.4G Wireless Mechanical Keyboard",
        (0x3151, 0x4011) => "MonsGeek Wireless Keyboard",
        (0x3151, 0x4015) => "Akko Wireless Keyboard",
        (NUPHY_VID, _) => nuphy_model_name(product_id),
        (KEYCHRON_VID, _) => keychron_model_name(product_id, ""),
        (GLORIOUS_VID_GMMK, _) => {
            glorious_model_name(vendor_id, product_id).unwrap_or("Glorious GMMK Wireless")
        }
        _ => "2.4G Wireless Keyboard",
    }
}

// ---------------------------------------------------------------------------
// 8. Bluetooth PnP name cleanup + WirelessDeviceKind classification
// ---------------------------------------------------------------------------

/// Strips Windows Bluetooth audio transport suffixes (`Hands-Free AG Audio`,
/// `Stereo`, `Avrcp Transport`, etc.) so PnP readings show clean device names.
pub fn clean_bluetooth_device_name(raw: &str) -> String {
    let text = raw.trim();
    for suffix in [
        " Hands-Free AG Audio",
        " Hands-Free HF Audio",
        " Hands-Free Audio",
        " Hands-Free",
        " Avrcp Transport",
        " Audio Gateway",
        " Stereo",
        " A2DP",
    ] {
        if let Some(idx) = text.to_ascii_lowercase().find(&suffix.to_ascii_lowercase())
            && idx > 0
        {
            return text[..idx].trim().to_owned();
        }
    }
    text.to_owned()
}

/// Returns `true` when a PnP node description is a generic stack/profile label rather
/// than the physical peripheral's friendly name (so a sibling root node in the same
/// container should supply the display name instead).
pub fn is_generic_bluetooth_node_name(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    if [
        "battery service",
        "generic attribute profile",
        "generic access profile",
        "bluetooth device",
        "bluetooth le device",
        "bluetooth low energy gatt",
        "gatt compliant hid",
        "bluetooth hands-free audio",
        "hands-free ag audio",
        "hands-free hf audio",
        "hands-free audio",
        "avrcp transport",
        "bluetooth le enumerator",
        "hid-compliant mouse",
        "hid-compliant keyboard",
        "hid-compliant device",
        "hid-compliant consumer control",
        "hid-compliant vendor-defined",
        "bthhfpaudio",
        "btha2dp",
    ]
    .iter()
    .any(|pattern| lower.contains(pattern))
    {
        return true;
    }
    lower.starts_with("bth") && lower.contains('\\')
}

/// Hardware-backed classification signals gathered from Bluetooth and HID metadata.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeviceClassificationHints<'a> {
    /// 16-bit BLE GAP Appearance raw value (`(category << 6) | subcategory`).
    pub ble_appearance: Option<u16>,
    /// 24-bit Classic Bluetooth Class of Device raw value.
    pub bluetooth_cod: Option<u32>,
    /// Split Classic Bluetooth Class of Device `(major, minor)` from AEP properties.
    pub bluetooth_cod_parts: Option<(u8, u8)>,
    /// Top-level HID `(usage_page, usage)` from a collection in the same container.
    pub hid_usage: Option<(u16, u16)>,
    /// PnP setup class GUID of the device or a child node in the same container.
    pub pnp_class_guid: Option<&'a str>,
}

/// Classifies a peripheral from its 16-bit BLE GAP Appearance value.
pub fn classify_ble_appearance(raw_appearance: u16) -> Option<WirelessDeviceKind> {
    if raw_appearance == 0 {
        return None;
    }
    let category = raw_appearance >> 6;
    let subcategory = raw_appearance & 0x003F;
    match (category, subcategory) {
        // Human Interface Device (0x00F = 15; raw 960..=1023)
        (0x00F, 1) => Some(WirelessDeviceKind::Keyboard),
        (0x00F, 2 | 8) => Some(WirelessDeviceKind::Mouse),
        (0x00F, 3 | 4) => Some(WirelessDeviceKind::Gamepad),
        // Wearable Audio Device (0x021 = 33; earbuds, headset, headphones, neckband)
        // and Hearing Aid (0x027 = 39)
        (0x021 | 0x027, _) => Some(WirelessDeviceKind::Headphones),
        // Generic Gaming (0x029 = 41)
        (0x029, _) => Some(WirelessDeviceKind::Gamepad),
        _ => None,
    }
}

/// Classifies a peripheral from Classic Bluetooth `(major_class, minor_class)` fields.
pub fn classify_bluetooth_cod_parts(major: u8, minor: u8) -> Option<WirelessDeviceKind> {
    match major {
        // Audio/Video (0x04): wearable headset (1), hands-free (2), headphones (6),
        // portable audio (7), hi-fi audio (10).
        0x04 if matches!(minor, 1 | 2 | 6 | 7 | 10) => Some(WirelessDeviceKind::Headphones),
        // Peripheral (0x05): bits 5..4 of the 6-bit minor field encode keyboard (0x10)
        // and pointing/mouse (0x20); low 4 bits encode joystick (1) / gamepad (2).
        0x05 => {
            if matches!(minor & 0x0F, 1 | 2) {
                Some(WirelessDeviceKind::Gamepad)
            } else if (minor & 0x30) == 0x20 {
                Some(WirelessDeviceKind::Mouse)
            } else if (minor & 0x30) == 0x10 || (minor & 0x30) == 0x30 {
                Some(WirelessDeviceKind::Keyboard)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Classifies a peripheral from a 24-bit Classic Bluetooth Class of Device value.
pub fn classify_bluetooth_cod(cod: u32) -> Option<WirelessDeviceKind> {
    if cod == 0 {
        return None;
    }
    let major = ((cod >> 8) & 0x1F) as u8;
    let minor = ((cod >> 2) & 0x3F) as u8;
    classify_bluetooth_cod_parts(major, minor)
}

/// Classifies a peripheral from its HID `(usage_page, usage)`.
pub fn classify_hid_usage(usage_page: u16, usage: u16) -> Option<WirelessDeviceKind> {
    match (usage_page, usage) {
        // Generic Desktop: Pointer (1), Mouse (2), Joystick (4), Gamepad (5),
        // Keyboard (6), Keypad (7).
        (0x0001, 0x0001 | 0x0002) => Some(WirelessDeviceKind::Mouse),
        (0x0001, 0x0004 | 0x0005) => Some(WirelessDeviceKind::Gamepad),
        (0x0001, 0x0006 | 0x0007) => Some(WirelessDeviceKind::Keyboard),
        // Telephony: Headset (5).
        (0x000B, 0x0005) => Some(WirelessDeviceKind::Headphones),
        _ => None,
    }
}

/// Classifies a peripheral from a PnP device setup class GUID.
pub fn classify_pnp_class_guid(class_guid: &str) -> Option<WirelessDeviceKind> {
    let clean = class_guid
        .trim()
        .trim_start_matches('{')
        .trim_end_matches('}');
    if clean.eq_ignore_ascii_case("4D36E96F-E325-11CE-BFC1-08002BE10318") {
        Some(WirelessDeviceKind::Mouse)
    } else if clean.eq_ignore_ascii_case("4D36E96B-E325-11CE-BFC1-08002BE10318") {
        Some(WirelessDeviceKind::Keyboard)
    } else {
        None
    }
}

/// Classifies a wireless peripheral using hardware metadata (VID/PID, BLE appearance,
/// Bluetooth Class of Device, HID usage, PnP class GUID) before falling back to name,
/// Bluetooth service UUID, and provider source heuristics.
pub fn classify_wireless_device_kind_with_hints(
    vid: u16,
    pid: u16,
    name: &str,
    source: BatterySource,
    instance_or_id: &str,
    hints: DeviceClassificationHints<'_>,
) -> WirelessDeviceKind {
    // 1. Hardware descriptors (BLE Appearance, Classic CoD, HID usage, PnP class) take
    // precedence over generic source/name fallbacks, while exact VID/PID tables still win
    // when available.
    let by_vid_pid = if vid != 0 && pid != 0 {
        let exact = classify_wireless_device_kind(vid, pid, "", BatterySource::StandardHid, "");
        (exact != WirelessDeviceKind::Other).then_some(exact)
    } else {
        None
    };
    if let Some(kind) = by_vid_pid {
        return kind;
    }
    if let Some(kind) = hints.ble_appearance.and_then(classify_ble_appearance) {
        return kind;
    }
    if let Some(kind) = hints
        .bluetooth_cod
        .and_then(classify_bluetooth_cod)
        .or_else(|| {
            hints
                .bluetooth_cod_parts
                .and_then(|(major, minor)| classify_bluetooth_cod_parts(major, minor))
        })
    {
        return kind;
    }
    if let Some(kind) = hints
        .hid_usage
        .and_then(|(page, usage)| classify_hid_usage(page, usage))
    {
        return kind;
    }
    if let Some(kind) = hints.pnp_class_guid.and_then(classify_pnp_class_guid) {
        return kind;
    }
    classify_wireless_device_kind(vid, pid, name, source, instance_or_id)
}

/// Classifies a wireless peripheral into a true [`WirelessDeviceKind`] using
/// exact VID/PID tables first, then brand/model heuristics, Bluetooth service
/// UUIDs, and finally provider source fallback.
pub fn classify_wireless_device_kind(
    vid: u16,
    pid: u16,
    name: &str,
    source: BatterySource,
    instance_or_id: &str,
) -> WirelessDeviceKind {
    // 1. Exact VID/PID hardware tables.
    if vid != 0 && pid != 0 {
        if let Some(profile) = hyperx_profile(vid, pid) {
            return profile.device_kind;
        }
        match (vid, pid) {
            // ASUS ROG Raikiri II controller & ASUS ROG keyboards (Bugs A2/A5)
            (0x0B05, 0x1C92) => return WirelessDeviceKind::Gamepad,
            (
                0x0B05,
                0x193C | 0x193E | 0x196B | 0x1A07 | 0x1A83 | 0x1A85 | 0x1AAE | 0x1AB0 | 0x1B04
                | 0x1B06 | 0x1B3F | 0x1B42 | 0x1B78 | 0x1B7A | 0x1C10 | 0x1C12 | 0x1C24 | 0x1C25
                | 0x1CEA | 0x1CEF | 0x1CF1,
            ) => return WirelessDeviceKind::Keyboard,
            // Razer wireless & USB-cabled wireless keyboards (Bug R5)
            (
                0x1532,
                0x0258 | 0x025A | 0x025C | 0x0271 | 0x027B | 0x0290 | 0x0292 | 0x0296 | 0x0298
                | 0x02B9 | 0x02BA | 0x02C2 | 0x02C4 | 0x02C9 | 0x02CC | 0x02CD | 0x02D2 | 0x02D4
                | 0x02D5 | 0x02D7,
            ) => return WirelessDeviceKind::Keyboard,
            // Sony DualSense / DualShock 4 & Nintendo Switch Pro / Joy-Con
            (0x054C, 0x0CE6 | 0x0DF2 | 0x05C4 | 0x05C5 | 0x09CC | 0x0BA0)
            | (0x057E, 0x2009 | 0x2006 | 0x2007) => {
                return WirelessDeviceKind::Gamepad;
            }
            // SteelSeries Apex Pro Wireless keyboards
            (0x1038, 0x1624 | 0x1626 | 0x162C | 0x162E | 0x1630 | 0x1632) => {
                return WirelessDeviceKind::Keyboard;
            }
            // SteelSeries Aerox / Prime / Rival wireless mice
            (
                0x1038,
                0x1838 | 0x183A | 0x1840 | 0x1852 | 0x1854 | 0x1858 | 0x185A | 0x185C | 0x185E
                | 0x1860 | 0x1874 | 0x1878 | 0x187A | 0x1890 | 0x1842 | 0x1848 | 0x1830 | 0x1832
                | 0x172B,
            ) => return WirelessDeviceKind::Mouse,
            // SteelSeries Arctis / Nova headsets
            (
                0x1038,
                0x12E0 | 0x12E2 | 0x12E5 | 0x12E6 | 0x225D | 0x2290 | 0x2244 | 0x2270 | 0x2202
                | 0x2204 | 0x2206 | 0x2208 | 0x220A | 0x223A | 0x2258 | 0x225A | 0x227A | 0x227E
                | 0x22A1 | 0x229E | 0x22AD | 0x22A4 | 0x22A5 | 0x22A9 | 0x22A7 | 0x2298 | 0x22AB
                | 0x12F0 | 0x12F2 | 0x12F6 | 0x220E | 0x2212 | 0x2216 | 0x2232 | 0x2234 | 0x2236
                | 0x223E | 0x2240 | 0x2242 | 0x2253 | 0x2264 | 0x2269 | 0x226D | 0x230A | 0x2317
                | 0x12B3 | 0x12B6 | 0x1260 | 0x12AD | 0x1252 | 0x12D5 | 0x12D7 | 0x12C2 | 0x12C4
                | 0x1290,
            ) => return WirelessDeviceKind::Headphones,
            // Corsair wireless headsets (Legacy Void/HS70 + Bragi Virtuoso/HS80/Void v2)
            (
                0x1B1C,
                0x0A14 | 0x0A16 | 0x0A17 | 0x0A1A | 0x0A1D | 0x0A2B | 0x0A38 | 0x0A3D | 0x0A3E
                | 0x0A3F | 0x0A40 | 0x0A41 | 0x0A42 | 0x0A43 | 0x0A44 | 0x0A4F | 0x0A51 | 0x0A52
                | 0x0A55 | 0x0A56 | 0x0A62 | 0x0A64 | 0x0A69 | 0x0A6A | 0x0A6B | 0x0A73 | 0x0A75
                | 0x0A97 | 0x1B23 | 0x1B27 | 0x1B29 | 0x1B2A | 0x2A02 | 0x2A03 | 0x2A05 | 0x2A08
                | 0x2A0C | 0x2A0F | 0x2A12 | 0x2A1A,
            ) => return WirelessDeviceKind::Headphones,
            // Razer wireless headsets and earbuds (read-only audio families)
            (
                0x1532,
                0x051A | 0x051C | 0x051E | 0x0528 | 0x052C | 0x0536 | 0x0565 | 0x0567 | 0x0568
                | 0x056B | 0x056C | 0x056E | 0x0574 | 0x0576 | 0x0577 | 0x0579 | 0x057A | 0x057C
                | 0x057D | 0x0587 | 0x0588 | 0x0A4E | 0x0A55 | 0x0A5B | 0x0A64 | 0x101B | 0x101E,
            ) => return WirelessDeviceKind::Headphones,
            // QCY H3 Pro, Xbox Wireless Headset, Skullcandy PLYR headsets
            (0x3654, 0x4A55) | (0x045E, 0x0B17) | (0x34F0, 0x3210 | 0x5310) => {
                return WirelessDeviceKind::Headphones;
            }
            // AULA A7Pro, Akko Verge S9 Ultra, DARKRIM SHADOW, Lenovo VoIP headsets
            (0x38A6, 0x0001) | (0x36EB, 0x0087 | 0x1087) | (0x3654, 0x6901) | (0x17EF, 0xA07D) => {
                return WirelessDeviceKind::Headphones;
            }
            // ENDORFY, Alienware, Fractal, FIFINE, MAONO wireless audio devices
            (0x3738, 0x0072)
            | (0x413C, 0xA515)
            | (0x36BC, 0x0001)
            | (0x3142, 0x00C3)
            | (0x352F, 0x040E | 0x041A) => return WirelessDeviceKind::Headphones,
            // Xiberia, HECATE G5 Max, & Moondrop GM01 Pro wireless headsets
            (0x36F9, 0xC001 | 0xF001 | 0xF002 | 0xF008 | 0xF016)
            | (0x35BB, 0xA00B | 0xA211)
            | (0x35D8, 0x0133) => return WirelessDeviceKind::Headphones,
            // ATK & VGN wireless headsets (10D6 dongles deferred)
            (0x373B, 0x107C | 0x11CA | 0x11CB | 0x1203 | 0x1204 | 0x1262 | 0x12D4 | 0x12D6)
            | (0x372E, 0x10BB) => return WirelessDeviceKind::Headphones,
            // MCHOSE wireless headsets
            (0x0D8C, 0x0343)
            | (0x291D, 0x385D)
            | (0x3837, 0x6009 | 0x600A | 0x600D | 0x6011 | 0x6013 | 0x6045) => {
                return WirelessDeviceKind::Headphones;
            }
            // ASUS ROG & TUF wireless headsets and earbuds
            (
                0x0B05,
                0x18D6 | 0x18D7 | 0x194F | 0x1963 | 0x1A31 | 0x1AFA | 0x1B82 | 0x1B84 | 0x1CAC
                | 0x1E6B,
            ) => return WirelessDeviceKind::Headphones,
            // ROCCAT Syn Max Air wireless headset (3A37 deferred)
            (0x1E7D, 0x3A3F) => return WirelessDeviceKind::Headphones,
            // Sennheiser / EPOS wireless headsets
            (0x1395, 0x009A | 0x0101 | 0x0303) => return WirelessDeviceKind::Headphones,
            // Poly / Plantronics BT600 & BT700 wireless headsets
            (0x047F, 0x02E6 | 0x02EE | 0x02F7) => return WirelessDeviceKind::Headphones,
            // Turtle Beach RACE / CoAP wireless headsets (2232 deferred)
            (0x10F5, 0x2250 | 0x2251 | 0x2253 | 0x225E | 0x2262 | 0x2285 | 0x229B | 0x229E) => {
                return WirelessDeviceKind::Headphones;
            }
            // Audeze Maxwell / Maxwell 2 wireless headsets
            (0x3329, 0x4B18 | 0x4B19 | 0x4B1A | 0x4B1E | 0x4B28 | 0x4B29 | 0x4BA8 | 0x4BA9) => {
                return WirelessDeviceKind::Headphones;
            }
            // Jabra GNP wireless headsets and Link dongles
            (
                0x0B0E,
                0x24C7 | 0x24C8 | 0x24C9 | 0x24CA | 0x24E9 | 0x2517 | 0x2518 | 0x2519 | 0x2546
                | 0x2547 | 0x2548 | 0x2E50 | 0x2E51 | 0x2E56 | 0x2E57,
            ) => return WirelessDeviceKind::Headphones,
            // JBL & AKG wireless headsets
            (
                0x0ECB,
                0x203E | 0x205C | 0x2069 | 0x206B | 0x2088 | 0x20D9 | 0x2115 | 0x2125 | 0x2126
                | 0x2127 | 0x2128 | 0x213B | 0x213D | 0x213E | 0x2140 | 0x218D | 0x218E | 0x219A
                | 0x219B | 0x21A7 | 0x21A9,
            ) => return WirelessDeviceKind::Headphones,
            // Sony PlayStation / INZONE wireless headsets and earbuds
            (0x054C, 0x0D5E | 0x0E53 | 0x0EBF | 0x0EC2 | 0x0ECC | 0x0FA8)
            | (0x12BA, 0x0035 | 0x0050) => {
                return WirelessDeviceKind::Headphones;
            }
            // Logitech Headsets
            (
                0x046D,
                0x0A1F | 0x0A5B | 0x0A66 | 0x0A87 | 0x0A90 | 0x0AB5 | 0x0ABA | 0x0AC4 | 0x0AD0
                | 0x0AD8 | 0x0ADF | 0x0AF7 | 0x0AFE | 0x0B0B | 0x0B18 | 0x0B19 | 0x0B1C | 0x0B21
                | 0x0B2E | 0x0B35 | 0x0B39 | 0x0B45,
            )
            | (
                0x9886,
                0x0014 | 0x0015 | 0x0018 | 0x001D | 0x0026 | 0x002A | 0x002C | 0x002D | 0x0037
                | 0x0038 | 0x0039 | 0x0043 | 0x0044 | 0x0045,
            ) => {
                return WirelessDeviceKind::Headphones;
            }
            // Logitech Keyboards
            (0x046D, 0xC33E | 0xC343 | 0xC34A | 0xC354 | 0xB35B | 0xB363 | 0xB366 | 0xB378) => {
                return WirelessDeviceKind::Keyboard;
            }
            // Logitech Mice
            (
                0x046D,
                0xC088 | 0xC08B | 0xC08D | 0xC094 | 0xC096 | 0xC09B | 0xC09C | 0xB023 | 0xB028
                | 0xB034 | 0xB037,
            ) => return WirelessDeviceKind::Mouse,
            // 2.4G keyboards (AULA, Weikav, Royal Kludge, MonsGeek, Akko; 3554:FA09 17B can be a CompX mouse)
            (0x258A, 0x010C | 0x013C | 0x0152 | 0x00B5) | (0x3151, 0x4011 | 0x4015) => {
                return WirelessDeviceKind::Keyboard;
            }
            // Glorious GMMK keyboards vs mice (320F:5088 requires GMMK/Glorious product string, Bug GL1)
            (GLORIOUS_VID_GMMK, 0x5044 | 0x5046 | 0x5092) => {
                return WirelessDeviceKind::Keyboard;
            }
            (GLORIOUS_VID_SINOWEALTH, 0x2011..=0x2022)
            | (GLORIOUS_VID_PIXART, 0x821A | 0x822A | 0x823A | 0x824A) => {
                return WirelessDeviceKind::Mouse;
            }
            // Endgame Gear, Finalmouse, WLMouse, Pulsar, Lamzu, Zowie
            (ENDGAME_GEAR_VID, _)
            | (FINALMOUSE_VID, _)
            | (WLMOUSE_VID, _)
            | (PULSAR_VID, _)
            | (0x372E | 0x373E | LAMZU_VID_V2, _)
            | (MCHOSE_REALTEK_VID, _)
            | (ZOWIE_BENQ_VID, _) => {
                return WirelessDeviceKind::Mouse;
            }
            (ZOWIE_ENHANCED_RX_VID, 0x0907 | 0x0908) => return WirelessDeviceKind::Mouse,
            // NuPhy wireless keyboards
            (NUPHY_VID, _) => return WirelessDeviceKind::Keyboard,
            _ => {}
        }
    }

    // 2. Name-based model classification (order resolves ambiguous strings like "G PRO X SUPERLIGHT").
    let lower = name.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));

    // Check explicit mouse models first when they share brand tokens with headsets ("G PRO X SUPERLIGHT", "Keychron M3", "Pulsefire").
    if has(&[
        "superlight",
        "keychron m",
        "pulsefire",
        "model o",
        "model d",
        "model i",
        "op1we",
        "op1w",
        "xm2we",
        "xm2w",
        "ultralightx",
        "starlight",
        "ec1-cw",
        "ec2-cw",
        "ec3-cw",
        "ec2-dw",
        "fk2-dw",
        "za13-dw",
        "s2-dw",
        "zowie",
    ]) {
        return WirelessDeviceKind::Mouse;
    }

    // Gamepads
    if has(&[
        "dualsense",
        "dualshock",
        "xbox",
        "switch pro",
        "joy-con",
        "gamepad",
        "controller",
        "joystick",
        "wolverine",
        "raikiri",
        "8bitdo",
        "scuf",
    ]) {
        return WirelessDeviceKind::Gamepad;
    }

    // Headphones & earbuds (gaming headsets + mainstream BT audio)
    if has(&[
        "airpods",
        "beats",
        "wh-1000",
        "wf-1000",
        "xm4",
        "xm5",
        "xm3",
        "linkbuds",
        "inzone",
        "bose",
        "quietcomfort",
        "qc35",
        "qc45",
        "sennheiser",
        "momentum",
        "jabra",
        "evolve",
        "soundcore",
        "anker",
        "galaxy buds",
        "pixel buds",
        "nothing ear",
        "arctis",
        "nova pro",
        "nova 7",
        "nova 5",
        "nova 3",
        "cloud ii",
        "cloud iii",
        "cloud alpha",
        "cloud flight",
        "cloud stinger",
        "cloud mini",
        "blackshark",
        "barracuda",
        "kraken",
        "kaira",
        "nari",
        "hs80",
        "hs70",
        "hs65",
        "hs55",
        "virtuoso",
        "void ",
        "delta s",
        "cetra",
        "pelta",
        "strix go",
        "g733",
        "g535",
        "g435",
        "g935",
        "pro x 2",
        "pro x wireless",
        "astro a",
        "zone wireless",
        "hands-free",
        "headset",
        "headphone",
        "earbud",
        "earphone",
        "buds",
        "audio gateway",
        "kulaklık",
        "kulaklik",
    ]) {
        return WirelessDeviceKind::Headphones;
    }

    // Keyboards
    if has(&[
        "keyboard",
        "klavye",
        "keypad",
        "mx keys",
        "mx mechanical",
        "g915",
        "g715",
        "g613",
        "apex pro",
        "blackwidow",
        "deathstalker",
        "huntsman",
        "pro type",
        "azoth",
        "falchion",
        "strix scope",
        "claymore",
        "k65",
        "k70",
        "k100",
        "aula",
        "f75",
        "f87",
        "f99",
        "nut75",
        "lucky65",
        "royal kludge",
        "rk61",
        "rk68",
        "rk84",
        "keychron k",
        "keychron q",
        "keychron v",
        "lemokey",
        "monsgeek",
        "akko",
        "gmmk",
        "k99",
        "g75",
        "v75",
        "rs7",
        "wooting",
        "nuphy",
        "air75",
        "air60",
        "air96",
        "halo75",
        "halo96",
        "field75",
        "gem80",
        "kick75",
        "rainy75",
        "epomaker",
        "th80",
        "ek68",
        "cidoo",
        "drunkdeer",
        "bridge75",
        "crush80",
        "evo80",
        "neo65",
        "neo75",
        "neo80",
        "zoom75",
        "qk65",
        "qk75",
        "qk100",
        "redragon",
        "fantech",
        "ak820",
        "ak992",
        "k86",
        "rk s98",
        "rk m75",
        "rk r75",
        "rk87",
        "rk100",
        "keychron b",
        "keychron c",
        "keychron he",
        "pebble keys",
        "wave keys",
        "pop keys",
        "mchose g75",
        "mchose g87",
        "mchose k99",
        "mchose jet",
    ]) {
        return WirelessDeviceKind::Keyboard;
    }

    // Mice
    if has(&[
        "mouse",
        "fare",
        "trackball",
        "g pro",
        "mx master",
        "mx anywhere",
        "mx vertical",
        "g502",
        "g305",
        "g309",
        "g703",
        "g903",
        "viper",
        "deathadder",
        "basilisk",
        "naga",
        "orochi",
        "cobra",
        "aerox",
        "rival",
        "prime wireless",
        "prime mini",
        "harpe",
        "keris",
        "gladius",
        "chakram",
        "spatha",
        "dark core",
        "harpoon",
        "nightsabre",
        "katar",
        "scimitar",
        "m75",
        "dragonfly",
        "mad r",
        "atk ",
        "vxe ",
        "vgn ",
        "mchose",
        "scyrox",
        "wlmouse",
        "beast x",
        "beast g",
        "sword x",
        "strider",
        "ying ",
        "miao",
        "lamzu",
        "atlantis",
        "maya",
        "thorn",
        "paro",
        "inca",
        "tachi",
        "ninjutso",
        "sora",
        "ajazz",
        "attack shark",
        "darmoshark",
        "zaopin",
        "incott",
        "dareu",
        "rapoo",
        "pulsar",
        "crazylight",
        "crazy light",
        "feinmann",
        "x2v2",
        "x2v3",
        "x2a",
        "x2h",
        "xlite",
        "g-wolves",
        "gwolves",
        "htx",
        "hts",
        "vancer",
        "vaxee",
        "waizowl",
        "hitscan",
        "hyperlight",
    ]) {
        return WirelessDeviceKind::Mouse;
    }

    // 3. Bluetooth HFP/HSP/A2DP/AVRCP service UUID fallback.
    let id_lower = instance_or_id.to_ascii_lowercase();
    if [
        "00001108", "0000111e", "0000111f", "0000110b", "0000110d", "0000110e",
    ]
    .iter()
    .any(|uuid| id_lower.contains(uuid))
    {
        return WirelessDeviceKind::Headphones;
    }

    // 4. Source fallback.
    match source {
        BatterySource::GamepadHid | BatterySource::XInput => WirelessDeviceKind::Gamepad,
        BatterySource::Keyboard24gHid => WirelessDeviceKind::Keyboard,
        BatterySource::CompxAtkVxe | BatterySource::RazerHid => WirelessDeviceKind::Mouse,
        BatterySource::SteelSeriesHid | BatterySource::SteelSeriesGg | BatterySource::HyperXHid => {
            WirelessDeviceKind::Headphones
        }
        _ => WirelessDeviceKind::Other,
    }
}

/// Maps a USB Vendor ID to its canonical lowercase vendor token used by
/// `DockSettings::wireless_disabled_vendors()`.
pub fn vendor_token_for_vid(vid: u16) -> Option<&'static str> {
    match vid {
        0x046D | 0x9886 => Some("logitech"),
        0x1532 => Some("razer"),
        0x1038 => Some("steelseries"),
        0x0B05 => Some("asus"),
        0x1B1C => Some("corsair"),
        HP_HYPERX_VID | KINGSTON_HYPERX_VID => Some("hyperx"),
        0x3554 => Some("compx"),
        0x373B => Some("atk"),
        WLMOUSE_VID => Some("wlmouse"),
        MCHOSE_VID | MCHOSE_REALTEK_VID | 0x291D => Some("mchose"),
        0x36B0 => Some("scyrox"),
        PULSAR_VID => Some("pulsar"),
        0x372E | 0x373E | LAMZU_VID_V2 => Some("lamzu"),
        0x359B => Some("ninjutso"),
        0x248A => Some("ajazz"),
        0x3151 => Some("darmoshark"),
        KEYCHRON_VID => Some("keychron"),
        NUPHY_VID => Some("nuphy"),
        0x260D => Some("dareu"),
        0x24AE => Some("rapoo"),
        GLORIOUS_VID_GMMK | GLORIOUS_VID_PIXART => Some("glorious"),
        ENDGAME_GEAR_VID => Some("endgame"),
        FINALMOUSE_VID => Some("finalmouse"),
        ZOWIE_BENQ_VID | ZOWIE_ENHANCED_RX_VID | ZOWIE_BENQ_RX_VID => Some("zowie"),
        0x054C | 0x12BA => Some("sony"),
        0x0ECB => Some("jbl"),
        0x0B0E => Some("jabra"),
        0x3329 => Some("audeze"),
        0x10F5 => Some("turtlebeach"),
        0x047F => Some("poly"),
        0x1395 => Some("sennheiser"),
        0x1E7D => Some("roccat"),
        0x36F9 => Some("xiberia"),
        0x35BB => Some("hecate"),
        0x35D8 => Some("moondrop"),
        0x3738 => Some("endorfy"),
        0x413C => Some("alienware"),
        0x36BC => Some("fractal"),
        0x3142 => Some("fifine"),
        0x352F => Some("maono"),
        0x38A6 => Some("aula"),
        0x36EB => Some("akko"),
        0x3654 => Some("darkrim"),
        0x17EF => Some("lenovo"),
        0x34F0 => Some("skullcandy"),
        0x057E => Some("nintendo"),
        _ => None,
    }
}

#[cfg(test)]
#[path = "../tests/unit/wireless_vendors_ext_tests.rs"]
mod tests;
