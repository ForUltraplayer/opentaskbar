#![allow(clippy::undocumented_unsafe_blocks)]
//! Additional USB/HID, HidBatt, XboxGIP, and IPC wireless audio battery readers (group 3):
//! - QCY H3 Pro USB mode (`3654:4A55`): Windows `HidBatt` `GUID_DEVINTERFACE_BATTERY`
//!   IOCTLs strictly filtered to `vid_3654&pid_4a55` and gated on USB presence.
//! - Xbox Wireless Headset (`045E:0B17`): `\\.\XboxGIP` overlapped bounded reader gated on
//!   present `VID_045E&PID_0B17` PnP node (`GIP_REENUMERATE` + Announce `0x02` + Status `0x03`).
//! - Skullcandy PLYR (`34F0:3210`) & Crusher PLYR 720 (`34F0:5310`): `0xFF13` 62 B Airoha
//!   RACE `0x0CD6` with baseline stale-snapshot rejection.
//! - BlueCaster Connected Headphones: passive Windows named-pipe IPC (`\\.\pipe\bluecaster-*`
//!   and `\\.\pipe\a2dpwb-*`) using non-blocking `PeekNamedPipe` reads.

use crate::wireless_battery::vendors::*;

pub const QCY_H3_PRO_VID: u16 = 0x3654;
pub const QCY_H3_PRO_PID: u16 = 0x4A55;
pub const XBOX_AUDIO_VID: u16 = 0x045E;
pub const XBOX_WIRELESS_HEADSET_PID: u16 = 0x0B17;
pub const SKULLCANDY_VID: u16 = 0x34F0;
pub const SKULLCANDY_PLYR_PID: u16 = 0x3210;
pub const SKULLCANDY_CRUSHER_PLYR_720_PID: u16 = 0x5310;

const GUID_DEVINTERFACE_BATTERY: Guid = Guid {
    data1: 0x7263_1E54,
    data2: 0x78A4,
    data3: 0x11D0,
    data4: [0xBC, 0xF7, 0x00, 0xAA, 0x00, 0xB7, 0xB3, 0x2A],
};

const IOCTL_BATTERY_QUERY_TAG: u32 = 0x0029_4040;
const IOCTL_BATTERY_QUERY_INFORMATION: u32 = 0x0029_4044;
const IOCTL_BATTERY_QUERY_STATUS: u32 = 0x0029_404C;
const BATTERY_CHARGING_FLAG: u32 = 0x0000_0004;
const GIP_REENUMERATE_IOCTL: u32 = 0x4000_1CD0;

const FILE_WRITE_DATA_FLAG: u32 = 0x0000_0002;
const SECURITY_SQOS_PRESENT_FLAG: u32 = 0x0010_0000;
const SECURITY_IDENTIFICATION_FLAG: u32 = 0x0001_0000;
const BLUECASTER_MAX_FRAME_LEN: usize = 4 * 1024 * 1024;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn PeekNamedPipe(
        named_pipe: Handle,
        buffer: *mut c_void,
        buffer_size: u32,
        bytes_read: *mut u32,
        total_bytes_avail: *mut u32,
        bytes_left_this_message: *mut u32,
    ) -> i32;
}

#[repr(C)]
struct BatteryQueryInformation {
    battery_tag: u32,
    information_level: u32,
    at_rate: i32,
}

#[repr(C)]
struct BatteryInformation {
    capabilities: u32,
    technology: u8,
    reserved: [u8; 3],
    chemistry: [u8; 4],
    designed_capacity: u32,
    full_charged_capacity: u32,
    default_alert1: u32,
    default_alert2: u32,
    critical_bias: u32,
    cycle_count: u32,
}

#[repr(C)]
struct BatteryWaitStatus {
    battery_tag: u32,
    timeout: u32,
    power_state: u32,
    low_capacity: u32,
    high_capacity: u32,
}

#[repr(C)]
struct BatteryStatus {
    power_state: u32,
    capacity: u32,
    voltage: u32,
    rate: i32,
}

pub fn is_skullcandy_audio_pid(vid: u16, pid: u16) -> bool {
    vid == SKULLCANDY_VID && matches!(pid, SKULLCANDY_PLYR_PID | SKULLCANDY_CRUSHER_PLYR_720_PID)
}

