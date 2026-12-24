//! Wireless mice that answer one read-only status request.
//!
//! Every ID is matched together with its exact collection, and every reply is checked before a
//! level is shown. An ID is listed only with a capture, a hardware test or a vendor driver that
//! names it and defines both the request and the reply. Sharing a vendor or a collection with a
//! listed device is not enough to send it a request.
//! - `1915:0723`, `0727` and `0728` (`FF0A:0001`, 65/65, iface 3): `41 00 81 01`, checksum
//!   `A1 - sum`. Captured on `0723` and `0728`. The vendor web driver sends it to `0727` and
//!   reads the level and charging bytes used here.
//! - `1915:0725`, `0734`, `0805` and `0746` (same collection and request). Each vendor's web
//!   driver names them. The reply length selects the layout: `8C`/`8E` for the first protocol
//!   version, `98`/`99` for the second. `0746` was read on hardware.
//! - `1915:080C`, a mouse on its cable: `01 00 81 01`, second layout, from the vendor driver.
//! - `17EF:61AF`, `248A:5B2F` and its cable `5B2E` (`FF00:0001`, 33-byte feature `0C`). Captured
//!   on all three.
//! - `32C2:0027` (`FF0F:0001`, 32/16): `0E 20`. Captured.
//! - `391D:1A01`, `1A03` and `1A16` (`FF01:0010`, 65/65, iface 2): `55 30`. Captured on the first
//!   two. The vendor client sends the same request to all three.
//! - `0BDA:4762` (`FF01:0001`, 65-byte feature `12`, payload inverted). Captured on the G3.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::wireless_battery::vendors::phase2::{
    path_matches_interface, remaining_budget_ms, sleep_capped, sum8,
};
use crate::wireless_battery::vendors::*;

static STATUS_SEQ: AtomicU8 = AtomicU8::new(1);

const NORDIC_PIDS: &[u16] = &[0x0723, 0x0725, 0x0727, 0x0728, 0x0734, 0x0746, 0x0805];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusProtocol {
    /// Receiver that forwards the request to its mouse.
    Nordic,
    /// The mouse itself, on its cable.
    NordicCable,
    /// Feature `0C` answered by a plain read.
    LenovoFeature,
    /// Feature `0C` answered after a request whose sequence is echoed.
    DeluxFeature,
    Flare,
    Dragonfly3,
    MchoseInverted,
}

pub fn match_status_mouse(d: &HidDevice) -> Option<StatusProtocol> {
    let shape = (
        d.usage_page,
        d.usage,
        d.input_len,
        d.output_len,
        d.feature_len,
    );
    let mi = |n| path_matches_interface(&d.path, n);
    match (d.vid, d.pid) {
        (0x1915, pid) if NORDIC_PIDS.contains(&pid) && shape == (0xFF0A, 1, 65, 65, 0) && mi(3) => {
            Some(StatusProtocol::Nordic)
        }
        (0x1915, 0x080C) if shape == (0xFF0A, 1, 65, 65, 0) && mi(3) => {
            Some(StatusProtocol::NordicCable)
        }
        (0x17EF, 0x61AF) if shape == (0xFF00, 1, 0, 0, 33) && mi(1) => {
            Some(StatusProtocol::LenovoFeature)
        }
        (0x248A, 0x5B2E | 0x5B2F) if shape == (0xFF00, 1, 0, 0, 33) && mi(1) => {
            Some(StatusProtocol::DeluxFeature)
        }
        (0x32C2, 0x0027) if shape == (0xFF0F, 1, 32, 16, 0) && mi(2) => Some(StatusProtocol::Flare),
        (0x391D, 0x1A01 | 0x1A03 | 0x1A16) if shape == (0xFF01, 0x10, 65, 65, 0) && mi(2) => {
            Some(StatusProtocol::Dragonfly3)
        }
        // The vendor ID belongs to a chip maker, so the product string has to match as well.
        (0x0BDA, 0x4762)
            if (d.usage_page, d.usage, d.feature_len) == (0xFF01, 1, 65)
                && mi(2)
                && matches!(
                    d.product.trim().to_ascii_lowercase().as_str(),
                    "g3 mouse" | "a5 ultra" | "mchose a5 ultra"
                ) =>
        {
            Some(StatusProtocol::MchoseInverted)
        }
        _ => None,
    }
}

