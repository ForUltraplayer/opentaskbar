//! Wireless mice that push their battery state. Strictly listen-only: nothing is ever written.
//!
//! An ID is listed only when its own pushed battery frame is documented.
//! - Rapoo (`24AE`, `FF00:0002`): report `07` on the 16/19-byte collection (13 bytes on `1417`),
//!   and `BB B0` on the older 7-byte collection of the listed IDs.
//! - Attack Shark, Inphic and other mice on `1D57` receivers (`000A:0000`, 5 bytes):
//!   `03 <model> <event> <state> <level>`, shown after two equal frames.
//!
//! Frames arrive every three to four seconds, so the read-only handle stays open between polls
//! and each poll drains what the system buffered. No extra timer or wait is needed.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::wireless_battery::vendors::phase2::rapoo::RAPOO_VID;
use crate::wireless_battery::vendors::phase2::remaining_budget_ms;
use crate::wireless_battery::vendors::*;

const XENTA_VID: u16 = 0x1D57;
const XENTA_PIDS: &[u16] = &[0xFA2A, 0xFA60, 0xFA61, 0xFA65];
const RAPOO_PIDS: &[u16] = &[0x1414, 0x1417, 0x4614, 0x4617];
const RAPOO_LEGACY_PIDS: &[u16] = &[
    0x1205, 0x1211, 0x1215, 0x1233, 0x1235, 0x1244, 0x185A, 0x1870, 0x4415, 0x4433,
];

const LEVEL_TTL: Duration = Duration::from_mins(30);
/// A handle that stays silent this long is reopened, in case its device was replugged.
const REOPEN_AFTER: Duration = Duration::from_mins(3);
const MAX_FRAMES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushProtocol {
    Rapoo,
    RapooLegacy,
    Xenta,
}

pub fn match_push_mouse(d: &HidDevice) -> Option<PushProtocol> {
    if d.product.to_ascii_lowercase().contains("keyboard") {
        return None;
    }
    let collection = (d.usage_page, d.usage);
    match d.vid {
        RAPOO_VID if collection == (0xFF00, 2) => match d.input_len {
            7 if RAPOO_LEGACY_PIDS.contains(&d.pid) => Some(PushProtocol::RapooLegacy),
            16 | 19 if RAPOO_PIDS.contains(&d.pid) => Some(PushProtocol::Rapoo),
            13 if d.pid == 0x1417 => Some(PushProtocol::Rapoo),
            _ => None,
        },
        XENTA_VID
            if collection == (0x000A, 0) && d.input_len == 5 && XENTA_PIDS.contains(&d.pid) =>
        {
            Some(PushProtocol::Xenta)
        }
        _ => None,
    }
}

pub fn is_push_mouse_collection(device: &HidDevice) -> bool {
    match_push_mouse(device).is_some()
}

/// `[1]` low nibble is the link, `[7]` the state (1 battery, 2 charging), `[8]` the level.
pub fn parse_rapoo_mouse(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 9 || raw[0] != 0x07 || raw[1] & 0x0F > 2 {
        return None;
    }
    rapoo_level(raw[7], raw[8])
}

/// `BB B0 <mode> <dpi lo> <dpi hi> <state> <level>`. A charging level of `7F` means unknown.
pub fn parse_rapoo_legacy(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() != 7 || raw[..2] != [0xBB, 0xB0] {
        return None;
    }
    rapoo_level(raw[5], raw[6])
}

fn rapoo_level(state: u8, level: u8) -> Option<(u8, bool)> {
    let charging = match state {
        1 => false,
        2 => true,
        _ => return None,
    };
    // A switched-off mouse on its cable reports a constant 1% instead of its level.
    ((1..=100).contains(&level) && !(charging && level == 1)).then_some((level, charging))
}