pub fn is_misc_usb3_hid_pid(vid: u16, pid: u16) -> bool {
    is_skullcandy_audio_pid(vid, pid) || (vid == QCY_H3_PRO_VID && pid == QCY_H3_PRO_PID)
}

/// Exact collection gate shared between runtime probing and `--dump-wireless-hid`.
pub fn misc_usb3_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    if d.vid == QCY_H3_PRO_VID && d.pid == QCY_H3_PRO_PID {
        return Ok("qcy_hidbatt_trigger");
    }
    if is_skullcandy_audio_pid(d.vid, d.pid) {
        if d.usage_page != 0xFF13 {
            return Err("usage_page_or_usage");
        }
        if d.input_len != 62 || d.output_len != 62 {
            return Err("report_length");
        }
        return Ok("skullcandy_race62");
    }
    Err("pid")
}

// ---------------------------------------------------------------------------
// 1. QCY H3 Pro (`3654:4A55`) HidBatt pure math
// ---------------------------------------------------------------------------

/// Computes `(percent, charging)` from Windows `BATTERY_INFORMATION` & `BATTERY_STATUS`.
pub fn parse_hidbatt_status(
    capacity: u32,
    full_charged_capacity: u32,
    power_state: u32,
) -> Option<(u8, bool)> {
    if full_charged_capacity == 0 || full_charged_capacity == u32::MAX || capacity == u32::MAX {
        return None;
    }
    let pct = ((u64::from(capacity) * 100 + u64::from(full_charged_capacity) / 2)
        / u64::from(full_charged_capacity))
    .min(100) as u8;
    let charging = (power_state & BATTERY_CHARGING_FLAG) != 0;
    Some((pct, charging))
}

// ---------------------------------------------------------------------------
// 2. Xbox Wireless Headset (`045E:0B17`) `\\.\XboxGIP` pure parsers
// ---------------------------------------------------------------------------

/// Parses an XboxGIP Announce (`cmd == 0x02`) message; returns `Some(device_id)` when
/// `(vid, pid) == (0x045E, 0x0B17)`.
pub fn parse_xbox_gip_announce(msg: &[u8]) -> Option<u64> {
    if msg.len() < 32 || msg[8] != 0x02 {
        return None;
    }
    let device_id = u64::from_le_bytes(msg[..8].try_into().ok()?);
    let payload = &msg[20..];
    let vid = u16::from_le_bytes([payload[8], payload[9]]);
    let pid = u16::from_le_bytes([payload[10], payload[11]]);
    (vid == XBOX_AUDIO_VID && pid == XBOX_WIRELESS_HEADSET_PID).then_some(device_id)
}

/// Parses an XboxGIP Status (`cmd == 0x03`) message for `expected_device_id`.
/// Returns coarse percentage (`25 | 50 | 75 | 100`) when connected and battery is present.
pub fn parse_xbox_gip_status(msg: &[u8], expected_device_id: u64) -> Option<u8> {
    if msg.len() < 21 || msg[8] != 0x03 {
        return None;
    }
    let device_id = u64::from_le_bytes(msg[..8].try_into().ok()?);
    if device_id != expected_device_id {
        return None;
    }
    let status = msg[20];
    if (status & 0x80) == 0 || (status & 0x0C) == 0 {
        return None;
    }
    let pct = match status & 0x03 {
        0 => 25,
        1 => 50,
        2 => 75,
        _ => 100,
    };
    Some(pct)
}

// ---------------------------------------------------------------------------
// 3. Skullcandy PLYR (`34F0:3210` / `5310`) RACE `0x0CD6` parser
// ---------------------------------------------------------------------------

