//! Logitech HID++ 2.0 & HID++ 1.0 protocol implementation for mice, keyboards and receivers
//! (Bugs L1-L7; headset-only feature `0x1F20` and pages `FF43:0202`/`000C` are handled separately).

#![allow(clippy::cast_lossless)]

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::wireless_battery::vendors::*;

pub const LOGITECH_VID: u16 = 0x046D;
pub const HIDPP_USAGE_PAGE_SHORT_LONG: u16 = 0xFF00;
pub const HIDPP_USAGE_SHORT: u16 = 0x0001;
pub const HIDPP_USAGE_LONG: u16 = 0x0002;
pub const HIDPP_SUPERSTRIKE_USAGE_PAGE: u16 = 0xFF43;
pub const HIDPP_SUPERSTRIKE_USAGE_SHORT: u16 = 0x0301;
pub const HIDPP_SUPERSTRIKE_USAGE_LONG: u16 = 0x0302;
pub const HIDPP_SUPERSTRIKE_RX_PID: u16 = 0xC54F;
pub const HIDPP_SUPERSTRIKE_USB_PID: u16 = 0xC0A9;

pub const HIDPP_FEATURE_ROOT: u16 = 0x0000;
pub const HIDPP_FEATURE_DEVICE_INFO: u16 = 0x0003;

const HIDPP_SHORT_LEN: usize = 7;
const HIDPP_LONG_LEN: usize = 20;
const HIDPP_PING_DATA: u8 = 0xAA;
const HIDPP10_GET_REGISTER: u8 = 0x81;
const HIDPP10_REG_BATTERY_STATUS: u8 = 0x07;
const HIDPP10_REG_BATTERY_MILEAGE: u8 = 0x0D;
const HIDPP_ERR_INVALID_SUBID: u8 = 0x01;
const HIDPP_ERR_OUT_OF_RANGE: u8 = 0x04;
const HIDPP_ERR_UNKNOWN_DEVICE: u8 = 0x08;
const HIDPP_ERR_RESOURCE_OFFLINE: u8 = 0x09;

/// Solaar 13-point Li-ion discharge voltage curve (`mV`, `%`), descending by voltage.
pub const LOGITECH_VOLTAGE_TABLE: [(i32, i32); 13] = [
    (4186, 100),
    (4067, 90),
    (3989, 80),
    (3922, 70),
    (3859, 60),
    (3811, 50),
    (3778, 40),
    (3751, 30),
    (3717, 20),
    (3671, 10),
    (3646, 5),
    (3579, 2),
    (3500, 0),
];

/// Rotating HID++ 2.0 software ID (`0x0A..=0x0F`, Bug L3).
static HIDPP_SW_SEQ: AtomicU8 = AtomicU8::new(0);

/// Last known discharging percentage per Logitech device key for feature `0x1001`
/// so elevated charger voltage never replaces the discharge percentage (Bug L5).
static LOGITECH_DISCHARGE_CACHE: OnceLock<Mutex<HashMap<String, f32>>> = OnceLock::new();

fn discharge_cache() -> &'static Mutex<HashMap<String, f32>> {
    LOGITECH_DISCHARGE_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cache_discharge_level(key: &str, level_01: f32) {
    if let Ok(mut map) = discharge_cache().lock() {
        if map.len() >= 128 && !map.contains_key(key) {
            map.clear();
        }
        map.insert(key.to_owned(), level_01);
    }
}

fn cached_discharge_level(key: &str) -> Option<f32> {
    discharge_cache()
        .lock()
        .ok()
        .and_then(|map| map.get(key).copied())
}

pub fn next_hidpp_sw_id() -> u8 {
    0x0A + (HIDPP_SW_SEQ.fetch_add(1, Ordering::Relaxed) % 6)
}

/// Logitech webcams (`046D:0800..=09FF`) can lock up if opened by HID probes (Bug L7).
pub fn is_logitech_webcam(pid: u16) -> bool {
    (0x0800..=0x09FF).contains(&pid)
}

pub fn is_logitech_superstrike_pid(pid: u16) -> bool {
    matches!(pid, HIDPP_SUPERSTRIKE_RX_PID | HIDPP_SUPERSTRIKE_USB_PID)
}