pub fn is_status_mouse_collection(device: &HidDevice) -> bool {
    match_status_mouse(device).is_some()
}

/// Percentage and charging flag of one checked reply.
type Power = Option<(u8, bool)>;

fn percent(level: u8, charging: bool) -> Power {
    (1..=100).contains(&level).then_some((level, charging))
}

/// First payload byte of a status exchange with the mouse behind a receiver.
const NORDIC_VIA_RECEIVER: u8 = 0x41;
/// First payload byte of a status exchange with the connected device itself.
const NORDIC_DIRECT: u8 = 0x01;

/// Report-id byte plus a 64-byte payload asking for the mouse status.
pub fn build_nordic_status_request(route: u8) -> [u8; 65] {
    let mut req = [0u8; 65];
    req[1..5].copy_from_slice(&[route, 0x00, 0x81, 0x01]);
    req[64] = 0xA1u8.wrapping_sub(sum8(&req[1..64]));
    req
}

pub fn parse_nordic_status(raw: &[u8], route: u8) -> Option<(u8, bool)> {
    let p = raw.strip_prefix(&[0])?;
    if p.len() != 64 || p[..2] != [route, 0x00] || p[3] != 1 || sum8(p) != 0xA1 {
        return None;
    }
    // The reply length tells the two protocol versions apart. A sleeping mouse sends a shorter one.
    match p[2] {
        0x8C | 0x8E => percent(p[6], p[5] == 1),
        0x98 | 0x99 => percent(p[11], p[10] == 1),
        _ => None,
    }
}

/// Lenovo frames carry a five-character model (`M6030`) at byte 7.
pub fn parse_lenovo_feature(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 20
        || raw[..4] != [0x0C, 0x01, 0x20, 0x00]
        || raw[6] == 0
        || raw[7] != b'M'
        || !raw[8..12].iter().all(u8::is_ascii_digit)
        || raw[19] > 2
    {
        return None;
    }
    percent(raw[18], raw[19] != 0)
}

pub fn build_delux_feature_request(seq: u8) -> [u8; 33] {
    let mut req = [0u8; 33];
    req[..5].copy_from_slice(&[0x0C, 0x01, 0x20, 0x00, seq]);
    req
}

/// Delux frames place the model (`M80x`) at byte 7 or 8, and the level moves with it.
pub fn parse_delux_feature(raw: &[u8], seq: u8) -> Option<(u8, bool)> {
    if raw.len() < 20 || raw[..5] != [0x0C, 0x01, 0x20, 0x00, seq] {
        return None;
    }
    let (link, level, state) = if raw[7..10] == *b"M80" {
        (raw[5], raw[15], raw[14])
    } else if raw[8..11] == *b"M80" {
        (raw[6], raw[18], raw[19])
    } else {
        return None;
    };
    // While charging the firmware answers a full level at once, whatever the real one is.
    if link == 0 || state > 2 || (state == 1 && level == 100) {
        return None;
    }
    percent(level, state != 0)
}

pub fn parse_flare_status(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 10 || raw[..2] != [0x0E, 0x20] || raw[9] & 0x80 == 0 {
        return None;
    }
    percent(raw[8] & 0x7F, raw[8] & 0x80 != 0)
}

pub fn parse_dragonfly3_status(raw: &[u8]) -> Option<(u8, bool)> {
    let p = raw.strip_prefix(&[0])?;
    // Bytes 2 and 3 repeat the request.
    if p.len() < 10
        || p[..2] != [0xAA, 0x30]
        || !matches!(p[2..4], [0, 0] | [0xA5, 0x2E])
        || p[4] != 0x0A
        || p[9] > 1
    {
        return None;
    }
    percent(p[8], p[9] == 1)
}

pub fn build_mchose_inverted_request() -> [u8; 65] {
    let mut req = [0xFFu8; 65];
    req[..2].copy_from_slice(&[0x12, 0xF9]);
    req
}

