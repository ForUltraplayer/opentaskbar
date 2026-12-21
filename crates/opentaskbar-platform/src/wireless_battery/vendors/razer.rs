#![allow(clippy::undocumented_unsafe_blocks)]
use crate::wireless_battery::vendors::*;

pub const RAZER_VID: u16 = 0x1532;
pub const RAZER_PAYLOAD_LEN: usize = 90;
pub const RAZER_BUFFER_LEN: usize = 91;
pub const RAZER_STATUS_NEW: u8 = 0x00;
pub const RAZER_STATUS_BUSY: u8 = 0x01;
pub const RAZER_STATUS_SUCCESS: u8 = 0x02;
pub const RAZER_STATUS_FAILURE: u8 = 0x03;
pub const RAZER_STATUS_TIMEOUT: u8 = 0x04;
pub const RAZER_STATUS_UNSUPPORTED: u8 = 0x05;
pub const RAZER_COMMAND_CLASS_DEVICE: u8 = 0x00;
pub const RAZER_COMMAND_CLASS_POWER: u8 = 0x07;
pub const RAZER_CMD_BATTERY: u8 = 0x80;
pub const RAZER_CMD_CHARGING: u8 = 0x84;
pub const RAZER_CMD_HYPERSPEED_SLOTS: u8 = 0xBF;
pub const RAZER_HYPERSPEED_DATA_SIZE: u8 = 0x31;
pub const RAZER_HYPERSPEED_ARG0: u8 = 0x10;
pub const RAZER_HYPERSPEED_DONGLE_PIDS: &[u16] = &[0x00A4, 0x00B3];

/// Maximum attempts per Razer feature query to ride out Busy (0x01) responses and
/// interleaved Synapse/Chroma lighting frames.
const RAZER_MAX_ATTEMPTS: usize = 10;

/// Listed Razer wireless mouse, dock, and USB-cabled wireless mouse PIDs (headsets and
/// deferred PIDs excluded).
pub const RAZER_MOUSE_PIDS: &[u16] = &[
    // Wireless mice & docks
    0x001F, 0x0025, 0x0032, 0x003F, 0x0045, 0x005A, 0x0062, 0x006F, 0x0072, 0x0077, 0x007B, 0x007D,
    0x0083, 0x0086, 0x0088, 0x0090, 0x0094, 0x009A, 0x009C, 0x009F, 0x00A4, 0x00A6, 0x00A8, 0x00AA,
    0x00AB, 0x00B0, 0x00B3, 0x00B4, 0x00B7, 0x00B8, 0x00B9, 0x00BE, 0x00BF, 0x00C1, 0x00C3, 0x00C5,
    0x00C7, 0x00C8, 0x00CD, 0x00DA, 0x00DF, 0x00E0, 0x00E3, 0x00E5, 0x00E6,
    // USB-cabled wireless mice & 2026 mice
    0x0024, 0x003E, 0x0044, 0x0059, 0x0070, 0x0073, 0x007A, 0x007C, 0x0080, 0x008F, 0x009E, 0x00A5,
    0x00A7, 0x00AF, 0x00B6, 0x00C0, 0x00C2, 0x00C4, 0x00CC, 0x00D0, 0x00D3, 0x00D6, 0x00DE, 0x00E2,
    0x00E7, 0x00E8, 0x00EA, 0x00EB,
];

/// Listed Razer wireless keyboard receiver PIDs requiring TID 0x9F (0x0277 deferred).
pub const RAZER_KEYBOARD_RECEIVER_PIDS: &[u16] = &[
    0x025C, 0x0271, 0x027B, 0x0290, 0x0296, 0x02BA, 0x02C2, 0x02C9, 0x02CD, 0x02D2, 0x02D5,
];

/// Listed Razer USB-cabled wireless keyboard PIDs (TID 0x1F).
pub const RAZER_KEYBOARD_CABLE_PIDS: &[u16] = &[
    0x0258, 0x025A, 0x0292, 0x0298, 0x02B9, 0x02C4, 0x02CC, 0x02D4, 0x02D7,
];

pub fn is_razer_headset_pid(pid: u16) -> bool {
    (0x0500..=0x05FF).contains(&pid) || (0x0A49..=0x0A55).contains(&pid)
}

pub fn is_razer_keyboard_pid(pid: u16) -> bool {
    RAZER_KEYBOARD_RECEIVER_PIDS.contains(&pid) || RAZER_KEYBOARD_CABLE_PIDS.contains(&pid)
}

pub fn is_razer_supported_pid(pid: u16) -> bool {
    !is_razer_headset_pid(pid)
        && pid != 0x0277
        && (RAZER_MOUSE_PIDS.contains(&pid) || is_razer_keyboard_pid(pid))
}