/// Parses a Skullcandy PLYR / Crusher PLYR 720 62-byte Input Report `0x07` or raw RACE
/// slice starting at `0x05`, scanning for `type == 0x5D && opcode == 0x0CD6`.
pub fn parse_skullcandy_race_reply(raw: &[u8]) -> Option<u8> {
    let slice = if raw.first().copied() == Some(0x07) {
        if raw.len() < 4 || raw[2] != 0x80 {
            return None;
        }
        let frag_len = usize::from(raw[1]);
        if frag_len == 0 || 3 + frag_len > raw.len() {
            return None;
        }
        &raw[3..3 + frag_len]
    } else if raw.first().copied() == Some(0x05) {
        raw
    } else {
        return None;
    };

    let mut i = 0usize;
    while i + 6 <= slice.len() {
        if slice[i] != 0x05 {
            i += 1;
            continue;
        }
        let msg_type = slice[i + 1];
        let body_len = usize::from(u16::from_le_bytes([slice[i + 2], slice[i + 3]]));
        let total = 4 + body_len;
        if total < 6 || i + total > slice.len() {
            i += 1;
            continue;
        }
        let opcode = u16::from_le_bytes([slice[i + 4], slice[i + 5]]);
        if msg_type == 0x5D && opcode == 0x0CD6 && body_len >= 5 {
            let payload = &slice[i + 6..i + total];
            if payload[0] == 0x00 && payload[1] == 0x00 && payload[2] <= 100 {
                return Some(payload[2]);
            }
        }
        i += total;
    }
    None
}

// ---------------------------------------------------------------------------
// 4. BlueCaster Named Pipe IPC pure framing & snapshot parser
// ---------------------------------------------------------------------------

pub fn encode_bluecaster_frame(json: &str) -> Vec<u8> {
    let bytes = json.as_bytes();
    let mut out = Vec::with_capacity(4 + bytes.len());
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
    out
}

pub fn build_bluecaster_hello_frame() -> Vec<u8> {
    encode_bluecaster_frame(r#"{"type":"hello","protocol":1,"client":"opentaskbar/1.0"}"#)
}

/// Deduplicates discovered BlueCaster pipes: skips `a2dpwb-<sid>` whenever `bluecaster-<sid>`
/// is also present.
pub fn filter_bluecaster_pipe_names(names: &[String]) -> Vec<String> {
    let mut bluecaster_sids: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for name in names {
        let lower = name.to_ascii_lowercase();
        if let Some(sid) = lower.strip_prefix("bluecaster-") {
            bluecaster_sids.insert(sid.to_owned());
            out.push(name.clone());
        }
    }
    for name in names {
        let lower = name.to_ascii_lowercase();
        if let Some(sid) = lower.strip_prefix("a2dpwb-")
            && !bluecaster_sids.contains(sid)
        {
            out.push(name.clone());
        }
    }
    out
}

/// Parses a BlueCaster JSON `snapshot` message. Reads strictly `state.stream.battery`
/// (ignoring `settings.battery_low_percent`) and strips any `" | <codec>"` suffix from
/// `state.stream.profile`.
pub fn parse_bluecaster_snapshot(json_bytes: &[u8]) -> Option<(String, u8)> {
    let val: serde_json::Value = serde_json::from_slice(json_bytes).ok()?;
    if val.get("type").and_then(serde_json::Value::as_str) != Some("snapshot") {
        return None;
    }
    let stream = val.get("state")?.get("stream")?.as_object()?;
    let battery_u64 = stream.get("battery")?.as_u64()?;
    if battery_u64 > 100 {
        return None;
    }
    let raw_profile = stream
        .get("profile")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .trim();
    let name = raw_profile
        .split_once(" | ")
        .map_or(raw_profile, |(head, _)| head)
        .trim();
    let display = if name.is_empty() {
        "Bluetooth headset".to_owned()
    } else {
        name.to_owned()
    };
    Some((display, battery_u64 as u8))
}

// ---------------------------------------------------------------------------
// Live probing (strictly gated, zero I/O when absent)
// ---------------------------------------------------------------------------

fn sleep_cancellable(ms: u64, cancel: &AtomicBool, budget: &Budget) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if budget.expired(cancel) {
            return false;
        }
        let step = end
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(15) as u32;
        if step > 0 {
            unsafe { Sleep(step) };
        }
    }
    !budget.expired(cancel)
}