/// The capture proves the level only, so charging is never reported here.
pub fn parse_mchose_inverted(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 12 || raw[..2] != [0x12, 0xF9] {
        return None;
    }
    let vid = !u16::from_le_bytes([raw[2], raw[3]]);
    let model = !u16::from_le_bytes([raw[4], raw[5]]);
    if !matches!(vid, 0x0001 | 0x0BDA) || model != 0x4762 {
        return None;
    }
    percent(!raw[11], false)
}

fn read_status(
    device: &HidDevice,
    protocol: StatusProtocol,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<(u8, bool)> {
    let exchange = |request: &[u8], parse: &dyn Fn(&[u8]) -> Power| {
        let session = HidSession::open(&device.path, false)?;
        let mut buf = vec![0u8; usize::from(device.input_len)];
        let n = session.transact(
            request,
            &mut buf,
            remaining_budget_ms(budget, 240).max(50),
            |p| parse(p).is_some(),
            cancel,
        )?;
        parse(&buf[..n])
    };
    match protocol {
        StatusProtocol::Nordic | StatusProtocol::NordicCable => {
            let route = if protocol == StatusProtocol::Nordic {
                NORDIC_VIA_RECEIVER
            } else {
                NORDIC_DIRECT
            };
            exchange(&build_nordic_status_request(route), &|raw| {
                parse_nordic_status(raw, route)
            })
        }
        StatusProtocol::Flare => {
            let mut req = [0u8; 16];
            req[..2].copy_from_slice(&[0x0E, 0x20]);
            exchange(&req, &parse_flare_status)
        }
        StatusProtocol::Dragonfly3 => {
            let mut req = [0u8; 65];
            req[1..3].copy_from_slice(&[0x55, 0x30]);
            exchange(&req, &parse_dragonfly3_status)
        }
        StatusProtocol::LenovoFeature => {
            let session = HidSession::open(&device.path, true)?;
            let mut buf = [0u8; 33];
            buf[0] = 0x0C;
            session.get_feature(&mut buf).then_some(())?;
            parse_lenovo_feature(&buf)
        }
        StatusProtocol::DeluxFeature => {
            let session = HidSession::open(&device.path, true)?;
            // The first request after a pause is often answered with an empty frame.
            for _ in 0..2 {
                let seq = STATUS_SEQ.fetch_add(1, Ordering::Relaxed);
                session
                    .set_feature(&build_delux_feature_request(seq))
                    .then_some(())?;
                for _ in 0..3 {
                    if !sleep_capped(20, budget, cancel) {
                        return None;
                    }
                    let mut buf = [0u8; 33];
                    buf[0] = 0x0C;
                    if session.get_feature(&mut buf)
                        && let Some(value) = parse_delux_feature(&buf, seq)
                    {
                        return Some(value);
                    }
                }
            }
            None
        }
        StatusProtocol::MchoseInverted => {
            let session = HidSession::open(&device.path, true)?;
            session
                .set_feature(&build_mchose_inverted_request())
                .then_some(())?;
            if !sleep_capped(20, budget, cancel) {
                return None;
            }
            let mut buf = [0u8; 65];
            buf[0] = 0x12;
            session.get_feature(&mut buf).then_some(())?;
            parse_mchose_inverted(&buf)
        }
    }
}

fn default_name(device: &HidDevice) -> &'static str {
    match (device.vid, device.pid) {
        (0x1915, 0x0723) => "Darmoshark M3 Wireless",
        (0x1915, 0x0725 | 0x0734 | 0x0805) => "Darmoshark Wireless Mouse",
        (0x1915, 0x0727 | 0x0728) => "WAIZOWL OGM Wireless",
        (0x1915, 0x0746 | 0x080C) => "Orbital Pathfinder",
        (0x17EF, 0x61AF) => "Legion M6X Wireless",
        (0x248A, _) => "Delux M800 Pro",
        (0x391D, 0x1A01) => "VGN Dragonfly 3 SE",
        (0x391D, 0x1A03) => "VGN Dragonfly 3 Pro",
        (0x391D, 0x1A16) => "VGN Dragonfly F1 V2 SE",
        _ => "2.4G Wireless Mouse",
    }
}