/// Models seen with levels across the percentage range. Others may count in tenths.
const XENTA_PERCENT_MODELS: &[u8] = &[0x24, 0x50, 0x55, 0x73, 0xE5];
/// Counts in tenths: its vendor software multiplies the level by ten, and a full mouse sends 10.
const XENTA_TENTHS_MODEL: u8 = 0x10;
/// Reported to push a constant 100% whatever the real level is.
const XENTA_CONSTANT_MODEL: u8 = 0x0E;

pub fn parse_xenta(raw: &[u8]) -> Option<(u8, bool)> {
    let &[0x03, model, 0x40 | 0x41, state @ 1..=3, level @ 1..=100] = raw else {
        return None;
    };
    let level = match (model, level) {
        (XENTA_CONSTANT_MODEL, _) => return None,
        (XENTA_TENTHS_MODEL, 1..=10) => level * 10,
        (_, 1..=10) if !XENTA_PERCENT_MODELS.contains(&model) => return None,
        _ => level,
    };
    Some((level, state == 3))
}

/// Decodes one frame at a time and keeps the newest confirmed level.
#[derive(Default)]
struct Decoder {
    pending: Option<(u8, bool)>,
    level: Option<(u8, bool)>,
}

impl Decoder {
    fn push(&mut self, protocol: PushProtocol, raw: &[u8]) -> bool {
        let value = match protocol {
            PushProtocol::Rapoo => parse_rapoo_mouse(raw),
            PushProtocol::RapooLegacy => parse_rapoo_legacy(raw),
            PushProtocol::Xenta => parse_xenta(raw),
        };
        let Some(value) = value else {
            return false;
        };
        // The first frame after linking can be a false full level on these receivers.
        if protocol == PushProtocol::Xenta && self.pending.replace(value) != Some(value) {
            return false;
        }
        self.level = Some(value);
        true
    }
}

struct Channel {
    session: HidSession,
    active_at: Instant,
    sampled_at: Option<Instant>,
    decoder: Decoder,
}

static CHANNELS: OnceLock<Mutex<HashMap<String, Channel>>> = OnceLock::new();