/// Ordered candidate transaction IDs for a listed Razer PID (Bug R1 + wire addendum:
/// adds 0x9F and 0x08; 1532:025A BlackWidow V3 Pro cable uses 0x3F).
pub fn razer_candidate_tids(pid: u16) -> &'static [u8] {
    match pid {
        // BlackWidow V3 Pro USB cable uses TID 0x3F (wire addendum §3.2).
        0x025A => &[0x3F],
        // Razer Joro supports 0x9F / 0x1F.
        0x02CD => &[0x9F, 0x1F],
        // Wireless keyboard receivers use TID 0x9F.
        0x025C | 0x0271 | 0x027B | 0x0290 | 0x0296 | 0x02BA | 0x02C2 | 0x02C9 | 0x02D2 | 0x02D5 => {
            &[0x9F]
        }
        // Legacy wireless / dock mice using TID 0xFF.
        0x001F | 0x0024 | 0x0025 | 0x0032 | 0x003E | 0x003F | 0x0044 | 0x0045 | 0x007A | 0x007B
        | 0x0083 => &[0xFF, 0x1F],
        // Lancehead / Mamba / DeathAdder V2 Pro mice using TID 0x3F.
        0x0059 | 0x005A | 0x0072 | 0x0073 | 0x007C | 0x007D => &[0x3F, 0x1F],
        // Modern HyperSpeed mice, docks, and USB-cabled wireless keyboards.
        _ => &[0x1F, 0x3F, 0xFF, 0x9F, 0x08],
    }
}

/// Preferred USB interface number for Razer wireless keyboards (wire addendum §3.2).
pub fn razer_preferred_interface(pid: u16) -> Option<u8> {
    match pid {
        0x0290 | 0x0296 | 0x02D5 | 0x02C9 | 0x02C2 | 0x02D2 => Some(2),
        0x0292 | 0x0298 | 0x02D7 | 0x0271 | 0x0258 | 0x02BA | 0x02B9 | 0x02CC | 0x02C4 | 0x02CD
        | 0x02D4 => Some(3),
        _ => None,
    }
}

/// Sort rank for Razer collections: preferred keyboard interface first, then
/// `UsagePage in {0x0001, 0xFF00}` before other pages.
pub fn razer_collection_rank(device: &HidDevice) -> (u8, u8) {
    let iface_rank = match (
        razer_preferred_interface(device.pid),
        hid_interface_index(&device.path),
    ) {
        (Some(pref), Some(actual)) if pref == actual => 0,
        (Some(_), Some(_)) => 1,
        _ => 0,
    };
    let page_rank = u8::from(!matches!(device.usage_page, 0x0001 | 0xFF00));
    (iface_rank, page_rank)
}

pub fn razer_xor_crc(payload: &[u8]) -> u8 {
    let payload = razer_normalize(payload);
    if payload.len() < RAZER_PAYLOAD_LEN {
        return 0;
    }
    let mut crc = 0u8;
    for &byte in &payload[2..=87] {
        crc ^= byte;
    }
    crc
}

/// Strips the leading Windows report-ID byte (`0x00`) unconditionally whenever a 91-byte
/// (or larger) report starts with `0x00`, so `status = 0x04` (Timeout/Offline) and `0x05`
/// (Unsupported) stay byte-aligned (Bug R3).
pub fn razer_normalize(raw: &[u8]) -> &[u8] {
    if raw.len() >= RAZER_BUFFER_LEN && raw[0] == 0x00 {
        &raw[1..RAZER_BUFFER_LEN]
    } else if raw.len() >= RAZER_PAYLOAD_LEN {
        &raw[..RAZER_PAYLOAD_LEN]
    } else {
        raw
    }
}

pub fn razer_build_command(command: u8, transaction_id: u8, include_report_id: bool) -> Vec<u8> {
    let mut payload = vec![0u8; RAZER_PAYLOAD_LEN];
    payload[0] = RAZER_STATUS_NEW;
    payload[1] = transaction_id;
    payload[5] = 0x02;
    payload[6] = RAZER_COMMAND_CLASS_POWER;
    payload[7] = command;
    payload[88] = razer_xor_crc(&payload);
    if !include_report_id {
        return payload;
    }
    let mut framed = vec![0u8; RAZER_BUFFER_LEN];
    framed[1..].copy_from_slice(&payload);
    framed
}

