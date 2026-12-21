//! Logitech G435 LIGHTSPEED Holtek dongle (`046D:0ADF`) battery reader.
//!
//! Uses the read-only 8-step CRC-16/XMODEM framed `"PA"` sequence on `0xFF00:0x0001` (65 B
//! unnumbered reports), enforces mandatory Step 8 session close (`85 02`) via RAII drop guard,
//! and applies 60 s online / 15 min offline sleep-protection rate limiting.
//! Deferred Realtek (`046D:0ACB`) and Jieli (`4C4A:4155`) variants are strictly excluded.

use crate::wireless_battery::vendors::*;

pub const LOGITECH_G435_HOLTEK_PID: u16 = 0x0ADF;

const G435_ONLINE_POLL_INTERVAL: Duration = Duration::from_secs(60);
const G435_OFFLINE_BACKOFF: Duration = Duration::from_mins(15);

const G435_STEP1_OPEN: &[u8] = &[0x01];
const G435_STEP2_START: &[u8] = &[0x01];
const G435_STEP3_SESSION_INIT: &[u8] = &[
    0x50, 0x41, 0x06, 0x01, 0x0D, 0x00, 0x25, 0x34, 0x12, 0x5A, 0x5A, 0x01, 0x00, 0x00, 0x00, 0xF0,
    0x00, 0x00, 0x00,
];
const G435_STEP4_GET_MODE: &[u8] = &[0x50, 0x41, 0x0E, 0x02, 0x01, 0xE0];
const G435_STEP5_SET_MODE: &[u8] = &[0x50, 0x41, 0x0E, 0x03, 0x02, 0xE1, 0x01];
const G435_STEP6_GET_MODE: &[u8] = &[0x50, 0x41, 0x0E, 0x04, 0x01, 0xE0];
const G435_STEP7_GET_BATTERY: &[u8] = &[0x50, 0x41, 0x06, 0x05, 0x01, 0x00, 0x31];
const G435_STEP8_CLOSE: &[u8] = &[0x02];

pub fn g435_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    if d.vid != LOGITECH_VID || d.pid != LOGITECH_G435_HOLTEK_PID {
        return Err("pid");
    }
    if d.usage_page != 0xFF00 || d.usage != 0x0001 {
        return Err("usage_page_or_usage");
    }
    if d.input_len != 65 || d.output_len != 65 {
        return Err("report_length");
    }
    Ok("g435_holtek+65")
}