fn query_qcy_hidbatt_device(path: &str) -> Option<(u8, bool)> {
    use windows_sys::Win32::System::IO::DeviceIoControl;

    let path_w = wide(path);
    let raw = unsafe {
        CreateFileW(
            path_w.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            0,
        )
    };
    let handle = OwnedHandle::new(raw)?;

    let mut wait_ms_in = 0u32;
    let mut tag = 0u32;
    let mut returned = 0u32;
    let ok_tag = unsafe {
        DeviceIoControl(
            handle.raw() as *mut c_void,
            IOCTL_BATTERY_QUERY_TAG,
            (&raw mut wait_ms_in).cast(),
            size_of::<u32>() as u32,
            (&raw mut tag).cast(),
            size_of::<u32>() as u32,
            &raw mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok_tag == 0 || tag == 0 {
        return None;
    }

    let query_info = BatteryQueryInformation {
        battery_tag: tag,
        information_level: 0,
        at_rate: 0,
    };
    let mut info: BatteryInformation = unsafe { std::mem::zeroed() };
    let ok_info = unsafe {
        DeviceIoControl(
            handle.raw() as *mut c_void,
            IOCTL_BATTERY_QUERY_INFORMATION,
            (&raw const query_info).cast(),
            size_of::<BatteryQueryInformation>() as u32,
            (&raw mut info).cast(),
            size_of::<BatteryInformation>() as u32,
            &raw mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok_info == 0 {
        return None;
    }

    let wait_status = BatteryWaitStatus {
        battery_tag: tag,
        timeout: 0,
        power_state: 0,
        low_capacity: 0,
        high_capacity: 0,
    };
    let mut status: BatteryStatus = unsafe { std::mem::zeroed() };
    let ok_status = unsafe {
        DeviceIoControl(
            handle.raw() as *mut c_void,
            IOCTL_BATTERY_QUERY_STATUS,
            (&raw const wait_status).cast(),
            size_of::<BatteryWaitStatus>() as u32,
            (&raw mut status).cast(),
            size_of::<BatteryStatus>() as u32,
            &raw mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok_status == 0 {
        return None;
    }
    parse_hidbatt_status(
        status.capacity,
        info.full_charged_capacity,
        status.power_state,
    )
}

fn probe_qcy_h3_pro_hidbatt(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    if budget.expired(cancel)
        || policy.is_vid_disabled(QCY_H3_PRO_VID, "QCY")
        || policy.has_disabled_token("qcy")
    {
        return;
    }
    if !devices
        .iter()
        .any(|d| d.vid == QCY_H3_PRO_VID && d.pid == QCY_H3_PRO_PID)
    {
        return;
    }
    let batt_guid = GUID_DEVINTERFACE_BATTERY;
    let set = unsafe {
        SetupDiGetClassDevsW(
            &raw const batt_guid,
            std::ptr::null(),
            0,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    };
    if invalid(set) {
        return;
    }
    for index in 0..32u32 {
        if budget.expired(cancel) {
            break;
        }
        let mut ifdata: SpDeviceInterfaceData = unsafe { std::mem::zeroed() };
        ifdata.cb_size = size_of::<SpDeviceInterfaceData>() as u32;
        if unsafe {
            SetupDiEnumDeviceInterfaces(
                set,
                std::ptr::null(),
                &raw const batt_guid,
                index,
                &raw mut ifdata,
            )
        } == 0
        {
            break;
        }
        let mut req_size = 0u32;
        unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                set,
                &raw mut ifdata,
                std::ptr::null_mut(),
                0,
                &raw mut req_size,
                std::ptr::null_mut(),
            );
        }
        if !(8..=4096).contains(&req_size) {
            continue;
        }
        let mut buf = vec![0u8; req_size as usize];
        let cb_detail: u32 = if size_of::<usize>() == 8 { 8 } else { 6 };
        buf[..4].copy_from_slice(&cb_detail.to_le_bytes());
        if unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                set,
                &raw mut ifdata,
                buf.as_mut_ptr(),
                req_size,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0
        {
            continue;
        }
        let path = utf16_from_detail(&buf);
        if !path.to_ascii_lowercase().contains("vid_3654&pid_4a55") {
            continue;
        }
        if let Some((level, charging)) = query_qcy_hidbatt_device(&path) {
            let id = build_device_id("qcy", QCY_H3_PRO_VID, QCY_H3_PRO_PID, "", &path);
            emit(reading_with_meta(
                id,
                "QCY H3 Pro".to_owned(),
                percent_01(i32::from(level)),
                true,
                charging,
                BatterySource::StandardHid,
                WirelessDeviceKind::Headphones,
                None,
            ));
            break;
        }
    }
    unsafe { SetupDiDestroyDeviceInfoList(set) };
}

fn is_xbox_headset_pnp_present() -> bool {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        DIGCF_ALLCLASSES, DIGCF_PRESENT, SP_DEVINFO_DATA, SetupDiDestroyDeviceInfoList,
        SetupDiEnumDeviceInfo, SetupDiGetClassDevsW, SetupDiGetDeviceInstanceIdW,
    };

    for enumerator in ["USB", "XBOXGIP"] {
        let enum_w = wide(enumerator);
        let set = unsafe {
            SetupDiGetClassDevsW(
                std::ptr::null(),
                enum_w.as_ptr(),
                std::ptr::null_mut(),
                DIGCF_PRESENT | DIGCF_ALLCLASSES,
            )
        };
        if invalid(set) {
            continue;
        }
        let mut found = false;
        let mut index = 0u32;
        while index < 256 {
            let mut info: SP_DEVINFO_DATA = unsafe { std::mem::zeroed() };
            info.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
            if unsafe { SetupDiEnumDeviceInfo(set, index, &raw mut info) } == 0 {
                break;
            }
            index += 1;
            let mut id_buf = [0u16; 260];
            if unsafe {
                SetupDiGetDeviceInstanceIdW(
                    set,
                    &raw const info,
                    id_buf.as_mut_ptr(),
                    id_buf.len() as u32,
                    std::ptr::null_mut(),
                )
            } == 0
            {
                continue;
            }
            let nul = id_buf.iter().position(|&c| c == 0).unwrap_or(id_buf.len());
            let upper = String::from_utf16_lossy(&id_buf[..nul]).to_ascii_uppercase();
            if upper.contains("VID_045E&PID_0B17") {
                found = true;
                break;
            }
        }
        unsafe { SetupDiDestroyDeviceInfoList(set) };
        if found {
            return true;
        }
    }
    false
}

fn probe_xbox_headset_gip(
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    use windows_sys::Win32::System::IO::DeviceIoControl;

    if budget.expired(cancel)
        || budget.remaining_ms() < 120
        || policy.has_disabled_token("xbox")
        || policy.has_disabled_token("microsoft")
    {
        return;
    }
    if !is_xbox_headset_pnp_present() {
        return;
    }
    let path_w = wide(r"\\.\XboxGIP");
    let raw = unsafe {
        CreateFileW(
            path_w.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            0,
        )
    };
    let Some(handle) = OwnedHandle::new(raw) else {
        return;
    };
    // The re-enumeration IOCTL has no input or output payload, but it still
    // needs an event and OVERLAPPED owner on this asynchronous handle. The
    // shared helper bounds its wait and transfers an incomplete IRP to the
    // common reaper instead of falling back to an unbounded synchronous call.
    let Some(operation) = new_pending_io_operation(&handle, 0) else {
        return;
    };
    let io_timeout = budget.remaining_ms().min(120);
    if !run_pending_io_without_output(&handle, operation, io_timeout, |operation| unsafe {
        DeviceIoControl(
            handle.raw() as *mut c_void,
            GIP_REENUMERATE_IOCTL,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            (&raw mut operation.overlapped).cast(),
        )
    }) {
        return;
    }

    let deadline =
        Instant::now() + Duration::from_millis(u64::from(budget.remaining_ms().min(320)));
    let mut buf = vec![0u8; 4096];
    let mut headset_dev_id: Option<u64> = None;
    let mut pending_statuses: Vec<(u64, u8)> = Vec::new();

    for _ in 0..24u8 {
        if Instant::now() >= deadline || budget.expired(cancel) {
            break;
        }
        let slice_ms = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(80) as u32;
        if slice_ms < 20 {
            break;
        }
        let Some(n) = overlapped_io(&handle, false, slice_ms, &[], Some(&mut buf)) else {
            break;
        };
        if n < 21 {
            continue;
        }
        let msg = &buf[..n];
        if let Some(dev_id) = parse_xbox_gip_announce(msg) {
            headset_dev_id = Some(dev_id);
            if let Some((_, pct)) = pending_statuses.iter().rev().find(|(id, _)| *id == dev_id) {
                emit(reading_with_meta(
                    format!(
                        "xboxgip:{XBOX_AUDIO_VID:04X}:{XBOX_WIRELESS_HEADSET_PID:04X}:{dev_id:016X}"
                    ),
                    "Xbox Wireless Headset".to_owned(),
                    percent_01(i32::from(*pct)),
                    true,
                    false,
                    BatterySource::StandardHid,
                    WirelessDeviceKind::Headphones,
                    None,
                ));
                return;
            }
        } else if msg[8] == 0x03
            && let Ok(raw_id) = msg[..8].try_into().map(u64::from_le_bytes)
            && let Some(pct) = parse_xbox_gip_status(msg, raw_id)
        {
            if headset_dev_id == Some(raw_id) {
                emit(reading_with_meta(
                    format!(
                        "xboxgip:{XBOX_AUDIO_VID:04X}:{XBOX_WIRELESS_HEADSET_PID:04X}:{raw_id:016X}"
                    ),
                    "Xbox Wireless Headset".to_owned(),
                    percent_01(i32::from(pct)),
                    true,
                    false,
                    BatterySource::StandardHid,
                    WirelessDeviceKind::Headphones,
                    None,
                ));
                return;
            }
            if pending_statuses.len() < 16 {
                pending_statuses.push((raw_id, pct));
            }
        }
    }
}

fn probe_skullcandy_plyr(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> Option<u8> {
    if budget.expired(cancel) || budget.remaining_ms() < 100 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    // Step 1: Capture baseline GetInputReport(0x07, 62) to reject stale unchanged snapshots.
    let mut before = [0u8; 62];
    before[0] = 0x07;
    let has_before = session.get_input_report(&mut before);

    // Step 2: Drain interrupt input queue (up to 16 x 1 ms reads).
    let mut scratch = [0u8; 62];
    let mut drained = false;
    for _ in 0..16u8 {
        if session.read_report(&mut scratch, 1).is_none() {
            drained = true;
            break;
        }
    }
    if !drained {
        return None;
    }

    // Step 3: Write stock Airoha RACE 0x0CD6 battery GET.
    let req = build_audeze_battery_request();
    let write_ms = budget.remaining_ms().min(100);
    if !session.write_report(&req, write_ms) && !session.set_output_report(&req) {
        return None;
    }

    // Step 4: Poll interrupt input + GetInputReport(0x07), rejecting snapshots identical to `before`.
    let mut resp = [0u8; 62];
    for _ in 0..10u8 {
        if !sleep_cancellable(50, cancel, budget) {
            break;
        }
        if let Some(n) = session.read_report(&mut resp, 1)
            && let Some(lvl) = parse_skullcandy_race_reply(&resp[..n])
        {
            return Some(lvl);
        }
        resp.fill(0);
        resp[0] = 0x07;
        if session.get_input_report(&mut resp)
            && (!has_before || resp != before)
            && let Some(lvl) = parse_skullcandy_race_reply(&resp)
        {
            return Some(lvl);
        }
    }
    None
}

fn list_bluecaster_pipes() -> Vec<String> {
    use windows_sys::Win32::Storage::FileSystem::{
        FindClose, FindFirstFileW, FindNextFileW, WIN32_FIND_DATAW,
    };

    let pattern = wide(r"\\.\pipe\*");
    let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let handle = unsafe { FindFirstFileW(pattern.as_ptr(), &raw mut data) };
    if handle.is_null() || handle == (-1isize as *mut c_void) {
        return Vec::new();
    }
    let mut raw_names = Vec::new();
    loop {
        let nul = data
            .cFileName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(data.cFileName.len());
        let name = String::from_utf16_lossy(&data.cFileName[..nul]);
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("bluecaster-") || lower.starts_with("a2dpwb-") {
            raw_names.push(name);
            if raw_names.len() >= 16 {
                break;
            }
        }
        if unsafe { FindNextFileW(handle, &raw mut data) } == 0 {
            break;
        }
    }
    unsafe { FindClose(handle) };
    filter_bluecaster_pipe_names(&raw_names)
}

fn read_pipe_exact_bounded(
    handle: &OwnedHandle,
    dst: &mut [u8],
    deadline: Instant,
    cancel: &AtomicBool,
    budget: &Budget,
) -> bool {
    let mut offset = 0usize;
    while offset < dst.len() {
        if Instant::now() >= deadline || budget.expired(cancel) {
            return false;
        }
        let mut avail = 0u32;
        if unsafe {
            PeekNamedPipe(
                handle.raw(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &raw mut avail,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return false;
        }
        if avail == 0 {
            unsafe { Sleep(10) };
            continue;
        }
        let to_read = (dst.len() - offset).min(avail as usize) as u32;
        let mut read = 0u32;
        let ok = unsafe {
            ReadFile(
                handle.raw(),
                dst[offset..].as_mut_ptr(),
                to_read,
                &raw mut read,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || read == 0 {
            return false;
        }
        offset += read as usize;
    }
    true
}

fn probe_bluecaster_pipe(
    pipe_name: &str,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<(String, u8)> {
    let full_path = format!(r"\\.\pipe\{pipe_name}");
    let path_w = wide(&full_path);
    let raw = unsafe {
        CreateFileW(
            path_w.as_ptr(),
            GENERIC_READ | FILE_WRITE_DATA_FLAG,
            0,
            std::ptr::null(),
            OPEN_EXISTING,
            SECURITY_SQOS_PRESENT_FLAG | SECURITY_IDENTIFICATION_FLAG,
            0,
        )
    };
    let handle = OwnedHandle::new(raw)?;

    let hello = build_bluecaster_hello_frame();
    let mut written = 0u32;
    let ok = unsafe {
        WriteFile(
            handle.raw(),
            hello.as_ptr(),
            hello.len() as u32,
            &raw mut written,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 || written as usize != hello.len() {
        return None;
    }

    let deadline =
        Instant::now() + Duration::from_millis(u64::from(budget.remaining_ms().min(500)));
    for _ in 0..4u8 {
        let mut len_buf = [0u8; 4];
        if !read_pipe_exact_bounded(&handle, &mut len_buf, deadline, cancel, budget) {
            return None;
        }
        let frame_len = u32::from_le_bytes(len_buf) as usize;
        if frame_len == 0 || frame_len > BLUECASTER_MAX_FRAME_LEN {
            return None;
        }
        let mut payload = vec![0u8; frame_len];
        if !read_pipe_exact_bounded(&handle, &mut payload, deadline, cancel, budget) {
            return None;
        }
        if let Some(parsed) = parse_bluecaster_snapshot(&payload) {
            return Some(parsed);
        }
    }
    None
}

fn probe_bluecaster_ipc(
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    if budget.expired(cancel)
        || budget.remaining_ms() < 80
        || policy.has_disabled_token("bluecaster")
    {
        return;
    }
    let pipes = list_bluecaster_pipes();
    for pipe_name in pipes {
        if budget.expired(cancel) || budget.remaining_ms() < 80 {
            break;
        }
        if let Some((name, level)) = probe_bluecaster_pipe(&pipe_name, budget, cancel) {
            let id = format!("bluecaster:{:08X}", fnv1a_u32(pipe_name.as_bytes()));
            emit(reading_with_meta(
                id,
                name,
                percent_01(i32::from(level)),
                true,
                false,
                BatterySource::StandardHid,
                WirelessDeviceKind::Headphones,
                None,
            ));
        }
    }
}

/// Probes connected QCY H3 Pro (`HidBatt`), Xbox Wireless Headset (`\\.\XboxGIP`),
/// Skullcandy PLYR (`RACE`), and BlueCaster (`IPC`) devices. Zero I/O when absent.
pub fn probe_misc_usb3_audio_with_emit(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    if budget.expired(cancel) {
        return;
    }

    // Passive / read-only OS & IPC paths stay enabled in listen_only.
    probe_qcy_h3_pro_hidbatt(devices, budget, cancel, policy, emit);
    probe_xbox_headset_gip(budget, cancel, policy, emit);
    probe_bluecaster_ipc(budget, cancel, policy, emit);

    // Active Skullcandy PLYR RACE queries require !policy.listen_only.
    if policy.listen_only || policy.is_vid_disabled(SKULLCANDY_VID, "Skullcandy") {
        return;
    }
    let mut seen: HashSet<String> = HashSet::new();
    for d in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_skullcandy_audio_pid(d.vid, d.pid) || misc_usb3_collection_match(d).is_err() {
            continue;
        }
        let id = d.id("skullcandy");
        if seen.contains(&id) {
            continue;
        }
        if let Some(level) = probe_skullcandy_plyr(d, budget, cancel) {
            seen.insert(id.clone());
            let default_name = if d.pid == SKULLCANDY_CRUSHER_PLYR_720_PID {
                "Skullcandy Crusher PLYR 720"
            } else {
                "Skullcandy PLYR"
            };
            let name = if d.product.trim().is_empty() {
                default_name.to_owned()
            } else {
                d.product.trim().to_owned()
            };
            emit(reading_with_meta(
                id,
                name,
                percent_01(i32::from(level)),
                true,
                false,
                BatterySource::StandardHid,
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
    fn misc_usb3_qcy_xbox_skullcandy_bluecaster_vectors() {
        // Vector 1: QCY H3 Pro (HidBatt)
        assert_eq!(
            parse_hidbatt_status(2999, 4000, BATTERY_CHARGING_FLAG),
            Some((75, true))
        );
        assert_eq!(parse_hidbatt_status(u32::MAX, 4000, 0), None);
        assert_eq!(parse_hidbatt_status(100, 0, 0), None);

        // Vector 3: Xbox Wireless Headset (\\.\XboxGIP)
        let announce = [
            0x7E, 0xED, 0x82, 0xF6, 0xC7, 0x4F, 0x00, 0x00, 0x02, 0x20, 0x01, 0x00, 0x0C, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7E, 0xED, 0x82, 0xF6, 0xC7, 0x4F, 0x00, 0x00,
            0x5E, 0x04, 0x17, 0x0B,
        ];
        let dev_id = parse_xbox_gip_announce(&announce).expect("xbox headset announce");
        assert_eq!(dev_id, 0x4FC7_F682_ED7E);
        let status_full = [
            0x7E, 0xED, 0x82, 0xF6, 0xC7, 0x4F, 0x00, 0x00, 0x03, 0x20, 0x01, 0x00, 0x04, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x87, 0x00, 0x00, 0x00,
        ];
        assert_eq!(parse_xbox_gip_status(&status_full, dev_id), Some(100));
        let status_low = [
            0x7E, 0xED, 0x82, 0xF6, 0xC7, 0x4F, 0x00, 0x00, 0x03, 0x20, 0x01, 0x00, 0x04, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x84, 0x00, 0x00, 0x00,
        ];
        assert_eq!(parse_xbox_gip_status(&status_low, dev_id), Some(25));
        assert_eq!(parse_xbox_gip_status(&status_low, dev_id + 1), None);

        // Vector 4: Skullcandy PLYR (82% single & 35% ACK + result)
        let mut sc1 = [0u8; 62];
        sc1[..12].copy_from_slice(&[
            0x07, 0x09, 0x80, 0x05, 0x5D, 0x05, 0x00, 0xD6, 0x0C, 0x00, 0x00, 0x52,
        ]);
        assert_eq!(parse_skullcandy_race_reply(&sc1), Some(82));
        let mut sc2 = [0u8; 62];
        sc2[..19].copy_from_slice(&[
            0x07, 0x10, 0x80, 0x05, 0x5B, 0x03, 0x00, 0xD6, 0x0C, 0x00, 0x05, 0x5D, 0x05, 0x00,
            0xD6, 0x0C, 0x00, 0x00, 0x23,
        ]);
        assert_eq!(parse_skullcandy_race_reply(&sc2), Some(35));

        // Vector 5: BlueCaster IPC hello framing, pipe dedup, and snapshot parsing
        let hello = build_bluecaster_hello_frame();
        assert_eq!(hello.len(), 60);
        assert_eq!(&hello[..4], &[0x38, 0x00, 0x00, 0x00]);
        let deduped = filter_bluecaster_pipe_names(&[
            "bluecaster-S-1-5-21".to_owned(),
            "a2dpwb-S-1-5-21".to_owned(),
            "a2dpwb-other".to_owned(),
        ]);
        assert_eq!(deduped, vec!["bluecaster-S-1-5-21", "a2dpwb-other"]);

        let snap = br#"{"type":"snapshot","rev":64,"settings":{"battery_low_percent":20},"state":{"stream":{"state":"streaming","profile":"MR260 | aptX Adaptive LL","battery":66,"battery_refused":false}}}"#;
        assert_eq!(
            parse_bluecaster_snapshot(snap),
            Some(("MR260".to_owned(), 66))
        );
        // Null battery -> None (must not read settings.battery_low_percent!)
        let snap_null = br#"{"type":"snapshot","settings":{"battery_low_percent":20},"state":{"stream":{"profile":"MR260","battery":null}}}"#;
        assert_eq!(parse_bluecaster_snapshot(snap_null), None);
    }
}