/// Builds the HyperSpeed multi-device slot list query (`0x00/0xBF`, `size=0x31`, `arg0=0x10`,
/// `tid=0x1F`, CRC `0x9E`) for Mouse Dock Pro (`00A4`) and HyperPolling Dongle (`00B3`) (Bug R4).
pub fn razer_build_hyperspeed_slots_request(include_report_id: bool) -> Vec<u8> {
    let mut payload = vec![0u8; RAZER_PAYLOAD_LEN];
    payload[0] = RAZER_STATUS_NEW;
    payload[1] = 0x1F;
    payload[5] = RAZER_HYPERSPEED_DATA_SIZE;
    payload[6] = RAZER_COMMAND_CLASS_DEVICE;
    payload[7] = RAZER_CMD_HYPERSPEED_SLOTS;
    payload[8] = RAZER_HYPERSPEED_ARG0;
    payload[88] = razer_xor_crc(&payload);
    if !include_report_id {
        return payload;
    }
    let mut framed = vec![0u8; RAZER_BUFFER_LEN];
    framed[1..].copy_from_slice(&payload);
    framed
}

/// One paired peripheral slot reported by a Razer HyperSpeed multi-device dongle (`0x00/0xBF`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RazerHyperspeedSlot {
    pub pid: u16,
    pub tid: u8,
    pub active: bool,
    pub kind: WirelessDeviceKind,
}

/// Parses a validated 90/91-byte HyperSpeed `0x00/0xBF` slot list reply (wire addendum §3.2):
/// Slot 0 = mouse (`TID 0x1F`), Slot 1 = keyboard (`TID 0x9F`). Rejects malformed counts,
/// flags `> 1`, sentinel PIDs (`0x0000`/`0xFFFF`), or duplicate slot PIDs.
pub fn razer_parse_hyperspeed_slots(raw: &[u8]) -> Option<[RazerHyperspeedSlot; 2]> {
    let p = razer_normalize(raw);
    if p.len() < RAZER_PAYLOAD_LEN
        || p[0] != RAZER_STATUS_SUCCESS
        || p[1] != 0x1F
        || p[2..5] != [0, 0, 0]
        || p[5] != RAZER_HYPERSPEED_DATA_SIZE
        || p[6] != RAZER_COMMAND_CLASS_DEVICE
        || p[7] != RAZER_CMD_HYPERSPEED_SLOTS
        || p[88] != razer_xor_crc(p)
    {
        return None;
    }
    let args = &p[8..88];
    if args[0] != 2 || args[1] > 1 || args[4] > 1 {
        return None;
    }
    let mouse_pid = u16::from_be_bytes([args[2], args[3]]);
    let keyboard_pid = u16::from_be_bytes([args[5], args[6]]);
    if matches!(mouse_pid, 0x0000 | 0xFFFF)
        || matches!(keyboard_pid, 0x0000 | 0xFFFF)
        || mouse_pid == keyboard_pid
    {
        return None;
    }
    Some([
        RazerHyperspeedSlot {
            pid: mouse_pid,
            tid: 0x1F,
            active: args[1] == 1,
            kind: WirelessDeviceKind::Mouse,
        },
        RazerHyperspeedSlot {
            pid: keyboard_pid,
            tid: 0x9F,
            active: args[4] == 1,
            kind: WirelessDeviceKind::Keyboard,
        },
    ])
}

/// Classification of one 90/91-byte Razer feature reply against an expected request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RazerReplyOutcome {
    /// Validated `Status::Success (0x02)` reply carrying `payload[9]`.
    Ok(u8),
    /// Device is busy (`0x01`) — retry the query.
    Busy,
    /// Wireless peripheral timed out / asleep (`0x04`) — stop retrying.
    Offline,
    /// Command unsupported (`0x05`) or failed (`0x03`) — stop retrying this TID.
    Unsupported,
    /// Unrelated packet (e.g. interleaved Synapse/Chroma frame) or corrupt CRC — retry.
    Foreign,
}

pub fn razer_classify_reply(
    raw: &[u8],
    expected_tid: u8,
    expected_class: u8,
    expected_command: u8,
) -> RazerReplyOutcome {
    let payload = razer_normalize(raw);
    if payload.len() < RAZER_PAYLOAD_LEN {
        return RazerReplyOutcome::Foreign;
    }
    if payload[88] != razer_xor_crc(payload) {
        return RazerReplyOutcome::Foreign;
    }
    if payload[1] != expected_tid || payload[6] != expected_class || payload[7] != expected_command
    {
        return RazerReplyOutcome::Foreign;
    }
    match payload[0] {
        RAZER_STATUS_SUCCESS => RazerReplyOutcome::Ok(payload[9]),
        RAZER_STATUS_BUSY => RazerReplyOutcome::Busy,
        RAZER_STATUS_TIMEOUT => RazerReplyOutcome::Offline,
        RAZER_STATUS_FAILURE | RAZER_STATUS_UNSUPPORTED => RazerReplyOutcome::Unsupported,
        _ => RazerReplyOutcome::Foreign,
    }
}