fn channels() -> std::sync::MutexGuard<'static, HashMap<String, Channel>> {
    CHANNELS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn probe_push_mice(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    // The handles are owned here while reading, so the lock is never held across device I/O.
    let mut open = std::mem::take(&mut *channels());
    // Close handles of devices that are gone.
    open.retain(|path, _| {
        devices
            .iter()
            .any(|d| d.path == *path && is_push_mouse_collection(d))
    });

    let mut result = Vec::new();
    for device in devices {
        let Some(protocol) = match_push_mouse(device) else {
            continue;
        };
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        let now = Instant::now();
        if let Some(channel) = open.get_mut(&device.path) {
            if now.saturating_duration_since(channel.active_at) > REOPEN_AFTER
                && let Some(session) = HidSession::open_read_only(&device.path)
            {
                channel.session = session;
                channel.active_at = now;
                channel.decoder.pending = None;
            }
        } else if let Some(session) = HidSession::open_read_only(&device.path) {
            open.insert(
                device.path.clone(),
                Channel {
                    session,
                    active_at: now,
                    sampled_at: None,
                    decoder: Decoder::default(),
                },
            );
        }
        let Some(channel) = open.get_mut(&device.path) else {
            continue;
        };
        let mut buf = vec![0u8; usize::from(device.input_len)];
        for _ in 0..MAX_FRAMES {
            if budget.expired(cancel) {
                break;
            }
            let wait = remaining_budget_ms(budget, 50).max(50);
            let Some(n) = channel.session.read_report(&mut buf, wait) else {
                break;
            };
            channel.active_at = Instant::now();
            if channel.decoder.push(protocol, &buf[..n]) {
                channel.sampled_at = Some(channel.active_at);
            }
        }
        let fresh = channel
            .sampled_at
            .is_some_and(|at| at.elapsed() <= LEVEL_TTL);
        let Some((level, charging)) = channel.decoder.level.filter(|_| fresh) else {
            continue;
        };
        seen.insert(device.id("hid"));
        let product = device.product.trim();
        let name = match (product.is_empty(), protocol) {
            (false, _) => product,
            (true, PushProtocol::Xenta) => "2.4G Wireless Mouse",
            (true, _) => "Rapoo Wireless Mouse",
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
    *channels() = open;
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if let Some(protocol) = match_push_mouse(device) {
        probe(
            "PushMouse",
            Ok(match protocol {
                PushProtocol::Rapoo => "rapoo_07_passive",
                PushProtocol::RapooLegacy => "rapoo_bb_passive",
                PushProtocol::Xenta => "xenta_03_passive",
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(vid: u16, pid: u16, page: u16, usage: u16, input_len: u16) -> HidDevice {
        HidDevice {
            path: format!(r"\\?\hid#vid_{vid:04x}&pid_{pid:04x}&mi_01#1"),
            vid,
            pid,
            usage_page: page,
            usage,
            input_len,
            output_len: 0,
            feature_len: 0,
            product: String::new(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn collections_are_exact() {
        for (pid, len, expected) in [
            (0x1417, 19, Some(PushProtocol::Rapoo)),
            (0x1417, 13, Some(PushProtocol::Rapoo)),
            (0x1414, 16, Some(PushProtocol::Rapoo)),
            (0x1414, 13, None),
            (0x185A, 7, Some(PushProtocol::RapooLegacy)),
            (0x185A, 12, None),
            (0x1417, 7, None),
            // The keyboard keeps its own reader.
            (0x1907, 19, None),
            // Same collection, but no pushed battery frame is known for these.
            (0x1235, 19, None),
            (0x1244, 10, None),
            (0x184B, 7, None),
        ] {
            assert_eq!(
                match_push_mouse(&device(0x24AE, pid, 0xFF00, 2, len)),
                expected
            );
        }
        for &pid in RAPOO_LEGACY_PIDS {
            assert_eq!(
                match_push_mouse(&device(0x24AE, pid, 0xFF00, 2, 7)),
                Some(PushProtocol::RapooLegacy)
            );
        }
        for pid in [0x203E, 0x2112, 0x2120, 0x2125, 0x3006, 0xFA55, 0xFA93] {
            assert_eq!(match_push_mouse(&device(0x1D57, pid, 0x000A, 0, 5)), None);
        }
        for pid in [0xFA2A, 0xFA61] {
            assert_eq!(
                match_push_mouse(&device(0x1D57, pid, 0x000A, 0, 5)),
                Some(PushProtocol::Xenta)
            );
        }
        let mut xenta = device(0x1D57, 0xFA60, 0x000A, 0, 5);
        assert_eq!(match_push_mouse(&xenta), Some(PushProtocol::Xenta));
        xenta.product = "Wireless Keyboard".into();
        assert_eq!(match_push_mouse(&xenta), None);
        assert_eq!(
            match_push_mouse(&device(0x1E7D, 0x2E4E, 0x000A, 0, 5)),
            None
        );
    }

    #[test]
    fn rapoo_captures() {
        let vt3 = [
            0x07, 0x20, 0x03, 0x20, 0x03, 0x20, 0x03, 0x01, 0x19, 0x00, 0x04, 0x84, 0x00, 0x17,
            0x46, 0x00, 0x02, 0x03, 0xBC,
        ];
        assert_eq!(parse_rapoo_mouse(&vt3), Some((25, false)));
        assert_eq!(parse_rapoo_mouse(&vt3[..13]), Some((25, false)));
        let mut cable = vt3;
        cable[1] = 0x22;
        cable[7] = 2;
        assert_eq!(parse_rapoo_mouse(&cable), Some((25, true)));
        cable[8] = 1;
        assert_eq!(parse_rapoo_mouse(&cable), None);
        let vt9 = [
            0x07, 0x10, 0x03, 0x40, 0x06, 0x40, 0x06, 0x01, 0x64, 0x00, 0x03, 0x01, 0x00, 0x14,
            0x46, 0x01,
        ];
        assert_eq!(parse_rapoo_mouse(&vt9), Some((100, false)));
        for (at, value) in [(0, 0x08), (1, 0x13), (7, 0), (7, 3), (8, 0), (8, 101)] {
            let mut bad = vt9;
            bad[at] = value;
            assert_eq!(parse_rapoo_mouse(&bad), None);
        }

        let legacy = |state, level| [0xBB, 0xB0, 0x71, 0x84, 0x03, state, level];
        assert_eq!(parse_rapoo_legacy(&legacy(1, 0x41)), Some((65, false)));
        assert_eq!(parse_rapoo_legacy(&legacy(2, 0x5F)), Some((95, true)));
        // VT9 Pro, VT9 Pro 4K, VT1 Pro Max on the shared receiver, and MT760.
        for (frame, level) in [
            ([0xBB, 0xB0, 0x51, 0x20, 0x03, 0x01, 0x62], 98),
            ([0xBB, 0xB0, 0x51, 0x20, 0x03, 0x01, 0x26], 38),
            ([0xBB, 0xB0, 0x71, 0x60, 0x09, 0x01, 0x09], 9),
            ([0xBB, 0xB0, 0x01, 0x40, 0x06, 0x01, 0x55], 85),
        ] {
            assert_eq!(parse_rapoo_legacy(&frame), Some((level, false)));
        }
        assert_eq!(parse_rapoo_legacy(&legacy(2, 0x7F)), None);
        assert_eq!(parse_rapoo_legacy(&legacy(0, 0x41)), None);
        assert_eq!(
            parse_rapoo_legacy(&[0xBC, 0xB0, 0x71, 0x84, 0x03, 1, 0x41]),
            None
        );
    }

    #[test]
    fn xenta_captures() {
        assert_eq!(
            parse_xenta(&[0x03, 0x73, 0x41, 0x01, 0x64]),
            Some((100, false))
        );
        assert_eq!(
            parse_xenta(&[0x03, 0x55, 0x40, 0x01, 0x31]),
            Some((49, false))
        );
        assert_eq!(
            parse_xenta(&[0x03, 0x55, 0x40, 0x03, 0x05]),
            Some((5, true))
        );
        assert_eq!(
            parse_xenta(&[0x03, 0x2A, 0x40, 0x03, 0x5C]),
            Some((92, true))
        );
        // Discharging, charging and full on a model that counts in tenths.
        for (state, level, expected) in [
            (1, 0x08, (80, false)),
            (3, 0x0A, (100, true)),
            (2, 0x0A, (100, false)),
        ] {
            assert_eq!(
                parse_xenta(&[0x03, 0x10, 0x40, state, level]),
                Some(expected)
            );
        }
        for bad in [
            // Not a battery event, unknown state, tenths or percent, constant model, short.
            &[0x03, 0xE5, 0x01, 0x00, 0x00][..],
            &[0x03, 0x00, 0x40, 0xF1, 0x0A],
            &[0x03, 0x2A, 0x40, 0x01, 0x08],
            &[0x03, 0x0E, 0x40, 0x01, 0x64],
            &[0x03, 0x55, 0x40, 0x01],
            &[0x03, 0x55, 0x40, 0x01, 0x65],
        ] {
            assert_eq!(parse_xenta(bad), None);
        }
    }

    #[test]
    fn xenta_needs_two_equal_frames() {
        let mut decoder = Decoder::default();
        let full = [0x03, 0x55, 0x40, 0x01, 0x64];
        let real = [0x03, 0x55, 0x40, 0x01, 0x4F];
        assert!(!decoder.push(PushProtocol::Xenta, &full));
        assert!(!decoder.push(PushProtocol::Xenta, &real));
        assert_eq!(decoder.level, None);
        assert!(!decoder.push(PushProtocol::Xenta, &[0x03, 0xE5, 0x01, 0x00, 0x00]));
        assert!(decoder.push(PushProtocol::Xenta, &real));
        assert_eq!(decoder.level, Some((79, false)));
    }
}