pub fn is_logitech_receiver(device: &HidDevice) -> bool {
    (0xC500..=0xC5FF).contains(&device.pid)
        || device.product.to_ascii_lowercase().contains("receiver")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HidppCollectionRole {
    Short,
    Long,
}

/// Classifies a Logitech HID collection as either 7-byte short or 20-byte long HID++.
/// Excludes webcams (`0800..=09FF`), classic HID++ gaming headsets, extended Logitech/ASTRO
/// headsets, and restricts `0xFF43:0301/0302` to PRO X2/X3 Superstrike.
pub fn logitech_hidpp_role(device: &HidDevice) -> Option<HidppCollectionRole> {
    if device.vid != LOGITECH_VID
        || is_logitech_webcam(device.pid)
        || hidpp_is_headset_pid(device.pid)
        || is_logitech_extended_headset_pid(device.vid, device.pid)
    {
        return None;
    }
    let short_len =
        device.input_len == HIDPP_SHORT_LEN as u16 || device.output_len == HIDPP_SHORT_LEN as u16;
    let long_len =
        device.input_len == HIDPP_LONG_LEN as u16 || device.output_len == HIDPP_LONG_LEN as u16;
    match device.usage_page {
        HIDPP_USAGE_PAGE_SHORT_LONG => {
            if (device.usage == HIDPP_USAGE_SHORT || device.usage == 0) && short_len {
                Some(HidppCollectionRole::Short)
            } else if (device.usage == HIDPP_USAGE_LONG || device.usage == 0) && long_len {
                Some(HidppCollectionRole::Long)
            } else {
                None
            }
        }
        HIDPP_SUPERSTRIKE_USAGE_PAGE if is_logitech_superstrike_pid(device.pid) => {
            if device.usage == HIDPP_SUPERSTRIKE_USAGE_SHORT && short_len {
                Some(HidppCollectionRole::Short)
            } else if device.usage == HIDPP_SUPERSTRIKE_USAGE_LONG && long_len {
                Some(HidppCollectionRole::Long)
            } else {
                None
            }
        }
        _ => None,
    }
}

pub fn logitech_hidpp_matches(device: &HidDevice) -> bool {
    logitech_hidpp_role(device).is_some()
}

/// Extracts `(pid, windows_instance_prefix)` so short (`FF00:0001`) and long (`FF00:0002`)
/// collections of one USB/BT interface are opened together (Bug L1).
pub fn logitech_collection_group_key(device: &HidDevice) -> (u16, String) {
    if let Some(seg2) = device.path.split('#').nth(2) {
        let prefix = seg2
            .rsplit_once('&')
            .map_or(seg2, |(head, _)| head)
            .to_ascii_lowercase();
        if !prefix.is_empty() {
            return (device.pid, prefix);
        }
    }
    if !device.container.is_empty() {
        return (device.pid, device.container.to_ascii_lowercase());
    }
    if !device.serial.is_empty() {
        return (device.pid, device.serial.to_ascii_lowercase());
    }
    (device.pid, device.path.to_ascii_lowercase())
}

/// Linearly interpolates Solaar's 13-point Li-ion discharge table with round half-to-even (Bug L5).
pub fn logitech_voltage_to_percent(mv: i32) -> i32 {
    if mv >= LOGITECH_VOLTAGE_TABLE[0].0 {
        return 100;
    }
    let last = LOGITECH_VOLTAGE_TABLE[LOGITECH_VOLTAGE_TABLE.len() - 1];
    if mv <= last.0 {
        return 0;
    }
    for pair in LOGITECH_VOLTAGE_TABLE.windows(2) {
        let (hi_mv, hi_pct) = pair[0];
        let (lo_mv, lo_pct) = pair[1];
        if mv >= lo_mv && mv <= hi_mv {
            let num = i64::from(mv - lo_mv) * i64::from(hi_pct - lo_pct);
            let den = i64::from(hi_mv - lo_mv);
            let q = num / den;
            let r = num % den;
            let twice_r = r * 2;
            let rounded = if twice_r > den || (twice_r == den && (i64::from(lo_pct) + q) % 2 != 0) {
                q + 1
            } else {
                q
            };
            return (lo_pct + rounded as i32).clamp(0, 100);
        }
    }
    0
}

pub fn hidpp_build_request_with_sw(
    device_index: u8,
    feature_index: u8,
    function: u8,
    sw_id: u8,
    params: &[u8; 3],
    report_len: usize,
) -> Vec<u8> {
    let len = if report_len == HIDPP_SHORT_LEN {
        HIDPP_SHORT_LEN
    } else {
        HIDPP_LONG_LEN
    };
    let mut packet = vec![0u8; len];
    packet[0] = if len == HIDPP_SHORT_LEN {
        HIDPP_SHORT_REPORT
    } else {
        HIDPP_LONG_REPORT
    };
    packet[1] = device_index;
    packet[2] = feature_index;
    packet[3] = ((function & 0x0F) << 4) | (sw_id & 0x0F);
    packet[4..7].copy_from_slice(params);
    packet
}

pub fn hidpp_ping_request(device_index: u8, sw_id: u8, report_len: usize) -> Vec<u8> {
    hidpp_build_request_with_sw(
        device_index,
        0x00,
        0x01,
        sw_id,
        &[0x00, 0x00, HIDPP_PING_DATA],
        report_len,
    )
}

pub fn hidpp10_register_request(device_index: u8, register: u8) -> [u8; HIDPP_SHORT_LEN] {
    [
        HIDPP_SHORT_REPORT,
        device_index,
        HIDPP10_GET_REGISTER,
        register,
        0x00,
        0x00,
        0x00,
    ]
}

/// Extracts the error code from a HID++ 1.0 (`0x8F`) or HID++ 2.0 (`0xFF`) error frame
/// matching `(device_index, expected_sub_or_feat, expected_reg_or_fn_sw)`.
pub fn hidpp_error_code(
    reply: &[u8],
    device_index: u8,
    expected_b2: u8,
    expected_b3: u8,
) -> Option<u8> {
    if reply.len() < 6
        || !matches!(reply[0], HIDPP_SHORT_REPORT | HIDPP_LONG_REPORT)
        || reply[1] != device_index
        || !matches!(reply[2], 0x8F | 0xFF)
        || reply[3] != expected_b2
        || reply[4] != expected_b3
    {
        return None;
    }
    Some(reply[5])
}

/// Parses feature `0x1000` (`BATTERY_STATUS`) with Bug L4 edge cases:
/// - `level == 0 && status == 3` -> `100%`, charging (`full`)
/// - `level == 0 && status in 1|2|4` -> `-1.0` (unknown level sentinel), charging
/// - `level == 0 && status == 0` -> `None`
pub fn hidpp_parse_status_v2(
    reply: &[u8],
    device_index: u8,
    feature_index: u8,
) -> Option<(f32, bool)> {
    if reply.len() < 7
        || !matches!(reply[0], HIDPP_SHORT_REPORT | HIDPP_LONG_REPORT)
        || reply[1] != device_index
        || reply[2] != feature_index
    {
        return None;
    }
    let level = i32::from(reply[4]);
    let status = reply[6];
    let charging = (1..=4).contains(&status);
    if (1..=100).contains(&level) {
        Some((percent_01(level), charging))
    } else if level == 0 && status == 3 {
        Some((1.0, true))
    } else if level == 0 && charging {
        Some((-1.0, true))
    } else {
        None
    }
}

/// Parses feature `0x1001` (`BATTERY_VOLTAGE`) with Bug L5 rules:
/// - Valid voltage range: `2500..=5000 mV`.
/// - Charge Complete (`(flags & 0x80) != 0 && (flags & 0x03) == 1`) -> `100%, charging = true`.
/// - Charging (not complete): returns `-1.0` sentinel so callers overlay the cached discharge `%`
///   instead of computing an inflated percentage from charger voltage.
/// - Discharging: Solaar 13-point Li-ion table.
pub fn hidpp_parse_voltage_v2(
    reply: &[u8],
    device_index: u8,
    feature_index: u8,
) -> Option<(f32, bool, i32)> {
    if reply.len() < 7
        || !matches!(reply[0], HIDPP_SHORT_REPORT | HIDPP_LONG_REPORT)
        || reply[1] != device_index
        || reply[2] != feature_index
    {
        return None;
    }
    let mv = (i32::from(reply[4]) << 8) | i32::from(reply[5]);
    if !(2500..=5000).contains(&mv) {
        return None;
    }
    let flags = reply[6];
    let charging = (flags & 0x80) != 0;
    let charge_complete = charging && (flags & 0x03) == 1;
    let level = if charge_complete {
        1.0
    } else if charging {
        -1.0
    } else {
        percent_01(logitech_voltage_to_percent(mv))
    };
    Some((level, charging, mv))
}

/// Parses HID++ 1.0 register `0x0D` (`Battery Mileage`, 7-byte short report `0x10`).
pub fn hidpp10_parse_mileage(reply: &[u8], device_index: u8) -> Option<(f32, bool)> {
    if reply.len() < 7
        || reply[0] != HIDPP_SHORT_REPORT
        || reply[1] != device_index
        || reply[2] != HIDPP10_GET_REGISTER
        || reply[3] != HIDPP10_REG_BATTERY_MILEAGE
    {
        return None;
    }
    let percent = i32::from(reply[4]);
    if !(1..=100).contains(&percent) {
        return None;
    }
    let charging = matches!(reply[6] & 0xF0, 0x50 | 0x90);
    Some((percent_01(percent), charging))
}

/// Parses HID++ 1.0 register `0x07` (`Battery Status`, 7-byte short report `0x10`).
pub fn hidpp10_parse_status(reply: &[u8], device_index: u8) -> Option<(f32, bool)> {
    if reply.len() < 7
        || reply[0] != HIDPP_SHORT_REPORT
        || reply[1] != device_index
        || reply[2] != HIDPP10_GET_REGISTER
        || reply[3] != HIDPP10_REG_BATTERY_STATUS
    {
        return None;
    }
    let percent = match reply[4] {
        7 => 90,
        5 => 50,
        3 => 20,
        1 => 5,
        _ => return None,
    };
    let flags = reply[5];
    let charging = (flags & 0x21) == 0x21 || (flags & 0x22) == 0x22;
    Some((percent_01(percent), charging))
}

/// Parses feature `0x0003` (`DEVICE_INFO`, fn `0`) 4-byte Unit ID at `reply[5..9]`.
pub fn hidpp_parse_unit_id(reply: &[u8], device_index: u8, feature_index: u8) -> Option<[u8; 4]> {
    if reply.len() < 9
        || !matches!(reply[0], HIDPP_SHORT_REPORT | HIDPP_LONG_REPORT)
        || reply[1] != device_index
        || reply[2] != feature_index
    {
        return None;
    }
    let unit = [reply[5], reply[6], reply[7], reply[8]];
    if unit == [0, 0, 0, 0] || unit == [0xFF, 0xFF, 0xFF, 0xFF] {
        return None;
    }
    Some(unit)
}

/// Parses feature `0x0005` (`DEVICE_NAME`, fn `2`) device type byte (`reply[4]`).
pub fn hidpp_parse_device_type(
    reply: &[u8],
    device_index: u8,
    feature_index: u8,
) -> Option<WirelessDeviceKind> {
    if reply.len() < 5
        || !matches!(reply[0], HIDPP_SHORT_REPORT | HIDPP_LONG_REPORT)
        || reply[1] != device_index
        || reply[2] != feature_index
    {
        return None;
    }
    match reply[4] {
        0 => Some(WirelessDeviceKind::Keyboard),
        3 | 6 | 7 => Some(WirelessDeviceKind::Mouse),
        5 => Some(WirelessDeviceKind::Gamepad),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// UAF-safe dual-handle overlapped I/O (Bug L1)
// ---------------------------------------------------------------------------

type OverlappedReadOp = PendingIoOperation;

struct PendingSlot {
    handle: OwnedHandle,
    len: usize,
    op: Option<Box<OverlappedReadOp>>,
    rearms: u8,
}

enum StartReadResult {
    Ready(Vec<u8>),
    Pending(Box<OverlappedReadOp>),
    Failed,
}

fn start_pending_read(handle: &OwnedHandle, length: usize) -> StartReadResult {
    let Some(mut op) = new_pending_io_operation(handle, length) else {
        return StartReadResult::Failed;
    };
    let ptr = op.buffer.as_mut_ptr();
    let ok = unsafe {
        ReadFile(
            handle.raw(),
            ptr,
            length as u32,
            std::ptr::null_mut(),
            &raw mut op.overlapped,
        )
    } != 0;
    if ok {
        let mut transferred = 0u32;
        let completed = unsafe {
            GetOverlappedResult(
                handle.raw(),
                &raw const op.overlapped,
                &raw mut transferred,
                0,
            )
        } != 0;
        if completed {
            let count = (transferred as usize).min(length);
            return StartReadResult::Ready(op.buffer[..count].to_vec());
        }
        if unsafe { GetLastError() } == ERROR_IO_INCOMPLETE {
            PendingIoReaper::enqueue(op);
        }
        return StartReadResult::Failed;
    }
    if unsafe { GetLastError() } == ERROR_IO_PENDING {
        StartReadResult::Pending(op)
    } else {
        StartReadResult::Failed
    }
}

fn cancel_and_drain(handle: &OwnedHandle, op: Box<OverlappedReadOp>) {
    let _ = unsafe { CancelIoEx(handle.raw(), &raw const op.overlapped) };
    let drained = unsafe { WaitForSingleObject(op.event, 250) } == WAIT_OBJECT_0;
    if drained {
        let mut transferred = 0u32;
        let completed = unsafe {
            GetOverlappedResult(
                handle.raw(),
                &raw const op.overlapped,
                &raw mut transferred,
                0,
            )
        } != 0;
        if !completed && unsafe { GetLastError() } == ERROR_IO_INCOMPLETE {
            PendingIoReaper::enqueue(op);
        } else {
            drop(op);
        }
    } else {
        // Cancellation is not a completion guarantee. Keep the complete
        // operation alive until the kernel reports a terminal result.
        PendingIoReaper::enqueue(op);
    }
}

trait HidppIo {
    fn has_long(&self) -> bool;
    fn has_short(&self) -> bool;
    fn transact(
        &mut self,
        request: &[u8],
        timeout_ms: u32,
        cancel: &AtomicBool,
        validator: &dyn Fn(&[u8]) -> bool,
    ) -> Option<Vec<u8>>;
}

struct DualHidppChannel {
    short: Option<HidSession>,
    long: Option<HidSession>,
}

impl DualHidppChannel {
    fn open(short_dev: Option<&HidDevice>, long_dev: Option<&HidDevice>) -> Option<Self> {
        let short = short_dev.and_then(|d| HidSession::open(&d.path, false));
        let long = long_dev.and_then(|d| HidSession::open(&d.path, false));
        if short.is_none() && long.is_none() {
            return None;
        }
        Some(Self { short, long })
    }

    fn write_for_request(&self, request: &[u8], timeout_ms: u32) -> bool {
        let target = match request.first().copied() {
            Some(HIDPP_SHORT_REPORT) => self.short.as_ref(),
            Some(HIDPP_LONG_REPORT) => self.long.as_ref(),
            _ => None,
        };
        let Some(session) = target else {
            return false;
        };
        session.write_report(request, timeout_ms) || session.set_output_report(request)
    }
}

impl HidppIo for DualHidppChannel {
    fn has_long(&self) -> bool {
        self.long.is_some()
    }

    fn has_short(&self) -> bool {
        self.short.is_some()
    }

    fn transact(
        &mut self,
        request: &[u8],
        timeout_ms: u32,
        cancel: &AtomicBool,
        validator: &dyn Fn(&[u8]) -> bool,
    ) -> Option<Vec<u8>> {
        if cancel.load(Ordering::Relaxed) || !self.write_for_request(request, timeout_ms) {
            return None;
        }
        let mut slots = Vec::with_capacity(2);
        if let Some(long) = &self.long {
            slots.push(PendingSlot {
                handle: long.handle.clone(),
                len: HIDPP_LONG_LEN,
                op: None,
                rearms: 0,
            });
        }
        if let Some(short) = &self.short {
            slots.push(PendingSlot {
                handle: short.handle.clone(),
                len: HIDPP_SHORT_LEN,
                op: None,
                rearms: 0,
            });
        }
        let deadline = Instant::now() + Duration::from_millis(u64::from(timeout_ms));
        let mut matched: Option<Vec<u8>> = None;

        'outer: while !cancel.load(Ordering::Relaxed) && Instant::now() < deadline {
            for slot in &mut slots {
                while slot.op.is_none() && slot.rearms < 16 {
                    slot.rearms += 1;
                    match start_pending_read(&slot.handle, slot.len) {
                        StartReadResult::Ready(pkt) => {
                            if validator(&pkt) {
                                matched = Some(pkt);
                                break 'outer;
                            }
                        }
                        StartReadResult::Pending(op) => {
                            slot.op = Some(op);
                        }
                        StartReadResult::Failed => {
                            slot.rearms = 16;
                        }
                    }
                }
            }

            let mut events: Vec<Handle> = Vec::with_capacity(2);
            let mut slot_indices: Vec<usize> = Vec::with_capacity(2);
            for (idx, slot) in slots.iter().enumerate() {
                if let Some(op) = &slot.op {
                    events.push(op.event);
                    slot_indices.push(idx);
                }
            }
            if events.is_empty() {
                break;
            }
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(25) as u32;
            if remaining == 0 {
                break;
            }
            let wait = unsafe {
                WaitForMultipleObjects(events.len() as u32, events.as_ptr(), 0, remaining)
            };
            if wait == WAIT_TIMEOUT {
                continue;
            }
            if wait >= WAIT_OBJECT_0 + events.len() as u32 {
                break;
            }
            let slot_idx = slot_indices[(wait - WAIT_OBJECT_0) as usize];
            let slot = &mut slots[slot_idx];
            if let Some(op) = slot.op.take() {
                let mut transferred = 0u32;
                let ok = unsafe {
                    GetOverlappedResult(
                        slot.handle.raw(),
                        &raw const op.overlapped,
                        &raw mut transferred,
                        0,
                    )
                } != 0;
                if ok {
                    let count = (transferred as usize).min(slot.len);
                    let pkt = op.buffer[..count].to_vec();
                    if validator(&pkt) {
                        matched = Some(pkt);
                        break 'outer;
                    }
                } else if unsafe { GetLastError() } == ERROR_IO_INCOMPLETE {
                    // A signalled event should normally be terminal, but do
                    // not drop the operation if the kernel still reports it
                    // incomplete. The shared reaper owns it until terminal.
                    PendingIoReaper::enqueue(op);
                    slot.rearms = 16;
                }
            }
        }

        for slot in slots {
            if let Some(op) = slot.op {
                cancel_and_drain(&slot.handle, op);
            }
        }
        matched
    }
}

// ---------------------------------------------------------------------------
// Protocol state machine (shared by live DualHidppChannel and mock tests)
// ---------------------------------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
enum PingOutcome {
    Hidpp20,
    Hidpp10(u8),
    DirectUsbFallback00,
    Offline,
}

fn remaining_timeout(budget: &Budget, max_ms: u32) -> u32 {
    let rem = budget
        .deadline
        .saturating_duration_since(Instant::now())
        .as_millis()
        .min(u128::from(max_ms)) as u32;
    rem.max(40)
}

fn hidpp_transact_v2(
    io: &mut dyn HidppIo,
    request: &[u8],
    device_index: u8,
    expected_feature: u8,
    timeout_ms: u32,
    cancel: &AtomicBool,
) -> Option<Vec<u8>> {
    let expected_fn_sw = request[3];
    let validator = |pkt: &[u8]| {
        if pkt.len() < 4
            || !matches!(pkt[0], HIDPP_SHORT_REPORT | HIDPP_LONG_REPORT)
            || pkt[1] != device_index
        {
            return false;
        }
        (pkt[2] == expected_feature && pkt[3] == expected_fn_sw)
            || hidpp_error_code(pkt, device_index, expected_feature, expected_fn_sw).is_some()
    };
    io.transact(request, timeout_ms, cancel, &validator)
}

fn hidpp_ping_slot(
    io: &mut dyn HidppIo,
    pid: u16,
    device_index: u8,
    is_receiver: bool,
    budget: &Budget,
    cancel: &AtomicBool,
) -> PingOutcome {
    let report_len = if io.has_long() {
        HIDPP_LONG_LEN
    } else if io.has_short() {
        HIDPP_SHORT_LEN
    } else {
        return PingOutcome::Offline;
    };
    let sw_id = next_hidpp_sw_id();
    let req = hidpp_ping_request(device_index, sw_id, report_len);
    let timeout_ms = remaining_timeout(budget, 180);
    let Some(reply) = hidpp_transact_v2(io, &req, device_index, 0x00, timeout_ms, cancel) else {
        return PingOutcome::Offline;
    };
    if let Some(err) = hidpp_error_code(&reply, device_index, 0x00, req[3]) {
        // Wire addendum §3.1: 0x01 -> HID++ 1.0, 0x04/0x09 -> offline/out of range,
        // 0x08 -> no device at index (on direct USB non-C0A9, retry idx 0x00).
        return match err {
            HIDPP_ERR_OUT_OF_RANGE | HIDPP_ERR_RESOURCE_OFFLINE => PingOutcome::Offline,
            HIDPP_ERR_INVALID_SUBID => PingOutcome::Hidpp10(device_index),
            HIDPP_ERR_UNKNOWN_DEVICE => {
                if !is_receiver && pid != HIDPP_SUPERSTRIKE_USB_PID && device_index == 0xFF {
                    PingOutcome::DirectUsbFallback00
                } else {
                    PingOutcome::Offline
                }
            }
            _ => PingOutcome::Offline,
        };
    }
    // Wire addendum §3.1: ping 0x0000 fn 1 accepts either 0x00 or 0xAA at reply[6].
    if reply.len() >= 7 && matches!(reply[6], 0x00 | HIDPP_PING_DATA) {
        let major = reply[4];
        if major >= 2 {
            PingOutcome::Hidpp20
        } else if major == 1 {
            PingOutcome::Hidpp10(device_index)
        } else {
            PingOutcome::Offline
        }
    } else {
        PingOutcome::Offline
    }
}

fn hidpp_resolve_feature_io(
    io: &mut dyn HidppIo,
    device_index: u8,
    feature: u16,
    report_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<u8> {
    if budget.expired(cancel) {
        return None;
    }
    let sw_id = next_hidpp_sw_id();
    let req = hidpp_build_request_with_sw(
        device_index,
        0x00,
        0x00,
        sw_id,
        &[(feature >> 8) as u8, feature as u8, 0x00],
        report_len,
    );
    let timeout_ms = remaining_timeout(budget, 180);
    let reply = hidpp_transact_v2(io, &req, device_index, 0x00, timeout_ms, cancel)?;
    if hidpp_is_error(&reply) || reply.len() < 5 {
        return None;
    }
    let idx = reply[4];
    (idx != 0).then_some(idx)
}

#[allow(clippy::too_many_arguments)]
fn hidpp_call_feature_io(
    io: &mut dyn HidppIo,
    device_index: u8,
    feature_index: u8,
    function: u8,
    params: &[u8; 3],
    report_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<Vec<u8>> {
    if budget.expired(cancel) {
        return None;
    }
    let sw_id = next_hidpp_sw_id();
    let req = hidpp_build_request_with_sw(
        device_index,
        feature_index,
        function,
        sw_id,
        params,
        report_len,
    );
    let timeout_ms = remaining_timeout(budget, 180);
    let reply = hidpp_transact_v2(io, &req, device_index, feature_index, timeout_ms, cancel)?;
    if hidpp_is_error(&reply) {
        None
    } else {
        Some(reply)
    }
}

fn hidpp_query_name_and_type_io(
    io: &mut dyn HidppIo,
    device_index: u8,
    report_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
) -> (Option<String>, Option<WirelessDeviceKind>) {
    let Some(feat_idx) = hidpp_resolve_feature_io(
        io,
        device_index,
        HIDPP_FEATURE_DEVICE_NAME,
        report_len,
        budget,
        cancel,
    ) else {
        return (None, None);
    };
    let name = (|| {
        let len_reply = hidpp_call_feature_io(
            io,
            device_index,
            feat_idx,
            0x00,
            &[0, 0, 0],
            report_len,
            budget,
            cancel,
        )?;
        let count = usize::from(*len_reply.get(4)?).min(64);
        let mut bytes = Vec::with_capacity(count);
        while bytes.len() < count {
            if budget.expired(cancel) {
                return None;
            }
            let chunk_reply = hidpp_call_feature_io(
                io,
                device_index,
                feat_idx,
                0x01,
                &[bytes.len() as u8, 0, 0],
                report_len,
                budget,
                cancel,
            )?;
            let chunk = chunk_reply.get(4..)?;
            if chunk.is_empty() {
                break;
            }
            let take = (count - bytes.len()).min(chunk.len());
            bytes.extend_from_slice(&chunk[..take]);
        }
        let text = String::from_utf8_lossy(&bytes)
            .trim_matches(char::from(0))
            .trim()
            .to_owned();
        (!text.is_empty()).then_some(text)
    })();
    let kind = hidpp_call_feature_io(
        io,
        device_index,
        feat_idx,
        0x02,
        &[0, 0, 0],
        report_len,
        budget,
        cancel,
    )
    .and_then(|reply| hidpp_parse_device_type(&reply, device_index, feat_idx));
    (name, kind)
}

fn hidpp_query_unit_id_io(
    io: &mut dyn HidppIo,
    device_index: u8,
    report_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<[u8; 4]> {
    let feat_idx = hidpp_resolve_feature_io(
        io,
        device_index,
        HIDPP_FEATURE_DEVICE_INFO,
        report_len,
        budget,
        cancel,
    )?;
    let reply = hidpp_call_feature_io(
        io,
        device_index,
        feat_idx,
        0x00,
        &[0, 0, 0],
        report_len,
        budget,
        cancel,
    )?;
    hidpp_parse_unit_id(&reply, device_index, feat_idx)
}

fn hidpp10_query_register(
    io: &mut dyn HidppIo,
    device_index: u8,
    register: u8,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, Option<u8>> {
    if !io.has_short() || budget.expired(cancel) {
        return Err(None);
    }
    let req = hidpp10_register_request(device_index, register);
    let timeout_ms = remaining_timeout(budget, 180);
    let validator = |pkt: &[u8]| {
        if pkt.len() < 6 || !matches!(pkt[0], HIDPP_SHORT_REPORT | HIDPP_LONG_REPORT) {
            return false;
        }
        if pkt[1] != device_index {
            return false;
        }
        (pkt[0] == HIDPP_SHORT_REPORT && pkt[2] == HIDPP10_GET_REGISTER && pkt[3] == register)
            || hidpp_error_code(pkt, device_index, HIDPP10_GET_REGISTER, register).is_some()
    };
    let Some(reply) = io.transact(&req, timeout_ms, cancel, &validator) else {
        return Err(None);
    };
    if let Some(err) = hidpp_error_code(&reply, device_index, HIDPP10_GET_REGISTER, register) {
        return Err(Some(err));
    }
    Ok(reply)
}

fn hidpp10_query_battery(
    io: &mut dyn HidppIo,
    device_index: u8,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<(f32, bool)> {
    match hidpp10_query_register(
        io,
        device_index,
        HIDPP10_REG_BATTERY_MILEAGE,
        budget,
        cancel,
    ) {
        Ok(reply) => {
            if let Some(parsed) = hidpp10_parse_mileage(&reply, device_index) {
                return Some(parsed);
            }
        }
        Err(
            Some(HIDPP_ERR_OUT_OF_RANGE | HIDPP_ERR_RESOURCE_OFFLINE | HIDPP_ERR_UNKNOWN_DEVICE)
            | None,
        ) => {
            return None;
        }
        Err(Some(_)) => {}
    }
    let reply =
        hidpp10_query_register(io, device_index, HIDPP10_REG_BATTERY_STATUS, budget, cancel)
            .ok()?;
    hidpp10_parse_status(&reply, device_index)
}

fn hidpp20_query_battery(
    io: &mut dyn HidppIo,
    device_index: u8,
    report_len: usize,
    discharge_key: &str,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<(f32, bool)> {
    if let Some(idx) = hidpp_resolve_feature_io(
        io,
        device_index,
        HIDPP_FEATURE_UNIFIED_BATTERY,
        report_len,
        budget,
        cancel,
    ) && let Some(reply) = hidpp_call_feature_io(
        io,
        device_index,
        idx,
        0x01,
        &[0, 0, 0],
        report_len,
        budget,
        cancel,
    ) && let Some((level, charging)) = hidpp_parse_unified(&reply, device_index, idx)
    {
        return Some((level, charging));
    }

    if let Some(idx) = hidpp_resolve_feature_io(
        io,
        device_index,
        HIDPP_FEATURE_BATTERY_STATUS,
        report_len,
        budget,
        cancel,
    ) && let Some(reply) = hidpp_call_feature_io(
        io,
        device_index,
        idx,
        0x00,
        &[0, 0, 0],
        report_len,
        budget,
        cancel,
    ) && let Some((level, charging)) = hidpp_parse_status_v2(&reply, device_index, idx)
    {
        return Some((level, charging));
    }

    if let Some(idx) = hidpp_resolve_feature_io(
        io,
        device_index,
        HIDPP_FEATURE_BATTERY_VOLTAGE,
        report_len,
        budget,
        cancel,
    ) && let Some(reply) = hidpp_call_feature_io(
        io,
        device_index,
        idx,
        0x00,
        &[0, 0, 0],
        report_len,
        budget,
        cancel,
    ) && let Some((level, charging, _mv)) = hidpp_parse_voltage_v2(&reply, device_index, idx)
    {
        if !charging && level >= 0.0 {
            cache_discharge_level(discharge_key, level);
            return Some((level, false));
        }
        if charging && level < 0.0 {
            let retained = cached_discharge_level(discharge_key).unwrap_or(-1.0);
            return Some((retained, true));
        }
        return Some((level, charging));
    }

    None
}

fn build_logitech_reading(
    id: String,
    name: String,
    level_01: f32,
    is_charging: bool,
    kind: WirelessDeviceKind,
) -> WirelessReading {
    let mut r = reading_with_meta(
        id,
        name,
        level_01.max(0.0),
        true,
        is_charging,
        BatterySource::LogitechHidPlusPlus,
        kind,
        None,
    );
    if level_01 < 0.0 {
        // Preserve unknown-level sentinel (`level_percent_opt() == None`), never 0%.
        r.level_01 = -1.0;
    }
    r
}

fn probe_logitech_group_with_io(
    primary: &HidDevice,
    io: &mut dyn HidppIo,
    budget: &Budget,
    cancel: &AtomicBool,
    seen: &mut HashSet<(String, u8)>,
) -> Vec<WirelessReading> {
    let mut readings = Vec::new();
    let is_receiver = is_logitech_receiver(primary);
    let slots: &[u8] = if is_receiver {
        &[0x01, 0x02, 0x03, 0x04, 0x05, 0x06]
    } else {
        &[0xFF]
    };
    let report_len = if io.has_long() {
        HIDPP_LONG_LEN
    } else {
        HIDPP_SHORT_LEN
    };
    let receiver_key = primary.id("receiver");

    for &slot in slots {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&(receiver_key.clone(), slot)) {
            continue;
        }
        let outcome = hidpp_ping_slot(io, primary.pid, slot, is_receiver, budget, cancel);
        match outcome {
            PingOutcome::Offline => {}
            PingOutcome::Hidpp10(idx) => {
                if let Some((level, charging)) = hidpp10_query_battery(io, idx, budget, cancel) {
                    seen.insert((receiver_key.clone(), idx));
                    let name = if primary.product.trim().is_empty() {
                        "Logitech Wireless".to_owned()
                    } else {
                        primary.product.trim().to_owned()
                    };
                    let id = format!("{}:{idx:02X}", primary.id("logitech"));
                    let kind = crate::wireless_vendors_ext::classify_wireless_device_kind(
                        primary.vid,
                        primary.pid,
                        &name,
                        BatterySource::LogitechHidPlusPlus,
                        &id,
                    );
                    readings.push(build_logitech_reading(id, name, level, charging, kind));
                }
            }
            PingOutcome::DirectUsbFallback00 => {
                if let Some((level, charging)) = hidpp10_query_battery(io, 0x00, budget, cancel) {
                    seen.insert((receiver_key.clone(), 0x00));
                    let name = if primary.product.trim().is_empty() {
                        "Logitech Wireless".to_owned()
                    } else {
                        primary.product.trim().to_owned()
                    };
                    let id = format!("{}:00", primary.id("logitech"));
                    let kind = crate::wireless_vendors_ext::classify_wireless_device_kind(
                        primary.vid,
                        primary.pid,
                        &name,
                        BatterySource::LogitechHidPlusPlus,
                        &id,
                    );
                    readings.push(build_logitech_reading(id, name, level, charging, kind));
                }
            }
            PingOutcome::Hidpp20 => {
                let unit_id = hidpp_query_unit_id_io(io, slot, report_len, budget, cancel);
                let id = match unit_id {
                    Some(u) => format!(
                        "logitech:046D:UNIT:{:02X}{:02X}{:02X}{:02X}",
                        u[0], u[1], u[2], u[3]
                    ),
                    None => format!("{}:{slot:02X}", primary.id("logitech")),
                };
                if let Some((level, charging)) =
                    hidpp20_query_battery(io, slot, report_len, &id, budget, cancel)
                {
                    seen.insert((receiver_key.clone(), slot));
                    let (paired_name, reported_kind) =
                        hidpp_query_name_and_type_io(io, slot, report_len, budget, cancel);
                    let name = paired_name.unwrap_or_else(|| {
                        if primary.product.trim().is_empty() {
                            "Logitech Wireless".to_owned()
                        } else {
                            primary.product.trim().to_owned()
                        }
                    });
                    let kind = reported_kind.unwrap_or_else(|| {
                        crate::wireless_vendors_ext::classify_wireless_device_kind(
                            primary.vid,
                            primary.pid,
                            &name,
                            BatterySource::LogitechHidPlusPlus,
                            &id,
                        )
                    });
                    readings.push(build_logitech_reading(id, name, level, charging, kind));
                }
            }
        }
    }
    readings
}

/// Deduplicates Logitech readings sharing a `0x0003` Unit ID across USB cable and wireless
/// receiver, preferring known level over unknown and charging over discharging.
pub fn dedup_logitech_readings(readings: Vec<WirelessReading>) -> Vec<WirelessReading> {
    let mut by_id: HashMap<String, WirelessReading> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for item in readings {
        let key = item.id.to_ascii_lowercase();
        if let Some(existing) = by_id.get_mut(&key) {
            let item_known = item.level_percent_opt().is_some();
            let existing_known = existing.level_percent_opt().is_some();
            let replace = (item.is_charging && !existing.is_charging)
                || (item.is_charging == existing.is_charging && item_known && !existing_known);
            if replace {
                let mut next = item;
                if next.level_percent_opt().is_none() && existing_known {
                    next.level_01 = existing.level_01;
                }
                if next.device_kind == WirelessDeviceKind::Other
                    && existing.device_kind != WirelessDeviceKind::Other
                {
                    next.device_kind = existing.device_kind;
                }
                *existing = next;
            } else if existing.device_kind == WirelessDeviceKind::Other
                && item.device_kind != WirelessDeviceKind::Other
            {
                existing.device_kind = item.device_kind;
            }
        } else {
            order.push(key.clone());
            by_id.insert(key, item);
        }
    }
    order.into_iter().filter_map(|k| by_id.remove(&k)).collect()
}

struct HidppGroupPair<'a> {
    short: Option<&'a HidDevice>,
    long: Option<&'a HidDevice>,
}

pub fn probe_logitech_hidpp(devices: &[HidDevice], cancel: &AtomicBool) -> Vec<WirelessReading> {
    let budget = Budget::new(950);
    probe_logitech_hidpp_with_budget(devices, &budget, cancel)
}

pub(crate) fn probe_logitech_hidpp_with_budget(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
) -> Vec<WirelessReading> {
    let mut groups: HashMap<(u16, String), HidppGroupPair<'_>> = HashMap::new();
    let mut group_order: Vec<(u16, String)> = Vec::new();

    for device in devices {
        if hidpp_is_headset_pid(device.pid) {
            continue;
        }
        let Some(role) = logitech_hidpp_role(device) else {
            continue;
        };
        let key = logitech_collection_group_key(device);
        let entry = groups.entry(key.clone()).or_insert_with(|| {
            group_order.push(key);
            HidppGroupPair {
                short: None,
                long: None,
            }
        });
        match role {
            HidppCollectionRole::Short => {
                if entry.short.is_none() {
                    entry.short = Some(device);
                }
            }
            HidppCollectionRole::Long => {
                if entry.long.is_none() {
                    entry.long = Some(device);
                }
            }
        }
    }

    // Probe direct USB/BT devices before receivers so USB cable charging wins cleanly.
    group_order.sort_by_key(|key| {
        let pair = &groups[key];
        let dev = pair.long.or(pair.short);
        dev.is_some_and(is_logitech_receiver)
    });

    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for key in group_order {
        if budget.expired(cancel) {
            break;
        }
        let pair = &groups[&key];
        let Some(primary) = pair.long.or(pair.short) else {
            continue;
        };
        let Some(mut channel) = DualHidppChannel::open(pair.short, pair.long) else {
            continue;
        };
        let group_readings =
            probe_logitech_group_with_io(primary, &mut channel, budget, cancel, &mut seen);
        result.extend(group_readings);
    }
    dedup_logitech_readings(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn mock_hid(pid: u16, page: u16, usage: u16, len: u16, path: &str, product: &str) -> HidDevice {
        HidDevice {
            path: path.into(),
            vid: LOGITECH_VID,
            pid,
            usage_page: page,
            usage,
            input_len: len,
            output_len: len,
            feature_len: 0,
            product: product.into(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    type MockHandler = Box<dyn FnMut(&[u8]) -> Vec<Vec<u8>>>;

    struct MockHidppIo {
        has_long: bool,
        has_short: bool,
        sent: Vec<Vec<u8>>,
        handler: MockHandler,
    }

    impl HidppIo for MockHidppIo {
        fn has_long(&self) -> bool {
            self.has_long
        }

        fn has_short(&self) -> bool {
            self.has_short
        }

        fn transact(
            &mut self,
            request: &[u8],
            _timeout_ms: u32,
            cancel: &AtomicBool,
            validator: &dyn Fn(&[u8]) -> bool,
        ) -> Option<Vec<u8>> {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            self.sent.push(request.to_vec());
            let replies = (self.handler)(request);
            let mut queue: VecDeque<Vec<u8>> = replies.into();
            while let Some(pkt) = queue.pop_front() {
                if validator(&pkt) {
                    return Some(pkt);
                }
            }
            None
        }
    }

    #[test]
    fn voltage_curve_matches_solaar_spec_vectors_and_boundaries() {
        assert_eq!(logitech_voltage_to_percent(4300), 100);
        assert_eq!(logitech_voltage_to_percent(4186), 100);
        assert_eq!(logitech_voltage_to_percent(4180), 99);
        assert_eq!(logitech_voltage_to_percent(3900), 67);
        assert_eq!(logitech_voltage_to_percent(3811), 50);
        assert_eq!(logitech_voltage_to_percent(3734), 25);
        assert_eq!(logitech_voltage_to_percent(3700), 16);
        assert_eq!(logitech_voltage_to_percent(3500), 0);
        assert_eq!(logitech_voltage_to_percent(3200), 0);

        // Voltage reply validation: out-of-range rejected, charge complete -> 100% chg,
        // active charging -> unknown sentinel (-1.0) so discharge cache can overlay.
        let mut r = [0u8; 20];
        r[0] = HIDPP_LONG_REPORT;
        r[1] = 0x01;
        r[2] = 0x06;
        // 2400 mV -> reject
        r[4..6].copy_from_slice(&2400u16.to_be_bytes());
        assert_eq!(hidpp_parse_voltage_v2(&r, 0x01, 0x06), None);
        // 5001 mV -> reject
        r[4..6].copy_from_slice(&5001u16.to_be_bytes());
        assert_eq!(hidpp_parse_voltage_v2(&r, 0x01, 0x06), None);
        // 3900 mV discharging -> 67%
        r[4..6].copy_from_slice(&3900u16.to_be_bytes());
        r[6] = 0x00;
        assert_eq!(
            hidpp_parse_voltage_v2(&r, 0x01, 0x06),
            Some((0.67, false, 3900))
        );
        // 4200 mV charging (not complete, flags=0x80) -> -1.0 sentinel, charging=true
        r[4..6].copy_from_slice(&4200u16.to_be_bytes());
        r[6] = 0x80;
        assert_eq!(
            hidpp_parse_voltage_v2(&r, 0x01, 0x06),
            Some((-1.0, true, 4200))
        );
        // ChargeComplete (flags=0x81) -> 100%, charging=true
        r[6] = 0x81;
        assert_eq!(
            hidpp_parse_voltage_v2(&r, 0x01, 0x06),
            Some((1.0, true, 4200))
        );
        // Wrong echo / short frame -> reject
        assert_eq!(hidpp_parse_voltage_v2(&r, 0x02, 0x06), None);
        assert_eq!(hidpp_parse_voltage_v2(&r[..6], 0x01, 0x06), None);
    }

    #[test]
    fn feature_1000_handles_mx_ergo_full_and_unknown_charging_level() {
        // Spec vector: 11 01 05 0A 00 00 03 -> 100%, charging=true
        let mut r = [0u8; 20];
        r[..7].copy_from_slice(&[0x11, 0x01, 0x05, 0x0A, 0x00, 0x00, 0x03]);
        assert_eq!(hidpp_parse_status_v2(&r, 0x01, 0x05), Some((1.0, true)));

        // level=0, status=1 (recharging) -> unknown level sentinel (-1.0), charging=true
        r[6] = 0x01;
        assert_eq!(hidpp_parse_status_v2(&r, 0x01, 0x05), Some((-1.0, true)));

        // level=0, status=0 (discharging) -> None
        r[6] = 0x00;
        assert_eq!(hidpp_parse_status_v2(&r, 0x01, 0x05), None);

        // level=101 -> None
        r[4] = 101;
        assert_eq!(hidpp_parse_status_v2(&r, 0x01, 0x05), None);

        // Wrong echo / short frame
        r[4] = 50;
        assert_eq!(hidpp_parse_status_v2(&r, 0x02, 0x05), None);
        assert_eq!(hidpp_parse_status_v2(&r[..6], 0x01, 0x05), None);
    }

    #[test]
    fn hidpp10_mileage_and_status_spec_vectors() {
        // Spec vector: 10 01 81 0D 4B 00 50 -> 75%, charging=true
        let mileage = [0x10, 0x01, 0x81, 0x0D, 0x4B, 0x00, 0x50];
        assert_eq!(hidpp10_parse_mileage(&mileage, 0x01), Some((0.75, true)));
        // 0x90 charging bit also charging
        let mileage90 = [0x10, 0x01, 0x81, 0x0D, 0x64, 0x00, 0x90];
        assert_eq!(hidpp10_parse_mileage(&mileage90, 0x01), Some((1.0, true)));
        // Discharging
        let mileage_dis = [0x10, 0x01, 0x81, 0x0D, 0x01, 0x00, 0x30];
        assert_eq!(
            hidpp10_parse_mileage(&mileage_dis, 0x01),
            Some((0.01, false))
        );
        // Invalid 0% / 101% / wrong reg / short
        assert_eq!(
            hidpp10_parse_mileage(&[0x10, 0x01, 0x81, 0x0D, 0x00, 0x00, 0x00], 0x01),
            None
        );
        assert_eq!(
            hidpp10_parse_mileage(&[0x10, 0x01, 0x81, 0x0D, 0x65, 0x00, 0x00], 0x01),
            None
        );
        assert_eq!(
            hidpp10_parse_mileage(&[0x10, 0x01, 0x81, 0x07, 0x4B, 0x00, 0x50], 0x01),
            None
        );
        assert_eq!(hidpp10_parse_mileage(&mileage[..6], 0x01), None);

        // Register 0x07 grades: 7->90, 5->50, 3->20, 1->5; charging on (p1&0x21)==0x21 or 0x22
        assert_eq!(
            hidpp10_parse_status(&[0x10, 0x00, 0x81, 0x07, 7, 0x21, 0], 0x00),
            Some((0.90, true))
        );
        assert_eq!(
            hidpp10_parse_status(&[0x10, 0x00, 0x81, 0x07, 5, 0x22, 0], 0x00),
            Some((0.50, true))
        );
        assert_eq!(
            hidpp10_parse_status(&[0x10, 0x00, 0x81, 0x07, 3, 0x00, 0], 0x00),
            Some((0.20, false))
        );
        assert_eq!(
            hidpp10_parse_status(&[0x10, 0x00, 0x81, 0x07, 1, 0x20, 0], 0x00),
            Some((0.05, false))
        );
        assert_eq!(
            hidpp10_parse_status(&[0x10, 0x00, 0x81, 0x07, 4, 0x00, 0], 0x00),
            None
        );
    }

    #[test]
    fn matching_handles_superstrike_webcams_and_group_keys() {
        // Webcams 0800..=09FF must NEVER match
        let webcam = mock_hid(0x0825, 0xFF00, 0x0002, 20, "", "C270");
        assert!(!logitech_hidpp_matches(&webcam));
        let webcam_hi = mock_hid(0x09FF, 0xFF00, 0x0001, 7, "", "Webcam");
        assert!(!logitech_hidpp_matches(&webcam_hi));

        // PRO X2/X3 Superstrike FF43:0301/0302 match
        let rx_short = mock_hid(0xC54F, 0xFF43, 0x0301, 7, "", "PRO X2 Receiver");
        let rx_long = mock_hid(0xC54F, 0xFF43, 0x0302, 20, "", "PRO X2 Receiver");
        let usb_long = mock_hid(0xC0A9, 0xFF43, 0x0302, 20, "", "PRO X2");
        assert_eq!(
            logitech_hidpp_role(&rx_short),
            Some(HidppCollectionRole::Short)
        );
        assert_eq!(
            logitech_hidpp_role(&rx_long),
            Some(HidppCollectionRole::Long)
        );
        assert_eq!(
            logitech_hidpp_role(&usb_long),
            Some(HidppCollectionRole::Long)
        );

        // Headsets on FF43:0202 or 000C are NOT matched here
        let headset = mock_hid(0x0AB5, 0xFF43, 0x0202, 20, "", "G733");
        assert!(!logitech_hidpp_matches(&headset));
        let non_superstrike_ff43 = mock_hid(0xC547, 0xFF43, 0x0302, 20, "", "Other");
        assert!(!logitech_hidpp_matches(&non_superstrike_ff43));

        // Group key strips trailing &xxxx from # segment 2 so short + long pair up
        let col1 = mock_hid(
            0xC52B,
            0xFF00,
            0x0001,
            7,
            r"\\?\hid#vid_046d&pid_c52b&mi_02&col01#8&1234abcd&0&0000#{4d1e55b2}",
            "USB Receiver",
        );
        let col2 = mock_hid(
            0xC52B,
            0xFF00,
            0x0002,
            20,
            r"\\?\hid#vid_046d&pid_c52b&mi_02&col02#8&1234abcd&0&0001#{4d1e55b2}",
            "USB Receiver",
        );
        let other_rx = mock_hid(
            0xC52B,
            0xFF00,
            0x0002,
            20,
            r"\\?\hid#vid_046d&pid_c52b&mi_02&col02#8&9999eeee&0&0001#{4d1e55b2}",
            "USB Receiver",
        );
        assert_eq!(
            logitech_collection_group_key(&col1),
            logitech_collection_group_key(&col2)
        );
        assert_ne!(
            logitech_collection_group_key(&col1),
            logitech_collection_group_key(&other_rx)
        );
    }

    #[test]
    fn receiver_state_machine_early_exits_offline_slots_rotates_sw_id_and_dedups_unit_id() {
        let rx = mock_hid(
            0xC548,
            0xFF00,
            0x0002,
            20,
            r"\\?\hid#vid_046d&pid_c548&mi_02&col02#8&1111&0&0001#{4d1e55b2}",
            "Logi Bolt Receiver",
        );
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(2000);
        let mut seen = HashSet::new();

        let mut io = MockHidppIo {
            has_long: true,
            has_short: true,
            sent: Vec::new(),
            handler: Box::new(|req: &[u8]| {
                let idx = req[1];
                let feat = req[2];
                let fn_sw = req[3];
                let sw = fn_sw & 0x0F;
                let func = fn_sw >> 4;
                // Slot 1: offline -> 7-byte short error 0x8F with err=0x09!
                if idx == 1 {
                    return vec![vec![0x10, idx, 0x8F, feat, fn_sw, 0x09, 0x00]];
                }
                // Slot 2: MX Keys (Keyboard, Unit ID DE AD BE EF, 0x1004 = 83%)
                if idx == 2 {
                    let stale_sw = if sw == 0x0A { 0x0B } else { 0x0A };
                    let stale_pkt = vec![
                        0x11,
                        idx,
                        feat,
                        (func << 4) | stale_sw,
                        0x99,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ];
                    if feat == 0x00 && func == 0x01 {
                        // Ping reply (HID++ 4.5) preceded by a stale sw_id packet that must be ignored
                        let mut r = vec![0u8; 20];
                        r[..7].copy_from_slice(&[0x11, idx, 0x00, fn_sw, 0x04, 0x05, 0xAA]);
                        return vec![stale_pkt, r];
                    }
                    if feat == 0x00 && func == 0x00 {
                        let target = u16::from_be_bytes([req[4], req[5]]);
                        let resolved = match target {
                            0x0003 => 0x02,
                            0x1004 => 0x05,
                            0x0005 => 0x03,
                            _ => 0x00,
                        };
                        let mut r = vec![0u8; 20];
                        r[..5].copy_from_slice(&[0x11, idx, 0x00, fn_sw, resolved]);
                        return vec![r];
                    }
                    if feat == 0x02 && func == 0x00 {
                        let mut r = vec![0u8; 20];
                        r[..9].copy_from_slice(&[
                            0x11, idx, 0x02, fn_sw, 0x01, 0xDE, 0xAD, 0xBE, 0xEF,
                        ]);
                        return vec![r];
                    }
                    if feat == 0x05 && func == 0x01 {
                        let mut r = vec![0u8; 20];
                        r[..7].copy_from_slice(&[0x11, idx, 0x05, fn_sw, 83, 0x00, 0x00]);
                        return vec![r];
                    }
                    if feat == 0x03 && func == 0x00 {
                        let mut r = vec![0u8; 20];
                        r[..5].copy_from_slice(&[0x11, idx, 0x03, fn_sw, 7]);
                        return vec![r];
                    }
                    if feat == 0x03 && func == 0x01 {
                        let mut r = vec![0u8; 20];
                        r[..4].copy_from_slice(&[0x11, idx, 0x03, fn_sw]);
                        r[4..11].copy_from_slice(b"MX Keys");
                        return vec![r];
                    }
                    if feat == 0x03 && func == 0x02 {
                        let mut r = vec![0u8; 20];
                        r[..5].copy_from_slice(&[0x11, idx, 0x03, fn_sw, 0x00]); // Keyboard
                        return vec![r];
                    }
                }
                // Slots 3..6: offline
                vec![vec![0x10, idx, 0x8F, feat, fn_sw, 0x09, 0x00]]
            }),
        };

        let readings = probe_logitech_group_with_io(&rx, &mut io, &budget, &cancel, &mut seen);
        assert_eq!(readings.len(), 1);
        assert_eq!(readings[0].id, "logitech:046D:UNIT:DEADBEEF");
        assert_eq!(readings[0].name, "MX Keys");
        assert_eq!(readings[0].level_percent(), 83);
        assert!(!readings[0].is_charging);
        assert_eq!(readings[0].device_kind, WirelessDeviceKind::Keyboard);

        // Slot 1 received ONLY the 1 ping request and stopped immediately on 0x09!
        let slot1_reqs = io.sent.iter().filter(|p| p[1] == 1).count();
        assert_eq!(slot1_reqs, 1);

        // Verify sw_id rotated across requests (more than one distinct low nibble in 0x0A..=0x0F).
        let sw_ids: HashSet<u8> = io.sent.iter().map(|p| p[3] & 0x0F).collect();
        assert!(sw_ids.len() >= 2);
        assert!(sw_ids.iter().all(|&s| (0x0A..=0x0F).contains(&s)));

        // Cable+receiver Unit ID dedup prefers charging USB reading over discharging receiver.
        let mut cable_reading = readings[0].clone();
        cable_reading.is_charging = true;
        cable_reading.level_01 = 0.85;
        let deduped = dedup_logitech_readings(vec![readings[0].clone(), cable_reading]);
        assert_eq!(deduped.len(), 1);
        assert!(deduped[0].is_charging);
        assert_eq!(deduped[0].level_percent(), 85);
    }

    #[test]
    fn direct_usb_g700_falls_back_from_ff_error_08_to_hidpp10_idx_00() {
        let g700 = mock_hid(
            0xC06B,
            0xFF00,
            0x0001,
            7,
            r"\\?\hid#vid_046d&pid_c06b#7&2222&0&0000#{4d1e55b2}",
            "G700 Laser Mouse",
        );
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(2000);
        let mut seen = HashSet::new();

        let mut io = MockHidppIo {
            has_long: false,
            has_short: true,
            sent: Vec::new(),
            handler: Box::new(|req: &[u8]| {
                if req[1] == 0xFF && req[2] == 0x00 {
                    // Error 0x08 -> direct USB fallback to idx 0x00
                    return vec![vec![0x10, 0xFF, 0x8F, req[2], req[3], 0x08, 0x00]];
                }
                if req[0] == 0x10 && req[1] == 0x00 && req[2] == 0x81 && req[3] == 0x0D {
                    return vec![vec![0x10, 0x00, 0x81, 0x0D, 0x4B, 0x00, 0x50]];
                }
                vec![]
            }),
        };

        let readings = probe_logitech_group_with_io(&g700, &mut io, &budget, &cancel, &mut seen);
        assert_eq!(readings.len(), 1);
        assert_eq!(readings[0].level_percent(), 75);
        assert!(readings[0].is_charging);
        assert_eq!(readings[0].name, "G700 Laser Mouse");
    }

    #[test]
    fn voltage_charging_retains_prior_discharge_percent_and_avoids_inflated_reading() {
        let key = "logitech:046D:UNIT:11223344";
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(2000);
        let mut phase = 0u8;

        let make_io = |p: u8| MockHidppIo {
            has_long: true,
            has_short: true,
            sent: Vec::new(),
            handler: Box::new(move |req: &[u8]| {
                let idx = req[1];
                let feat = req[2];
                let fn_sw = req[3];
                if feat == 0x00 {
                    let target = u16::from_be_bytes([req[4], req[5]]);
                    let resolved = if target == 0x1001 { 0x08 } else { 0x00 };
                    let mut r = vec![0u8; 20];
                    r[..5].copy_from_slice(&[0x11, idx, 0x00, fn_sw, resolved]);
                    return vec![r];
                }
                if feat == 0x08 {
                    let mut r = vec![0u8; 20];
                    r[..4].copy_from_slice(&[0x11, idx, 0x08, fn_sw]);
                    match p {
                        0 => {
                            // Discharging at 3811 mV -> 50%
                            r[4..6].copy_from_slice(&3811u16.to_be_bytes());
                            r[6] = 0x00;
                        }
                        1 => {
                            // Plugged in charging at 4200 mV -> must keep 50%, NOT jump to 100%!
                            r[4..6].copy_from_slice(&4200u16.to_be_bytes());
                            r[6] = 0x80;
                        }
                        _ => {
                            // ChargeComplete -> 100%, charging=true
                            r[4..6].copy_from_slice(&4200u16.to_be_bytes());
                            r[6] = 0x81;
                        }
                    }
                    return vec![r];
                }
                vec![]
            }),
        };

        let mut io0 = make_io(phase);
        assert_eq!(
            hidpp20_query_battery(&mut io0, 0x01, 20, key, &budget, &cancel),
            Some((0.50, false))
        );
        phase = 1;
        let mut io1 = make_io(phase);
        assert_eq!(
            hidpp20_query_battery(&mut io1, 0x01, 20, key, &budget, &cancel),
            Some((0.50, true))
        );
        phase = 2;
        let mut io2 = make_io(phase);
        assert_eq!(
            hidpp20_query_battery(&mut io2, 0x01, 20, key, &budget, &cancel),
            Some((1.0, true))
        );

        // Unseen device charging without prior discharge sample -> unknown level (-1.0, charging=true)
        let mut io_unseen = make_io(1);
        assert_eq!(
            hidpp20_query_battery(
                &mut io_unseen,
                0x01,
                20,
                "logitech:046D:UNIT:99887766",
                &budget,
                &cancel
            ),
            Some((-1.0, true))
        );
    }

    #[test]
    fn wire_31_ping_zero_byte_err_04_receiver_08_and_c0a9_no_hidpp10_fallback() {
        let budget = Budget::new(2000);
        let cancel = AtomicBool::new(false);

        // Ping reply with 0x00 at reply[6] (instead of 0xAA) is accepted per wire §3.1.
        let mut io_zero_ping = MockHidppIo {
            has_long: true,
            has_short: true,
            sent: Vec::new(),
            handler: Box::new(|req: &[u8]| {
                let mut r = vec![0u8; 20];
                r[..7].copy_from_slice(&[0x11, req[1], 0x00, req[3], 0x04, 0x02, 0x00]);
                vec![r]
            }),
        };
        assert_eq!(
            hidpp_ping_slot(&mut io_zero_ping, 0xC548, 0x01, true, &budget, &cancel),
            PingOutcome::Hidpp20
        );

        // Error 0x04 -> Offline; receiver error 0x08 -> Offline; C0A9 error 0x08 -> Offline (no idx 0 fallback)
        for (err_code, pid, is_rx, idx) in [
            (0x04u8, 0xC548u16, true, 0x02u8),
            (0x08, 0xC548, true, 0x03),
            (0x08, HIDPP_SUPERSTRIKE_USB_PID, false, 0xFF),
        ] {
            let mut io_err = MockHidppIo {
                has_long: true,
                has_short: true,
                sent: Vec::new(),
                handler: Box::new(move |req: &[u8]| {
                    vec![vec![0x10, req[1], 0x8F, req[2], req[3], err_code, 0x00]]
                }),
            };
            assert_eq!(
                hidpp_ping_slot(&mut io_err, pid, idx, is_rx, &budget, &cancel),
                PingOutcome::Offline
            );
        }
    }
}