/// CRC-16/XMODEM (`poly = 0x1021`, `init = 0x0000`, non-reflected, `xorout = 0x0000`).
pub fn crc16_xmodem(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            if (crc & 0x8000) != 0 {
                crc = (crc << 1) ^ 0x1021;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

/// Builds a 65-byte unnumbered write frame (`0x00` + 64-byte CRC-16/XMODEM framed command).
pub fn build_g435_frame(cmd: u8, body: &[u8]) -> [u8; 65] {
    let mut payload = [0u8; 64];
    let n = body.len().min(60);
    payload[0] = cmd;
    payload[1] = n as u8;
    payload[4..4 + n].copy_from_slice(&body[..n]);
    let crc = crc16_xmodem(&payload);
    payload[2] = (crc & 0xFF) as u8;
    payload[3] = (crc >> 8) as u8;

    let mut framed = [0u8; 65];
    framed[1..].copy_from_slice(&payload);
    framed
}

/// Scans every 8-byte sliding window of a Step 7 reply for `[00, 07, 00, 06, _, 00, mv_lo, mv_hi]`
/// and validates `2500..=4500 mV`.
pub fn parse_g435_voltage_mv(raw: &[u8]) -> Option<u16> {
    for w in raw.windows(8) {
        if w[0] == 0x00 && w[1] == 0x07 && w[2] == 0x00 && w[3] == 0x06 && w[5] == 0x00 {
            let mv = u16::from_le_bytes([w[6], w[7]]);
            if (2500..=4500).contains(&mv) {
                return Some(mv);
            }
        }
    }
    None
}

/// 16-point piecewise-linear discharge curve with half-up rounding for Logitech G435 Holtek.
pub fn g435_percent_from_mv(mv: u16) -> u8 {
    const CURVE: [(u32, u32); 16] = [
        (3400, 0),
        (3500, 5),
        (3550, 10),
        (3600, 15),
        (3650, 25),
        (3700, 35),
        (3750, 45),
        (3800, 55),
        (3850, 62),
        (3900, 70),
        (3950, 75),
        (4000, 80),
        (4050, 85),
        (4100, 90),
        (4150, 95),
        (4200, 100),
    ];
    let v = u32::from(mv);
    if v <= CURVE[0].0 {
        return 0;
    }
    for pair in CURVE.windows(2) {
        let ((v0, p0), (v1, p1)) = (pair[0], pair[1]);
        if v <= v1 {
            let span = v1 - v0;
            let pct = p0 + ((p1 - p0) * (v - v0) + span / 2) / span;
            return pct.min(100) as u8;
        }
    }
    100
}

#[derive(Clone, Debug)]
pub struct G435PollGate {
    pub next_poll_at: Instant,
    pub cached_level: Option<u8>,
}

impl G435PollGate {
    pub fn new(now: Instant) -> Self {
        Self {
            next_poll_at: now,
            cached_level: None,
        }
    }

    pub fn is_due(&self, now: Instant) -> bool {
        now >= self.next_poll_at
    }

    pub fn record_online(&mut self, now: Instant, level: u8) {
        self.cached_level = Some(level);
        self.next_poll_at = now + G435_ONLINE_POLL_INTERVAL;
    }

    pub fn record_offline(&mut self, now: Instant) {
        self.cached_level = None;
        self.next_poll_at = now + G435_OFFLINE_BACKOFF;
    }
}

static G435_POLL_GATES: OnceLock<Mutex<HashMap<String, G435PollGate>>> = OnceLock::new();

pub fn clear_g435_state() {
    if let Some(lock) = G435_POLL_GATES.get() {
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
}

struct G435SessionCloseGuard<'a> {
    session: &'a HidSession,
    opened: bool,
}

impl Drop for G435SessionCloseGuard<'_> {
    fn drop(&mut self) {
        if self.opened {
            let close_frame = build_g435_frame(0x85, G435_STEP8_CLOSE);
            let _ = self.session.write_report(&close_frame, 50);
            let mut scratch = [0u8; 65];
            let _ = self.session.read_report(&mut scratch, 50);
        }
    }
}

fn g435_flush(session: &HidSession) {
    let mut scratch = [0u8; 65];
    for _ in 0..8 {
        if session.read_report(&mut scratch, 1).is_none() {
            break;
        }
    }
}

fn g435_send_and_drain(
    session: &HidSession,
    cmd: u8,
    body: &[u8],
    wait_ms: u32,
    budget: &Budget,
    cancel: &AtomicBool,
) -> bool {
    if budget.expired(cancel) || budget.remaining_ms() < 40 {
        return false;
    }
    g435_flush(session);
    let frame = build_g435_frame(cmd, body);
    let write_ms = budget.remaining_ms().min(80);
    if !session.write_report(&frame, write_ms) {
        return false;
    }
    let slice = budget.remaining_ms().min(wait_ms);
    if slice >= 20 {
        let mut resp = [0u8; 65];
        let _ = session.read_report(&mut resp, slice);
    }
    true
}

pub(crate) fn probe_g435(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    emit: &dyn Fn(WirelessReading),
) {
    let mut seen = HashSet::new();
    for d in devices.iter().filter(|d| g435_collection_match(d).is_ok()) {
        if budget.expired(cancel) {
            break;
        }
        let id = d.id("logitech");
        if seen.contains(&id) {
            continue;
        }
        let name = if d.product.trim().is_empty() {
            "Logitech G435 LIGHTSPEED".to_owned()
        } else {
            d.product.trim().to_owned()
        };

        let now = Instant::now();
        let gated = {
            let mut map = G435_POLL_GATES
                .get_or_init(|| Mutex::new(HashMap::new()))
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let gate = map
                .entry(id.clone())
                .or_insert_with(|| G435PollGate::new(now));
            let res = if gate.is_due(now) {
                None
            } else {
                Some(gate.cached_level)
            };
            drop(map);
            res
        };
        if let Some(cached) = gated {
            seen.insert(id.clone());
            if let Some(level) = cached {
                emit(reading_with_meta(
                    id,
                    name,
                    percent_01(i32::from(level)),
                    true,
                    false,
                    BatterySource::LogitechHidPlusPlus,
                    WirelessDeviceKind::Headphones,
                    None,
                ));
            }
            continue;
        }

        let Some(session) = HidSession::open(&d.path, false) else {
            continue;
        };
        let mut close_guard = G435SessionCloseGuard {
            session: &session,
            opened: false,
        };
        if !g435_send_and_drain(&session, 0x84, G435_STEP1_OPEN, 50, budget, cancel) {
            continue;
        }
        close_guard.opened = true;

        let steps_ok = g435_send_and_drain(&session, 0x85, G435_STEP2_START, 50, budget, cancel)
            && g435_send_and_drain(&session, 0x80, G435_STEP3_SESSION_INIT, 350, budget, cancel)
            && g435_send_and_drain(&session, 0x80, G435_STEP4_GET_MODE, 100, budget, cancel)
            && g435_send_and_drain(&session, 0x80, G435_STEP5_SET_MODE, 100, budget, cancel)
            && g435_send_and_drain(&session, 0x80, G435_STEP6_GET_MODE, 100, budget, cancel);

        let mut parsed_level = None;
        if steps_ok && !budget.expired(cancel) && budget.remaining_ms() >= 40 {
            g435_flush(&session);
            let req = build_g435_frame(0x80, G435_STEP7_GET_BATTERY);
            if session.write_report(&req, budget.remaining_ms().min(80)) {
                let mut resp = [0u8; 65];
                let wait_ms = budget.remaining_ms().min(250);
                if let Some(n) = read_until_valid(
                    &mut resp,
                    wait_ms,
                    12,
                    |buf, rem| session.read_report(buf, rem.min(80)),
                    |pkt| parse_g435_voltage_mv(pkt).is_some(),
                    cancel,
                ) && let Some(mv) = parse_g435_voltage_mv(&resp[..n])
                {
                    parsed_level = Some(g435_percent_from_mv(mv));
                }
            }
        }
        drop(close_guard);

        seen.insert(id.clone());
        let done_now = Instant::now();
        {
            let mut map = G435_POLL_GATES
                .get_or_init(|| Mutex::new(HashMap::new()))
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let gate = map
                .entry(id.clone())
                .or_insert_with(|| G435PollGate::new(done_now));
            if let Some(level) = parsed_level {
                gate.record_online(done_now, level);
            } else {
                gate.record_offline(done_now);
            }
            drop(map);
        }
        if let Some(level) = parsed_level {
            emit(reading_with_meta(
                id,
                name,
                percent_01(i32::from(level)),
                true,
                false,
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

    #[test]
    fn g435_holtek_collection_all_8_crc_frames_and_curve_vectors() {
        let mut d = HidDevice {
            path: r"\\?\hid#vid_046d&pid_0adf&mi_03#1".to_owned(),
            vid: LOGITECH_VID,
            pid: LOGITECH_G435_HOLTEK_PID,
            usage_page: 0xFF00,
            usage: 0x0001,
            input_len: 65,
            output_len: 65,
            feature_len: 0,
            product: String::new(),
            serial: String::new(),
            container: "G435".to_owned(),
            battery_caps: Vec::new(),
        };
        assert_eq!(g435_collection_match(&d), Ok("g435_holtek+65"));
        // Deferred Realtek (0ACB) must NEVER match.
        d.pid = 0x0ACB;
        assert_eq!(g435_collection_match(&d), Err("pid"));
        d.pid = LOGITECH_G435_HOLTEK_PID;
        d.input_len = 64;
        assert_eq!(g435_collection_match(&d), Err("report_length"));

        // Verify all 8 computed CRC-16/XMODEM write prefixes from Section 1.5.
        assert_eq!(
            &build_g435_frame(0x84, G435_STEP1_OPEN)[..6],
            &[0x00, 0x84, 0x01, 0xD1, 0x55, 0x01]
        );
        assert_eq!(
            &build_g435_frame(0x85, G435_STEP2_START)[..6],
            &[0x00, 0x85, 0x01, 0x83, 0x8B, 0x01]
        );
        assert_eq!(
            &build_g435_frame(0x80, G435_STEP3_SESSION_INIT)[..24],
            &[
                0x00, 0x80, 0x13, 0x43, 0xF6, 0x50, 0x41, 0x06, 0x01, 0x0D, 0x00, 0x25, 0x34, 0x12,
                0x5A, 0x5A, 0x01, 0x00, 0x00, 0x00, 0xF0, 0x00, 0x00, 0x00
            ]
        );
        assert_eq!(
            &build_g435_frame(0x80, G435_STEP4_GET_MODE)[..11],
            &[
                0x00, 0x80, 0x06, 0x12, 0xCD, 0x50, 0x41, 0x0E, 0x02, 0x01, 0xE0
            ]
        );
        assert_eq!(
            &build_g435_frame(0x80, G435_STEP5_SET_MODE)[..12],
            &[
                0x00, 0x80, 0x07, 0x10, 0x3A, 0x50, 0x41, 0x0E, 0x03, 0x02, 0xE1, 0x01
            ]
        );
        assert_eq!(
            &build_g435_frame(0x80, G435_STEP6_GET_MODE)[..11],
            &[
                0x00, 0x80, 0x06, 0x2F, 0xBD, 0x50, 0x41, 0x0E, 0x04, 0x01, 0xE0
            ]
        );
        assert_eq!(
            &build_g435_frame(0x80, G435_STEP7_GET_BATTERY)[..12],
            &[
                0x00, 0x80, 0x07, 0x30, 0x3C, 0x50, 0x41, 0x06, 0x05, 0x01, 0x00, 0x31
            ]
        );
        assert_eq!(
            &build_g435_frame(0x85, G435_STEP8_CLOSE)[..6],
            &[0x00, 0x85, 0x01, 0x73, 0x56, 0x02]
        );

        // Worked reply vectors: 3925 mV -> 73%, 3620 mV -> 19%, 3825 mV -> 59%.
        let mut rep = [0u8; 64];
        rep[..16].copy_from_slice(&[
            0x80, 0x0D, 0x00, 0x00, 0x50, 0x41, 0x06, 0x05, 0x00, 0x07, 0x00, 0x06, 0x00, 0x00,
            0x55, 0x0F,
        ]);
        let mv1 = parse_g435_voltage_mv(&rep).unwrap();
        assert_eq!(mv1, 3925);
        assert_eq!(g435_percent_from_mv(mv1), 73);

        rep[14] = 0x24;
        rep[15] = 0x0E;
        let mv2 = parse_g435_voltage_mv(&rep).unwrap();
        assert_eq!(mv2, 3620);
        assert_eq!(g435_percent_from_mv(mv2), 19);
        assert_eq!(g435_percent_from_mv(3825), 59);
        assert_eq!(g435_percent_from_mv(3400), 0);
        assert_eq!(g435_percent_from_mv(4200), 100);

        // Out-of-range voltage (0 mV or 5000 mV) rejected.
        rep[14] = 0x00;
        rep[15] = 0x00;
        assert_eq!(parse_g435_voltage_mv(&rep), None);

        // Sleep protection gate: 60 s online, 900 s offline.
        let t0 = Instant::now();
        let mut gate = G435PollGate::new(t0);
        assert!(gate.is_due(t0));
        gate.record_online(t0, 73);
        assert!(!gate.is_due(t0 + Duration::from_secs(59)));
        assert!(gate.is_due(t0 + Duration::from_secs(60)));
        gate.record_offline(t0 + Duration::from_secs(60));
        assert_eq!(gate.cached_level, None);
        assert!(!gate.is_due(t0 + Duration::from_secs(959)));
        assert!(gate.is_due(t0 + Duration::from_mins(16)));
    }
}