pub fn razer_parse_reply(raw: &[u8], expected_command: u8) -> Option<u8> {
    let payload = razer_normalize(raw);
    if payload.len() < RAZER_PAYLOAD_LEN
        || payload[0] != RAZER_STATUS_SUCCESS
        || payload[6] != RAZER_COMMAND_CLASS_POWER
        || payload[7] != expected_command
        || payload[88] != razer_xor_crc(payload)
    {
        return None;
    }
    Some(payload[9])
}

pub fn razer_reply_tx_id(raw: &[u8]) -> Option<u8> {
    let payload = razer_normalize(raw);
    (payload.len() >= RAZER_PAYLOAD_LEN).then_some(payload[1])
}

pub fn razer_level_percent(raw: u8) -> u8 {
    ((u16::from(raw) * 100 + 127) / 255) as u8
}

pub fn razer_level_01(raw: u8) -> f32 {
    percent_01(i32::from(razer_level_percent(raw)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RazerQueryResult {
    Value(u8),
    Offline,
    NoResponse,
}

pub(crate) trait RazerFeatureIo {
    fn set_feature(&self, buffer: &[u8]) -> bool;
    fn get_feature(&self, buffer: &mut [u8]) -> bool;
    fn wait_ms(&self, ms: u32);
}

impl RazerFeatureIo for HidSession {
    fn set_feature(&self, buffer: &[u8]) -> bool {
        HidSession::set_feature(self, buffer)
    }

    fn get_feature(&self, buffer: &mut [u8]) -> bool {
        HidSession::get_feature(self, buffer)
    }

    fn wait_ms(&self, ms: u32) {
        unsafe { Sleep(ms) };
    }
}

/// Correlated Razer feature exchange with up to 10 retries on `Busy (0x01)` and interleaved
/// Synapse/Chroma foreign packets (Bug R2), stopping immediately on `Timeout/Offline (0x04)`
/// or `Unsupported/Failure (0x03/0x05)`.
pub(crate) fn razer_query_with_io<IO: RazerFeatureIo>(
    io: &IO,
    command: u8,
    transaction_id: u8,
    buffer_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
) -> RazerQueryResult {
    let mut request = razer_build_command(command, transaction_id, buffer_len >= RAZER_BUFFER_LEN);
    request.resize(buffer_len, 0);
    let mut response = vec![0u8; buffer_len];

    for attempt in 0..RAZER_MAX_ATTEMPTS {
        if budget.expired(cancel) {
            return RazerQueryResult::NoResponse;
        }
        if !io.set_feature(&request) {
            return RazerQueryResult::NoResponse;
        }
        io.wait_ms(15);
        if budget.expired(cancel) {
            return RazerQueryResult::NoResponse;
        }
        response.fill(0);
        if !io.get_feature(&mut response) {
            return RazerQueryResult::NoResponse;
        }
        match razer_classify_reply(
            &response,
            transaction_id,
            RAZER_COMMAND_CLASS_POWER,
            command,
        ) {
            RazerReplyOutcome::Ok(value) => return RazerQueryResult::Value(value),
            RazerReplyOutcome::Offline => return RazerQueryResult::Offline,
            RazerReplyOutcome::Unsupported => return RazerQueryResult::NoResponse,
            RazerReplyOutcome::Busy | RazerReplyOutcome::Foreign => {
                if attempt + 1 < RAZER_MAX_ATTEMPTS {
                    io.wait_ms(15);
                }
            }
        }
    }
    RazerQueryResult::NoResponse
}

/// One correlated Razer feature exchange: the reply must carry the request's transaction id,
/// the power command class, the requested command, success status and a valid CRC.
pub fn razer_query(
    session: &HidSession,
    command: u8,
    transaction_id: u8,
    buffer_len: usize,
) -> Option<u8> {
    let budget = Budget::new(400);
    let cancel = AtomicBool::new(false);
    match razer_query_with_io(
        session,
        command,
        transaction_id,
        buffer_len,
        &budget,
        &cancel,
    ) {
        RazerQueryResult::Value(v) => Some(v),
        RazerQueryResult::Offline | RazerQueryResult::NoResponse => None,
    }
}

/// Queries the HyperSpeed multi-device slot list (`0x00/0xBF`) with Busy/Foreign retries.
pub(crate) fn razer_query_hyperspeed_slots_with_io<IO: RazerFeatureIo>(
    io: &IO,
    buffer_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<[RazerHyperspeedSlot; 2]> {
    let mut request = razer_build_hyperspeed_slots_request(buffer_len >= RAZER_BUFFER_LEN);
    request.resize(buffer_len, 0);
    let mut response = vec![0u8; buffer_len];

    for attempt in 0..RAZER_MAX_ATTEMPTS {
        if budget.expired(cancel) || !io.set_feature(&request) {
            return None;
        }
        io.wait_ms(15);
        if budget.expired(cancel) {
            return None;
        }
        response.fill(0);
        if !io.get_feature(&mut response) {
            return None;
        }
        match razer_classify_reply(
            &response,
            0x1F,
            RAZER_COMMAND_CLASS_DEVICE,
            RAZER_CMD_HYPERSPEED_SLOTS,
        ) {
            RazerReplyOutcome::Ok(_) => return razer_parse_hyperspeed_slots(&response),
            RazerReplyOutcome::Offline | RazerReplyOutcome::Unsupported => return None,
            RazerReplyOutcome::Busy | RazerReplyOutcome::Foreign => {
                if attempt + 1 < RAZER_MAX_ATTEMPTS {
                    io.wait_ms(15);
                }
            }
        }
    }
    None
}

pub(crate) fn probe_razer_device_with_io<IO: RazerFeatureIo>(
    device: &HidDevice,
    io: &IO,
    buffer_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<Vec<WirelessReading>> {
    let base_id = device.id("razer");

    // HyperSpeed multi-device dongles (00A4 Mouse Dock Pro, 00B3 HyperPolling Dongle):
    // enumerate mouse (TID 0x1F) + keyboard (TID 0x9F) slots via 0x00/0xBF (Bug R4).
    if RAZER_HYPERSPEED_DONGLE_PIDS.contains(&device.pid)
        && let Some(slots) = razer_query_hyperspeed_slots_with_io(io, buffer_len, budget, cancel)
    {
        let mut slot_readings = Vec::new();
        for (idx, slot) in slots.into_iter().enumerate() {
            if !slot.active || budget.expired(cancel) {
                continue;
            }
            let raw_level = match razer_query_with_io(
                io,
                RAZER_CMD_BATTERY,
                slot.tid,
                buffer_len,
                budget,
                cancel,
            ) {
                RazerQueryResult::Value(value) => value,
                RazerQueryResult::Offline | RazerQueryResult::NoResponse => continue,
            };
            let charging = matches!(
                razer_query_with_io(
                    io,
                    RAZER_CMD_CHARGING,
                    slot.tid,
                    buffer_len,
                    budget,
                    cancel,
                ),
                RazerQueryResult::Value(value) if value != 0
            );
            let default_label = match slot.kind {
                WirelessDeviceKind::Keyboard => "Razer HyperSpeed Keyboard",
                _ => "Razer HyperSpeed Mouse",
            };
            let slot_id = format!("{base_id}:S{idx}:{:04X}", slot.pid);
            slot_readings.push(reading_with_meta(
                slot_id,
                default_label.to_owned(),
                razer_level_01(raw_level),
                true,
                charging,
                BatterySource::RazerHid,
                slot.kind,
                None,
            ));
        }
        return Some(slot_readings);
    }

    // Standard single-device probe using the PID's known transaction ID(s) first.
    for &transaction_id in razer_candidate_tids(device.pid) {
        if budget.expired(cancel) {
            break;
        }
        let raw_level = match razer_query_with_io(
            io,
            RAZER_CMD_BATTERY,
            transaction_id,
            buffer_len,
            budget,
            cancel,
        ) {
            RazerQueryResult::Value(value) => value,
            RazerQueryResult::Offline => return None,
            RazerQueryResult::NoResponse => continue,
        };
        let charging = matches!(
            razer_query_with_io(
                io,
                RAZER_CMD_CHARGING,
                transaction_id,
                buffer_len,
                budget,
                cancel,
            ),
            RazerQueryResult::Value(value) if value != 0
        );
        let name = if device.product.trim().is_empty() {
            "Razer Wireless".to_owned()
        } else {
            device.product.trim().to_owned()
        };
        let kind = crate::wireless_vendors_ext::classify_wireless_device_kind(
            device.vid,
            device.pid,
            &name,
            BatterySource::RazerHid,
            &base_id,
        );
        return Some(vec![reading_with_meta(
            base_id,
            name,
            razer_level_01(raw_level),
            true,
            charging,
            BatterySource::RazerHid,
            kind,
            None,
        )]);
    }
    None
}

pub fn probe_razer(devices: &[HidDevice], cancel: &AtomicBool) -> Vec<WirelessReading> {
    let budget = Budget::new(900);
    probe_razer_with_budget(devices, &budget, cancel)
}

pub(crate) fn probe_razer_with_budget(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
) -> Vec<WirelessReading> {
    let mut result = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut candidates: Vec<&HidDevice> = devices
        .iter()
        .filter(|d| {
            d.vid == RAZER_VID
                && is_razer_supported_pid(d.pid)
                && !is_razer_audio_pid(d.pid)
                && d.feature_len >= 90
        })
        .collect();
    candidates.sort_by_key(|d| razer_collection_rank(d));

    for device in candidates {
        if budget.expired(cancel) {
            break;
        }
        let id = device.id("razer");
        if seen.contains(&id) {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, true) else {
            continue;
        };
        let buffer_len = (device.feature_len as usize).max(RAZER_BUFFER_LEN);
        if let Some(readings) =
            probe_razer_device_with_io(device, &session, buffer_len, budget, cancel)
        {
            seen.insert(id);
            result.extend(readings);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    struct MockRazerIo {
        replies: RefCell<VecDeque<Vec<u8>>>,
        sets: RefCell<usize>,
    }

    impl MockRazerIo {
        fn new(replies: Vec<Vec<u8>>) -> Self {
            Self {
                replies: RefCell::new(replies.into()),
                sets: RefCell::new(0),
            }
        }
    }

    impl RazerFeatureIo for MockRazerIo {
        fn set_feature(&self, _buffer: &[u8]) -> bool {
            *self.sets.borrow_mut() += 1;
            true
        }

        fn get_feature(&self, buffer: &mut [u8]) -> bool {
            let Some(reply) = self.replies.borrow_mut().pop_front() else {
                return false;
            };
            let n = reply.len().min(buffer.len());
            buffer[..n].copy_from_slice(&reply[..n]);
            true
        }

        fn wait_ms(&self, _ms: u32) {}
    }

    fn framed_reply(status: u8, tid: u8, cls: u8, cmd: u8, arg1: u8) -> Vec<u8> {
        let mut p = vec![0u8; RAZER_PAYLOAD_LEN];
        p[0] = status;
        p[1] = tid;
        p[5] = 0x02;
        p[6] = cls;
        p[7] = cmd;
        p[9] = arg1;
        p[88] = razer_xor_crc(&p);
        let mut f = vec![0u8; RAZER_BUFFER_LEN];
        f[1..].copy_from_slice(&p);
        f
    }

    #[test]
    fn razer_spec_vectors_keyboard_tid_9f_and_checksums() {
        // Keyboard battery query (tid=0x9F, sz=0x02, cls=0x07, cmd=0x80): XOR = 0x85.
        let batt_req = razer_build_command(RAZER_CMD_BATTERY, 0x9F, false);
        assert_eq!(batt_req[1], 0x9F);
        assert_eq!(batt_req[5], 0x02);
        assert_eq!(batt_req[6], 0x07);
        assert_eq!(batt_req[7], 0x80);
        assert_eq!(batt_req[88], 0x85);

        // Keyboard charging query (tid=0x9F, sz=0x02, cls=0x07, cmd=0x84): XOR = 0x81.
        let chg_req = razer_build_command(RAZER_CMD_CHARGING, 0x9F, false);
        assert_eq!(chg_req[88], 0x81);

        // Valid battery reply (0xC0 = 192): XOR = 0x45 -> (192*100+127)/255 = 75%.
        let reply = framed_reply(RAZER_STATUS_SUCCESS, 0x9F, 0x07, 0x80, 0xC0);
        assert_eq!(reply[89], 0x45);
        assert_eq!(
            razer_classify_reply(&reply, 0x9F, 0x07, 0x80),
            RazerReplyOutcome::Ok(0xC0)
        );
        assert_eq!(razer_level_percent(0xC0), 75);
        assert_eq!(razer_level_percent(0), 0);
        assert_eq!(razer_level_percent(255), 100);

        // Bug R3: 91-byte reply with leading 0x00 and status 0x04 (Timeout/Offline) or 0x05
        // (Unsupported) must strip the leading 0x00 and align properly.
        let timeout_reply = framed_reply(RAZER_STATUS_TIMEOUT, 0x9F, 0x07, 0x80, 0);
        assert_eq!(razer_normalize(&timeout_reply)[0], RAZER_STATUS_TIMEOUT);
        assert_eq!(
            razer_classify_reply(&timeout_reply, 0x9F, 0x07, 0x80),
            RazerReplyOutcome::Offline
        );
        let unsup_reply = framed_reply(RAZER_STATUS_UNSUPPORTED, 0x9F, 0x07, 0x80, 0);
        assert_eq!(razer_normalize(&unsup_reply)[0], RAZER_STATUS_UNSUPPORTED);
        assert_eq!(
            razer_classify_reply(&unsup_reply, 0x9F, 0x07, 0x80),
            RazerReplyOutcome::Unsupported
        );

        // Wrong checksum, wrong echo, short frame -> Foreign.
        let mut bad_crc = reply.clone();
        bad_crc[89] ^= 0xFF;
        assert_eq!(
            razer_classify_reply(&bad_crc, 0x9F, 0x07, 0x80),
            RazerReplyOutcome::Foreign
        );
        assert_eq!(
            razer_classify_reply(&reply, 0x1F, 0x07, 0x80),
            RazerReplyOutcome::Foreign
        );
        assert_eq!(
            razer_classify_reply(&reply[..40], 0x9F, 0x07, 0x80),
            RazerReplyOutcome::Foreign
        );
    }

    #[test]
    fn razer_retry_handles_busy_synapse_foreign_and_stops_on_offline() {
        let budget = Budget::new(900);
        let cancel = AtomicBool::new(false);

        // Busy (0x01) + Synapse foreign packet (cls=0x03, cmd=0x0F) + valid OK (0xC0).
        let busy = framed_reply(RAZER_STATUS_BUSY, 0x1F, 0x07, 0x80, 0);
        let foreign = framed_reply(RAZER_STATUS_SUCCESS, 0x1F, 0x03, 0x0F, 0x55);
        let ok = framed_reply(RAZER_STATUS_SUCCESS, 0x1F, 0x07, 0x80, 0xC0);
        let io = MockRazerIo::new(vec![busy, foreign, ok]);
        assert_eq!(
            razer_query_with_io(
                &io,
                RAZER_CMD_BATTERY,
                0x1F,
                RAZER_BUFFER_LEN,
                &budget,
                &cancel
            ),
            RazerQueryResult::Value(0xC0)
        );
        assert_eq!(*io.sets.borrow(), 3);

        // Timeout/Offline (0x04) stops after 1 attempt without burning retries.
        let offline = framed_reply(RAZER_STATUS_TIMEOUT, 0x9F, 0x07, 0x80, 0);
        let io_off = MockRazerIo::new(vec![offline]);
        assert_eq!(
            razer_query_with_io(
                &io_off,
                RAZER_CMD_BATTERY,
                0x9F,
                RAZER_BUFFER_LEN,
                &budget,
                &cancel
            ),
            RazerQueryResult::Offline
        );
        assert_eq!(*io_off.sets.borrow(), 1);
    }

    #[test]
    fn razer_pid_allowlist_tids_and_keyboard_classification() {
        // Deferred 0x0277 and headset PIDs are excluded from active probing.
        assert!(!is_razer_supported_pid(0x0277));
        assert!(!is_razer_supported_pid(0x0528));
        assert!(!is_razer_supported_pid(0x0A49));

        // All 11 wireless keyboard receivers start with TID 0x9F and classify as Keyboard.
        for &pid in RAZER_KEYBOARD_RECEIVER_PIDS {
            assert!(is_razer_supported_pid(pid));
            assert_eq!(razer_candidate_tids(pid)[0], 0x9F);
            assert_eq!(
                crate::wireless_vendors_ext::classify_wireless_device_kind(
                    RAZER_VID,
                    pid,
                    "Razer Wireless Receiver",
                    BatterySource::RazerHid,
                    ""
                ),
                WirelessDeviceKind::Keyboard
            );
        }
        // USB-cabled wireless keyboards classify as Keyboard; 0x025A uses TID 0x3F (wire §3.2),
        // others probe TID 0x1F first.
        for &pid in RAZER_KEYBOARD_CABLE_PIDS {
            assert!(is_razer_supported_pid(pid));
            let expected_tid = if pid == 0x025A { 0x3F } else { 0x1F };
            assert_eq!(razer_candidate_tids(pid)[0], expected_tid);
            assert_eq!(
                crate::wireless_vendors_ext::classify_wireless_device_kind(
                    RAZER_VID,
                    pid,
                    "Razer Wired",
                    BatterySource::RazerHid,
                    ""
                ),
                WirelessDeviceKind::Keyboard
            );
        }
        // Default fallback TID order includes 0x9F and 0x08.
        let tids = razer_candidate_tids(0x00E8);
        assert!(tids.contains(&0x9F) && tids.contains(&0x08));
    }

    #[test]
    fn razer_wire_025a_tid_3f_preferred_iface_and_hyperspeed_bf_slots() {
        // Wire spec vector 3: 025A BlackWidow V3 Pro cable (TID 0x3F): 0xD9 (217) -> 85%, CRC 0x5C
        let req_025a = razer_build_command(RAZER_CMD_BATTERY, 0x3F, false);
        assert_eq!(req_025a[1], 0x3F);
        assert_eq!(req_025a[88], 0x85);
        let rep_025a = framed_reply(RAZER_STATUS_SUCCESS, 0x3F, 0x07, 0x80, 0xD9);
        assert_eq!(rep_025a[89], 0x5C);
        assert_eq!(
            razer_classify_reply(&rep_025a, 0x3F, 0x07, 0x80),
            RazerReplyOutcome::Ok(0xD9)
        );
        assert_eq!(razer_level_percent(0xD9), 85);

        // Wire spec preferred keyboard interface + usage-page ranking
        let mk = |pid: u16, mi: &str, page: u16| HidDevice {
            path: format!(r"\\?\hid#vid_1532&pid_{pid:04x}{mi}#7&1"),
            vid: RAZER_VID,
            pid,
            usage_page: page,
            usage: 1,
            input_len: 0,
            output_len: 0,
            feature_len: 91,
            product: String::new(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        };
        assert!(
            razer_collection_rank(&mk(0x02D5, "&mi_02", 0xFF00))
                < razer_collection_rank(&mk(0x02D5, "&mi_00", 0xFF00))
        );
        assert!(
            razer_collection_rank(&mk(0x0271, "&mi_03", 0x0001))
                < razer_collection_rank(&mk(0x0271, "&mi_03", 0xFF05))
        );

        // Wire spec vector 1 & 2: HyperSpeed 0x00/0xBF request (CRC 0x9E) & reply (CRC 0xF3)
        let hs_req = razer_build_hyperspeed_slots_request(false);
        assert_eq!(
            &hs_req[..9],
            &[0x00, 0x1F, 0x00, 0x00, 0x00, 0x31, 0x00, 0xBF, 0x10]
        );
        assert_eq!(hs_req[88], 0x9E);

        let mut hs_rep = vec![0u8; RAZER_PAYLOAD_LEN];
        hs_rep[..15].copy_from_slice(&[
            0x02, 0x1F, 0x00, 0x00, 0x00, 0x31, 0x00, 0xBF, 0x02, 0x01, 0x00, 0xA8, 0x01, 0x02,
            0xD5,
        ]);
        hs_rep[88] = razer_xor_crc(&hs_rep);
        assert_eq!(hs_rep[88], 0xF3);
        let mut hs_framed = vec![0u8; RAZER_BUFFER_LEN];
        hs_framed[1..].copy_from_slice(&hs_rep);

        let slots = razer_parse_hyperspeed_slots(&hs_framed).expect("valid HyperSpeed slot list");
        assert_eq!(
            slots[0],
            RazerHyperspeedSlot {
                pid: 0x00A8,
                tid: 0x1F,
                active: true,
                kind: WirelessDeviceKind::Mouse,
            }
        );
        assert_eq!(
            slots[1],
            RazerHyperspeedSlot {
                pid: 0x02D5,
                tid: 0x9F,
                active: true,
                kind: WirelessDeviceKind::Keyboard,
            }
        );

        // Reject invalid count, flag > 1, sentinel PID, or identical PIDs
        let mut bad = hs_rep.clone();
        bad[8] = 1;
        bad[88] = razer_xor_crc(&bad);
        assert_eq!(razer_parse_hyperspeed_slots(&bad), None);
        let mut dup = hs_rep.clone();
        dup[13] = 0x00;
        dup[14] = 0xA8;
        dup[88] = razer_xor_crc(&dup);
        assert_eq!(razer_parse_hyperspeed_slots(&dup), None);

        // End-to-end multi-slot dongle probe on 0x00B3 (Mouse 0x00A8 75% + Keyboard 0x02D5 85% chg)
        let dongle = mk(0x00B3, "&mi_00", 0xFF00);
        let io = MockRazerIo::new(vec![
            hs_framed,
            framed_reply(RAZER_STATUS_SUCCESS, 0x1F, 0x07, 0x80, 0xC0),
            framed_reply(RAZER_STATUS_SUCCESS, 0x1F, 0x07, 0x84, 0x00),
            framed_reply(RAZER_STATUS_SUCCESS, 0x9F, 0x07, 0x80, 0xD9),
            framed_reply(RAZER_STATUS_SUCCESS, 0x9F, 0x07, 0x84, 0x01),
        ]);
        let budget = Budget::new(900);
        let cancel = AtomicBool::new(false);
        let readings = probe_razer_device_with_io(&dongle, &io, RAZER_BUFFER_LEN, &budget, &cancel)
            .expect("multi-slot readings");
        assert_eq!(readings.len(), 2);
        assert_eq!(readings[0].level_percent(), 75);
        assert!(!readings[0].is_charging);
        assert_eq!(readings[0].device_kind, WirelessDeviceKind::Mouse);
        assert_eq!(readings[1].level_percent(), 85);
        assert!(readings[1].is_charging);
        assert_eq!(readings[1].device_kind, WirelessDeviceKind::Keyboard);
    }
}