pub(crate) fn probe_status_mice(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut result = Vec::new();
    for device in devices {
        let Some(protocol) = match_status_mouse(device) else {
            continue;
        };
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        let Some((level, charging)) = read_status(device, protocol, budget, cancel) else {
            continue;
        };
        seen.insert(device.id("hid"));
        let product = device.product.trim();
        let name = if product.is_empty() {
            default_name(device)
        } else {
            product
        };
        result.push(reading_with_meta(
            device.id("kbd24g"),
            name.to_owned(),
            percent_01(i32::from(level)),
            true,
            charging,
            BatterySource::Keyboard24gHid,
            WirelessDeviceKind::Mouse,
            None,
        ));
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if let Some(protocol) = match_status_mouse(device) {
        probe(
            "StatusMouse",
            Ok(match protocol {
                StatusProtocol::Nordic | StatusProtocol::NordicCable => "nordic_ff0a",
                StatusProtocol::LenovoFeature | StatusProtocol::DeluxFeature => "feature_0c",
                StatusProtocol::Flare => "flare_ff0f",
                StatusProtocol::Dragonfly3 => "dragonfly3",
                StatusProtocol::MchoseInverted => "mchose_inverted",
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: (u16, u16), mi: u8, shape: (u16, u16, u16, u16, u16)) -> HidDevice {
        HidDevice {
            path: format!(r"\\?\hid#vid_{:04x}&pid_{:04x}&mi_{mi:02}#1", id.0, id.1),
            vid: id.0,
            pid: id.1,
            usage_page: shape.0,
            usage: shape.1,
            input_len: shape.2,
            output_len: shape.3,
            feature_len: shape.4,
            product: String::new(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn collections_are_exact() {
        let nordic = (0xFF0A, 1, 65, 65, 0);
        for &pid in NORDIC_PIDS {
            assert_eq!(
                match_status_mouse(&device((0x1915, pid), 3, nordic)),
                Some(StatusProtocol::Nordic)
            );
        }
        assert_eq!(
            match_status_mouse(&device((0x1915, 0x080C), 3, nordic)),
            Some(StatusProtocol::NordicCable)
        );
        // Same collection as a listed device, but no protocol evidence: never queried.
        let feature = (0xFF00, 1, 0, 0, 33);
        for pid in [0x074E, 0x0810, 0x3301] {
            assert_eq!(match_status_mouse(&device((0x1915, pid), 3, nordic)), None);
        }
        for id in [(0x17EF, 0x61AF), (0x248A, 0x5B2F), (0x248A, 0x5B2E)] {
            assert!(is_status_mouse_collection(&device(id, 1, feature)));
        }
        assert!(!is_status_mouse_collection(&device(
            (0x17EF, 0x61B7),
            1,
            feature
        )));
        let dragonfly = (0xFF01, 0x10, 65, 65, 0);
        for pid in [0x1A01, 0x1A03, 0x1A16] {
            assert!(is_status_mouse_collection(&device(
                (0x391D, pid),
                2,
                dragonfly
            )));
        }
        // Unlisted ID, wrong interface and wrong length stay untouched.
        for d in [
            device((0x1915, 0xAE1C), 3, nordic),
            device((0x36F9, 0xAA20), 3, nordic),
            device((0x1915, 0x0723), 1, nordic),
            device((0x1915, 0x0723), 3, (0xFF0A, 1, 64, 64, 0)),
            device((0x32C2, 0x0066), 2, (0xFF0F, 1, 32, 16, 0)),
            device((0x391D, 0x1A05), 2, (0xFF01, 0x10, 65, 65, 0)),
        ] {
            assert!(!is_status_mouse_collection(&d));
        }
        let mut g3 = device((0x0BDA, 0x4762), 2, (0xFF01, 1, 21, 0, 65));
        assert_eq!(match_status_mouse(&g3), None);
        g3.product = "G3 Mouse".into();
        assert_eq!(
            match_status_mouse(&g3),
            Some(StatusProtocol::MchoseInverted)
        );
    }

    #[test]
    fn nordic_captures() {
        let parse = |raw: &[u8]| parse_nordic_status(raw, NORDIC_VIA_RECEIVER);
        let req = build_nordic_status_request(NORDIC_VIA_RECEIVER);
        assert_eq!(req[..5], [0, 0x41, 0, 0x81, 1]);
        assert_eq!(sum8(&req), 0xA1);
        // Darmoshark M3 Pro Max, 80%.
        let mut r = [0u8; 65];
        r[1..18].copy_from_slice(&[
            0x41, 0x00, 0x8E, 0x01, 0, 0, 0x50, 0, 1, 3, 3, 0, 0, 1, 0xFF, 0x20, 3,
        ]);
        r[64] = 0x57;
        assert_eq!(parse(&r), Some((80, false)));
        // The receiver's own reply and a damaged frame are not mouse levels.
        for (at, value) in [(1, 0x01), (3, 0x81), (7, 0x51)] {
            let mut bad = r;
            bad[at] = value;
            assert_eq!(parse(&bad), None);
        }
        assert_eq!(parse(&r[1..]), None);
        // WAIZOWL OGM V2 GV, 71%.
        let mut r = [0u8; 65];
        r[1..12].copy_from_slice(&[0x41, 0, 0x8C, 1, 0, 0, 0x47, 0, 3, 2, 6]);
        r[64] = 0xA1u8.wrapping_sub(sum8(&r));
        assert_eq!(parse(&r), Some((71, false)));
        // Orbital Pathfinder V1, 63%.
        let mut r = [0u8; 65];
        r[1..12].copy_from_slice(&[0x41, 0, 0x8E, 1, 0, 0, 0x3F, 0, 0, 3, 6]);
        r[64] = 0xA1u8.wrapping_sub(sum8(&r));
        assert_eq!(parse(&r), Some((63, false)));
    }

    #[test]
    fn nordic_second_layout() {
        let direct = |raw: &[u8]| parse_nordic_status(raw, NORDIC_DIRECT);
        let req = build_nordic_status_request(NORDIC_DIRECT);
        assert_eq!((req[1], req[64]), (0x01, 0x1E));
        // Darmoshark M5 V2 capture, 72%.
        let mut r = [0u8; 65];
        r[1..29].copy_from_slice(&[
            0x01, 0x00, 0x99, 0x01, 0x01, 0x06, 0x15, 0x19, 0x08, 0x08, 0x00, 0x48, 0x00, 0x01,
            0xEE, 0x02, 0xEE, 0x02, 0x05, 0x00, 0x06, 0x03, 0xFF, 0x02, 0x05, 0x05, 0x02, 0x06,
        ]);
        r[64] = 0x77;
        assert_eq!(direct(&r), Some((72, false)));
        // A receiver's own handshake is not the level of a mouse behind it.
        assert_eq!(parse_nordic_status(&r, NORDIC_VIA_RECEIVER), None);
        (r[11], r[64]) = (1, 0x76);
        assert_eq!(direct(&r), Some((72, true)));
        // The same receiver while the mouse sleeps.
        let mut r = [0u8; 65];
        r[1..12].copy_from_slice(&[
            0x01, 0x00, 0x87, 0x03, 0x00, 0x06, 0x15, 0x19, 0x08, 0x08, 0x00,
        ]);
        r[64] = 0xA1u8.wrapping_sub(sum8(&r));
        assert_eq!(direct(&r), None);
    }

    #[test]
    fn feature_0c_captures() {
        let m6x = [
            0x0C, 0x01, 0x20, 0x00, 0x01, 0x01, 0x10, 0x4D, 0x36, 0x30, 0x33, 0x30, 0x01, 0x00,
            0x25, 0x15, 0x01, 0xFF, 0x5E, 0x00, 0xFF, 0x01,
        ];
        assert_eq!(parse_lenovo_feature(&m6x), Some((94, false)));
        for (at, value) in [(3, 1), (6, 0), (7, 0), (9, b'x'), (18, 101), (19, 3)] {
            let mut bad = m6x;
            bad[at] = value;
            assert_eq!(parse_lenovo_feature(&bad), None);
        }

        let frame = |seq, state, level| {
            [
                0x0C, 0x01, 0x20, 0x00, seq, 0x01, 0x0D, 0x4D, 0x38, 0x30, 0x32, 0x18, 0x01, 0x70,
                state, level, 0x01, 0x07, 0xB5, 0x38,
            ]
        };
        assert_eq!(
            parse_delux_feature(&frame(0x41, 0, 0x5E), 0x41),
            Some((94, false))
        );
        assert_eq!(
            parse_delux_feature(&frame(0x1F, 2, 0x64), 0x1F),
            Some((100, true))
        );
        // A full level that appears as soon as the cable is plugged in is not a reading.
        assert_eq!(parse_delux_feature(&frame(0x1F, 1, 0x64), 0x1F), None);
        assert_eq!(parse_delux_feature(&frame(0x41, 0, 0x5E), 0x42), None);
        // The Delux offsets would misread a frame without its model tag.
        assert_eq!(parse_delux_feature(&m6x, 1), None);
        let mut shifted = [0u8; 20];
        shifted[..5].copy_from_slice(&[0x0C, 0x01, 0x20, 0x00, 7]);
        shifted[6] = 1;
        shifted[8..12].copy_from_slice(b"M800");
        shifted[18..].copy_from_slice(&[55, 1]);
        assert_eq!(parse_delux_feature(&shifted, 7), Some((55, true)));
        // M800 on its receiver, 40%, then M802 on the cable with its false full level.
        let receiver = [
            0x0C, 0x01, 0x20, 0x00, 0x02, 0x01, 0x10, 0x00, 0x4D, 0x38, 0x30, 0x30, 0x29, 0x01,
            0x00, 0x25, 0x25, 0xFF, 0x28, 0x00,
        ];
        assert_eq!(parse_delux_feature(&receiver, 2), Some((40, false)));
        let cable = [
            0x0C, 0x01, 0x20, 0x00, 0x01, 0x01, 0x10, 0x00, 0x4D, 0x38, 0x30, 0x32, 0x25, 0x01,
            0x00, 0x70, 0x15, 0xFF, 0x64, 0x01,
        ];
        assert_eq!(parse_delux_feature(&cable, 1), None);
    }

    #[test]
    fn flare_and_dragonfly_captures() {
        let mut r = [0u8; 32];
        r[..10].copy_from_slice(&[0x0E, 0x20, 3, 0x15, 0x45, 0, 0x1C, 0x48, 0x1E, 0x80]);
        assert_eq!(parse_flare_status(&r), Some((30, false)));
        r[8] = 0x80 | 0x3C;
        assert_eq!(parse_flare_status(&r), Some((60, true)));
        r[9] = 0;
        assert_eq!(parse_flare_status(&r), None);

        let mut r = [0u8; 65];
        r[1..11].copy_from_slice(&[0xAA, 0x30, 0, 0, 0x0A, 0, 0, 0, 0x61, 0]);
        assert_eq!(parse_dragonfly3_status(&r), Some((97, false)));
        // Dragonfly 3 Pro, 74%.
        r[1..11].copy_from_slice(&[0xAA, 0x30, 0xA5, 0x2E, 0x0A, 0, 0, 0, 0x4A, 0]);
        assert_eq!(parse_dragonfly3_status(&r), Some((74, false)));
        r[1] = 0x55;
        assert_eq!(parse_dragonfly3_status(&r), None);
    }

    #[test]
    fn inverted_mchose_capture() {
        let req = build_mchose_inverted_request();
        assert_eq!(req[..4], [0x12, 0xF9, 0xFF, 0xFF]);
        let r = [
            0x12, 0xF9, 0xFE, 0xFF, 0x9D, 0xB8, 0xFF, 0xFF, 0xFF, 0xF9, 0xF6, 0xEE,
        ];
        assert_eq!(parse_mchose_inverted(&r), Some((17, false)));
        assert_eq!(parse_mchose_inverted(&req), None);
        let mut bad = r;
        bad[4] = 0x9C;
        assert_eq!(parse_mchose_inverted(&bad), None);
    }
}
