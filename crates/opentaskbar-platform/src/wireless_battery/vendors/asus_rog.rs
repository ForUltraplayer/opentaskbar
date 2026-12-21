#![allow(clippy::undocumented_unsafe_blocks)]
use crate::wireless_battery::vendors::*;

pub const ASUS_OMNI_PID: u16 = 0x1ACE;
pub const ASUS_SPEEDNOVA_PID: u16 = 0x1AD0;
pub const ASUS_RAIKIRI_II_PID: u16 = 0x1C92;
/// Battery-less Strix Scope RX TKL cable (`1A05` stays deferred; `196B` is Claymore II dongle).
pub const ASUS_CLAYMORE_II_DEFERRED_PID: u16 = 0x1A05;
pub const ASUS_CLAYMORE_II_DONGLE_PID: u16 = 0x196B;
pub const ASUS_AZOTH_EXTREME_SE_CABLE_PID: u16 = 0x1CEF;

/// Excluded ASUS headset PIDs (out of scope; handled separately by `audio_asus.rs`).
pub const ASUS_HEADSET_PIDS: &[u16] = &[
    0x18D6, 0x18D7, 0x194F, 0x1963, 0x1A31, 0x1AFA, 0x1B82, 0x1B84, 0x1CAC, 0x1E6B,
];

/// Scale-1 (0..=100%) ASUS ROG direct/cabled wireless mice.
pub const ASUS_SCALE1_MOUSE_PIDS: &[u16] = &[
    0x1977, 0x1979, 0x197D, 0x197F, 0x19F4, 0x1A18, 0x1A1A, 0x1A24, 0x1A66, 0x1A68, 0x1A6A, 0x1A70,
    0x1A72, 0x1A8D, 0x1A92, 0x1A94, 0x1AD7, 0x1AF3, 0x1AF5, 0x1B0A, 0x1B0C, 0x1B16, 0x1B18, 0x1B1A,
    0x1B63, 0x1B65, 0x1B67, 0x1B68, 0x1B69, 0x1C0C, 0x1C0E, 0x1C56, 0x1C57, 0x1C5A, 0x1C69, 0x1CD3,
    0x1CD5, 0x1D4C, 0x1D4E,
];

/// Quarter-step (raw 0..=4 multiplied by 25%) ASUS ROG mice (Bug A1).
/// `0x18B4` (Strix Carry) uses AA cells at `echo + 6` with no charging flag on interface 1.
pub const ASUS_QUARTER_STEP_MOUSE_PIDS: &[u16] = &[
    0x18A0, 0x18B4, 0x18E3, 0x18E5, 0x1906, 0x1908, 0x1947, 0x1949, 0x195E, 0x1960, 0x1A57, 0x1A59,
];

/// Falchion keyboards whose battery percentage lives at byte 11 (`echo + 10`) instead of byte 6
/// (`echo + 5`) (Bug A3).
pub const ASUS_FALCHION_KEYBOARD_PIDS: &[u16] = &[0x193C, 0x193E, 0x1B04, 0x1B06];

/// Complete ASUS ROG keyboard PIDs using command `12 01` (Bug A2/A4 + wire §3.3:
/// adds `196B` Claymore II wireless dongle and `1CEF` Azoth Extreme SE cable).
pub const ASUS_ROG_KEYBOARD_PIDS: &[u16] = &[
    0x193C, 0x193E, 0x196B, 0x1A07, 0x1A83, 0x1A85, 0x1AAE, 0x1AB0, 0x1B04, 0x1B06, 0x1B3F, 0x1B42,
    0x1B78, 0x1B7A, 0x1C10, 0x1C12, 0x1C24, 0x1C25, 0x1CEA, 0x1CEF, 0x1CF1,
];

/// OMNI-capable standalone keyboard dongles that also accept interface 2, `col02`, Report ID `0x02`.
pub const ASUS_OMNI_CAPABLE_KEYBOARD_DONGLES: &[u16] =
    &[0x1A85, 0x1B42, 0x1CF1, 0x1B06, 0x1AB0, 0x1B7A];

/// Standalone ROG keyboards that expose `0xFF00:0x0001` on any USB interface.
pub const ASUS_ANY_IFACE_KEYBOARDS: &[u16] = &[0x1A07, 0x1B04];

/// Peripheral keyboard PIDs reported by OMNI / SpeedNova receivers in their `01 A0` pair list.
pub const ASUS_OMNI_KEYBOARD_MODELS: &[(u16, &str)] = &[
    (0x1A85, "ROG Azoth"),
    (0x1B42, "ROG Azoth Extreme"),
    (0x1CF1, "ROG Azoth Extreme SE"),
    (0x1C25, "ROG Azoth X"),
    (0x1C12, "ROG Azoth 96 HE"),
    (0x1AB0, "ROG Strix Scope II 96"),
    (0x1B7A, "ROG Strix Scope II 96 RX"),
    (0x1B06, "ROG Falchion RX LP"),
    (0x1CEA, "ROG Strix Morph 96"),
];

/// Peripheral mouse PIDs reported by OMNI / SpeedNova receivers in their `01 A0` pair list.
pub const ASUS_OMNI_MOUSE_MODELS: &[(u16, &str)] = &[
    (0x1B65, "ROG Harpe Ace Mini"),
    (0x1C0E, "ROG Keris II Origin"),
    (0x1D4E, "ROG Keris II Origin KJP"),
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

/// Extracts the USB interface index (`&mi_XX`) from a Windows HID device path.
pub fn hid_interface_index(path: &str) -> Option<u8> {
    let lower = path.to_ascii_lowercase();
    let idx = lower.find("&mi_")?;
    let hex = lower.get(idx + 4..idx + 6)?;
    u8::from_str_radix(hex, 16).ok()
}

pub fn is_asus_headset_pid(pid: u16) -> bool {
    ASUS_HEADSET_PIDS.contains(&pid)
}

pub fn is_asus_rog_keyboard_pid(pid: u16) -> bool {
    ASUS_ROG_KEYBOARD_PIDS.contains(&pid)
}

pub fn is_asus_falchion_pid(pid: u16) -> bool {
    ASUS_FALCHION_KEYBOARD_PIDS.contains(&pid)
}

pub fn is_asus_quarter_step_mouse_pid(pid: u16) -> bool {
    ASUS_QUARTER_STEP_MOUSE_PIDS.contains(&pid)
}

pub fn is_asus_supported_pid(pid: u16) -> bool {
    !is_asus_headset_pid(pid)
        && pid != ASUS_CLAYMORE_II_DEFERRED_PID
        && (matches!(
            pid,
            ASUS_OMNI_PID | ASUS_SPEEDNOVA_PID | ASUS_RAIKIRI_II_PID
        ) || ASUS_SCALE1_MOUSE_PIDS.contains(&pid)
            || is_asus_quarter_step_mouse_pid(pid)
            || is_asus_rog_keyboard_pid(pid))
}

/// Required USB interface index for direct ASUS ROG peripherals (Bug A6 + wire §3.3):
/// Direct ROG keyboards use interface `1` (except `1A07`/`1B04` on any interface and OMNI-capable
/// dongles which also accept interface `2` `col02` Report ID `0x02`).
pub fn asus_required_interface(pid: u16) -> u8 {
    match pid {
        0x18B4 => 1,
        0x18A0 | 0x1A24 => 2,
        0x1CD3 | 0x1CD5 => 3,
        ASUS_RAIKIRI_II_PID => 4,
        _ if is_asus_rog_keyboard_pid(pid) => 1,
        _ => 0,
    }
}

/// Checks whether `device` matches a listed ASUS ROG peripheral collection (usage page, usage,
/// interface index, and report lengths) per wire addendum §3.3.
pub fn asus_device_query(device: &HidDevice) -> Option<AsusRogQuery> {
    if device.vid != ASUS_VID || !is_asus_supported_pid(device.pid) {
        return None;
    }
    if !matches!(device.input_len, 64 | 65) || !matches!(device.output_len, 64 | 65) {
        return None;
    }

    // ROG Raikiri II controller: interface 4, 0xFF03:0x0001, 64B B0 12 04.
    if device.pid == ASUS_RAIKIRI_II_PID {
        let mi_ok = hid_interface_index(&device.path).is_none_or(|mi| mi == 4);
        return (mi_ok && device.usage_page == 0xFF03 && device.usage == 0x0001)
            .then_some(AsusRogQuery::RaikiriController);
    }

    // OMNI (1ACE) & SpeedNova 8K (1AD0) receivers: interface 2 collections only
    // (`FF00:0001` col02 -> Keyboard Report ID 0x02, `FF01:0001` col03 -> Mouse Report ID 0x03).
    if is_asus_omni_receiver(device.pid) {
        let lower = device.path.to_ascii_lowercase();
        let mi = hid_interface_index(&device.path);
        if lower.contains("&mi_02&col02")
            || (mi == Some(2) && device.usage_page == 0xFF00 && device.usage == 0x0001)
        {
            return Some(AsusRogQuery::Keyboard { report_id: 0x02 });
        }
        if lower.contains("&mi_02&col03")
            || (mi == Some(2) && device.usage_page == 0xFF01 && device.usage == 0x0001)
        {
            return Some(AsusRogQuery::Mouse { report_id: 0x03 });
        }
        return None;
    }

    // Direct ROG keyboards (`12 01`): UsagePage 0xFF00, Usage 0x0001, interface 1
    // (any interface for 1A07/1B04; OMNI-capable standalone dongles also accept iface 2 col02 ID 0x02).
    if is_asus_rog_keyboard_pid(device.pid) {
        if device.usage_page != 0xFF00 || device.usage != 0x0001 {
            return None;
        }
        let mi = hid_interface_index(&device.path);
        let lower = device.path.to_ascii_lowercase();
        if ASUS_OMNI_CAPABLE_KEYBOARD_DONGLES.contains(&device.pid)
            && mi == Some(2)
            && (lower.contains("&col02") || !lower.contains("&col"))
        {
            return Some(AsusRogQuery::Keyboard { report_id: 0x02 });
        }
        if ASUS_ANY_IFACE_KEYBOARDS.contains(&device.pid) || mi.is_none_or(|m| m == 1) {
            return Some(AsusRogQuery::Keyboard { report_id: 0x00 });
        }
        return None;
    }

    // Direct mice (`12 07`): vendor usage page >= 0xFF00 and matching interface index.
    if device.usage_page < 0xFF00 {
        return None;
    }
    let req_mi = asus_required_interface(device.pid);
    if hid_interface_index(&device.path).is_some_and(|mi| mi != req_mi) {
        return None;
    }
    Some(AsusRogQuery::Mouse { report_id: 0x00 })
}

/// Checks whether a reply starts with ASUS's `FF AA` wake-up / busy error marker.
pub fn is_asus_ff_aa_error(query: AsusRogQuery, reply: &[u8]) -> bool {
    match query {
        AsusRogQuery::RaikiriController => false,
        AsusRogQuery::Mouse { report_id } | AsusRogQuery::Keyboard { report_id } => {
            (reply.len() >= 3 && reply[0] == report_id && reply[1] == 0xFF && reply[2] == 0xAA)
                || (reply.len() >= 2 && reply[0] == 0xFF && reply[1] == 0xAA)
        }
    }
}

/// Locates the `12 07` / `12 01` echo offset `o` (`0` when bare, `1` after leading report ID).
fn asus_echo_offset(query: AsusRogQuery, reply: &[u8]) -> Option<usize> {
    let (report_id, cmd) = match query {
        AsusRogQuery::Mouse { report_id } => (report_id, ASUS_CMD_GET_BATTERY),
        AsusRogQuery::Keyboard { report_id } => (report_id, ASUS_CMD_GET_KEYBOARD_POWER),
        AsusRogQuery::RaikiriController => return None,
    };
    if reply.len() >= 3 && reply[0] == report_id && reply[1] == ASUS_CMD_CATEGORY && reply[2] == cmd
    {
        Some(1)
    } else if report_id == 0 && reply.len() >= 2 && reply[0] == ASUS_CMD_CATEGORY && reply[1] == cmd
    {
        Some(0)
    } else {
        None
    }
}

/// Parses an ASUS ROG reply using model-specific scaling and wire addendum §3.3 offsets:
/// - Direct & OMNI mice (`12 07`): `raw` at `r[o+4]` (OMNI `[5]`), charging at **`r[o+9] != 0`**
///   (OMNI `[10] != 0`); quarter-step mice multiply `raw (0..=4) * 25`; Strix Carry `18B4` reads
///   AA cells at `r[o+6]` with `charging = false`.
/// - Direct & OMNI keyboards (`12 01`): `level` at `r[o+5]` (OMNI `[6]`) or `r[o+10]` (OMNI `[11]`)
///   for Falchion (`193C/193E/1B04/1B06`); charging at **`r[o+8] == 1`** (direct) / **`r[9] != 0`**
///   (OMNI report ID `0x02`).
/// - ROG Raikiri II controller (`B0 12 04`): `percent = r[5]`, `charging = r[10] != 0`.
pub fn parse_asus_rog_reply_for_pid(
    pid: u16,
    query: AsusRogQuery,
    reply: &[u8],
) -> Option<(u8, bool)> {
    if query == AsusRogQuery::RaikiriController {
        return parse_raikiri_ii_reply(reply);
    }
    let o = asus_echo_offset(query, reply)?;
    match query {
        AsusRogQuery::Mouse { .. } => {
            if reply.len() < o + 10 {
                return None;
            }
            if pid == 0x18B4 {
                // Strix Carry: AA cells, raw 1..=4 at echo+6, no charging flag.
                let raw = reply[o + 6];
                if raw == 0 || raw > 4 {
                    return None;
                }
                return Some((raw * 25, false));
            }
            let raw = reply[o + 4];
            let charging = reply[o + 9] != 0;
            if is_asus_quarter_step_mouse_pid(pid) {
                if raw > 4 || (raw == 0 && !charging) {
                    return None;
                }
                return Some((raw * 25, charging));
            }
            (raw <= 100 && (raw > 0 || charging)).then_some((raw, charging))
        }
        AsusRogQuery::Keyboard { report_id } => {
            let level_at = if is_asus_falchion_pid(pid) { 10 } else { 5 };
            let min_len = (o + 8).max(o + level_at) + 1;
            if reply.len() < min_len {
                return None;
            }
            let level = reply[o + level_at];
            let charging = if report_id == 0x02 {
                reply[o + 8] != 0
            } else {
                reply[o + 8] == 1
            };
            (level <= 100 && (level > 0 || charging)).then_some((level, charging))
        }
        AsusRogQuery::RaikiriController => None,
    }
}

/// Builds the 64-byte ROG Raikiri II (`0B05:1C92`) output report `[0xB0, 0x12, 0x04, 0..]`.
pub fn build_raikiri_ii_request(report_len: usize) -> Vec<u8> {
    let mut packet = vec![0u8; report_len.max(64)];
    packet[0] = 0xB0;
    packet[1] = 0x12;
    packet[2] = 0x04;
    packet
}

/// Parses a ROG Raikiri II (`0B05:1C92`) input report matching `r[0..3] == [0xB0, 0x12, 0x04]`
/// with `r[5] <= 100` (percent) and `r[10] != 0` (charging).
pub fn parse_raikiri_ii_reply(reply: &[u8]) -> Option<(u8, bool)> {
    let r = if reply.len() >= 12 && reply[0] == 0x00 && reply[1..4] == [0xB0, 0x12, 0x04] {
        &reply[1..]
    } else {
        reply
    };
    if r.len() < 11 || r[0] != 0xB0 || r[1] != 0x12 || r[2] != 0x04 {
        return None;
    }
    let level = r[5];
    let charging = r[10] != 0;
    if level > 100 {
        return None;
    }
    // Reject bare echoed request `[B0, 12, 04, 0, 0, 0, ...]` with all remaining bytes zero.
    if level == 0 && !charging && r[3..].iter().all(|&b| b == 0) {
        return None;
    }
    Some((level, charging))
}

/// Finds the first paired keyboard or mouse PID in an OMNI/SpeedNova pair list matching `query`.
pub fn asus_omni_paired_pid(query: AsusRogQuery, paired: &[u16]) -> Option<(u16, &'static str)> {
    let models: &[(u16, &str)] = match query {
        AsusRogQuery::Keyboard { .. } => ASUS_OMNI_KEYBOARD_MODELS,
        AsusRogQuery::Mouse { .. } => ASUS_OMNI_MOUSE_MODELS,
        AsusRogQuery::RaikiriController => return None,
    };
    paired
        .iter()
        .find_map(|pid| models.iter().find(|(model, _)| model == pid).copied())
}

pub(crate) trait AsusHidIo {
    fn write_report(&self, report: &[u8], timeout_ms: u32) -> bool;
    fn set_output_report(&self, buffer: &[u8]) -> bool;
    fn read_report(&self, destination: &mut [u8], timeout_ms: u32) -> Option<usize>;
    fn wait_ms(&self, ms: u32);
}

impl AsusHidIo for HidSession {
    fn write_report(&self, report: &[u8], timeout_ms: u32) -> bool {
        HidSession::write_report(self, report, timeout_ms)
    }

    fn set_output_report(&self, buffer: &[u8]) -> bool {
        HidSession::set_output_report(self, buffer)
    }

    fn read_report(&self, destination: &mut [u8], timeout_ms: u32) -> Option<usize> {
        HidSession::read_report(self, destination, timeout_ms)
    }

    fn wait_ms(&self, ms: u32) {
        unsafe { Sleep(ms) };
    }
}

/// Sends one ASUS ROG query per wire addendum §3.3:
/// - Up to 3 attempts, reading up to 8 frames per attempt (`6` on Raikiri II).
/// - On mouse / OMNI mouse requests, an `FF AA` NAK waits `40 ms` and resends once (without
///   consuming an attempt); a second `FF AA` means asleep/offline.
/// - On keyboards, `FF AA` immediately means asleep/offline.
/// - An all-zero body after report ID also means asleep/offline.
pub(crate) fn asus_transact_with_retry<IO: AsusHidIo>(
    io: &IO,
    query: AsusRogQuery,
    out_len: usize,
    in_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<Vec<u8>> {
    let request = build_asus_request(query, out_len);
    let max_attempts = if query == AsusRogQuery::RaikiriController {
        1
    } else {
        3
    };
    let max_reads = if query == AsusRogQuery::RaikiriController {
        6
    } else {
        8
    };
    let is_mouse = matches!(query, AsusRogQuery::Mouse { .. });
    let mut response = vec![0u8; in_len.max(64)];
    let mut attempts = 0usize;
    let mut nak_retried = false;

    while attempts < max_attempts {
        if budget.expired(cancel) {
            return None;
        }
        if !io.write_report(&request, 220) && !io.set_output_report(&request) {
            return None;
        }
        let mut saw_ff_aa = false;
        let mut saw_all_zero = false;
        for _ in 0..max_reads {
            if budget.expired(cancel) {
                return None;
            }
            let Some(bytes) = io.read_report(&mut response, 250) else {
                break;
            };
            let pkt = &response[..bytes];
            if is_asus_reply(query, pkt) {
                return Some(pkt.to_vec());
            }
            if is_asus_ff_aa_error(query, pkt) {
                saw_ff_aa = true;
                break;
            }
            if pkt.len() >= 2 && pkt[1..].iter().all(|&b| b == 0) {
                saw_all_zero = true;
                break;
            }
        }
        if saw_all_zero {
            return None;
        }
        if saw_ff_aa {
            if is_mouse && !nak_retried && !budget.expired(cancel) {
                nak_retried = true;
                io.wait_ms(40);
                continue;
            }
            return None;
        }
        attempts += 1;
    }
    None
}

/// Pair-list query on an OMNI or SpeedNova (`1ACE`/`1AD0`) receiver's interface 2 control
/// collection (`FF02:0001` or `&mi_02&col01`).
pub(crate) fn asus_receiver_pair_list(
    devices: &[HidDevice],
    collection: &HidDevice,
    cancel: &AtomicBool,
) -> Vec<u16> {
    let receiver = collection.id("hid");
    let Some(control) = devices.iter().find(|d| {
        d.vid == collection.vid
            && d.pid == collection.pid
            && d.id("hid") == receiver
            && (d.path.to_ascii_lowercase().contains("&mi_02&col01")
                || (hid_interface_index(&d.path) == Some(2)
                    && d.usage_page == 0xFF02
                    && d.usage == 0x0001))
    }) else {
        return Vec::new();
    };
    let Some(session) = HidSession::open(&control.path, false) else {
        return Vec::new();
    };
    let mut request = vec![0u8; (control.output_len as usize).max(64)];
    request[..ASUS_OMNI_PAIR_LIST_REQUEST.len()].copy_from_slice(&ASUS_OMNI_PAIR_LIST_REQUEST);
    let mut response = vec![0u8; (control.input_len as usize).max(64)];
    session
        .transact(
            &request,
            &mut response,
            220,
            |pkt| !parse_asus_omni_pair_list(pkt).is_empty(),
            cancel,
        )
        .map(|bytes| parse_asus_omni_pair_list(&response[..bytes]))
        .unwrap_or_default()
}

pub fn probe_asus_rog_impl(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
) -> Vec<WirelessReading> {
    if !policy.allows_source(BatterySource::AsusRogHid) {
        return Vec::new();
    }
    let budget = Budget::new(900);
    let mut result = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut seen_hid_ids = HashSet::new();
    let mut omni_pairs: HashMap<String, Vec<u16>> = HashMap::new();

    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        let Some(query) = asus_device_query(device) else {
            continue;
        };
        if policy.is_vid_disabled(device.vid, &device.product) {
            continue;
        }
        let id = if is_asus_omni_receiver(device.pid) {
            let role = match query {
                AsusRogQuery::Keyboard { .. } => "keyboard",
                AsusRogQuery::Mouse { .. } => "mouse",
                AsusRogQuery::RaikiriController => "gamepad",
            };
            format!("{}:{role}", device.id("rog"))
        } else {
            device.id("rog")
        };
        if seen_ids.contains(&id) {
            continue;
        }
        // On SpeedNova 8K (1AD0), query pair list FIRST: if 0x1C12 (Azoth 96 HE) is paired,
        // read keyboard on FF00:0001 and skip mouse probing on that instance; otherwise skip
        // keyboard probing unless a keyboard PID is present and probe mouse on FF01:0001.
        let paired_info = if is_asus_omni_receiver(device.pid) {
            let paired = omni_pairs
                .entry(device.id("hid"))
                .or_insert_with(|| asus_receiver_pair_list(devices, device, cancel));
            if device.pid == ASUS_SPEEDNOVA_PID {
                let has_azoth_96_he = paired.contains(&0x1C12);
                if has_azoth_96_he && matches!(query, AsusRogQuery::Mouse { .. }) {
                    continue;
                }
                if !has_azoth_96_he && matches!(query, AsusRogQuery::Keyboard { .. }) {
                    continue;
                }
            }
            asus_omni_paired_pid(query, paired)
        } else {
            None
        };
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        drain_input_reports(&session, (device.input_len as usize).max(64));
        let Some(reply) = asus_transact_with_retry(
            &session,
            query,
            device.output_len as usize,
            device.input_len as usize,
            &budget,
            cancel,
        ) else {
            continue;
        };
        // Use the paired peripheral PID when on an OMNI/SpeedNova receiver so Falchion RX LP
        // (1B06) reads byte 11 even through OMNI (Bug A3).
        let effective_pid = paired_info.map_or(device.pid, |(pid, _)| pid);
        let Some((level, charging)) = parse_asus_rog_reply_for_pid(effective_pid, query, &reply)
        else {
            continue;
        };
        let name = match paired_info {
            Some((_, model)) => model.to_owned(),
            None if device.pid == ASUS_RAIKIRI_II_PID && device.product.trim().is_empty() => {
                "ASUS ROG Raikiri II".to_owned()
            }
            None if device.product.trim().is_empty() => "ASUS ROG Wireless".to_owned(),
            None => device.product.trim().to_owned(),
        };
        seen_ids.insert(id.clone());
        seen_hid_ids.insert(device.id("hid"));
        result.push(reading_with_meta(
            id,
            name,
            percent_01(i32::from(level)),
            true,
            charging,
            BatterySource::AsusRogHid,
            query.device_kind(),
            None,
        ));
    }

    let fallback = probe_standard_hid(devices, cancel, BatterySource::AsusRogHid, |d| {
        d.vid == ASUS_VID && is_asus_supported_pid(d.pid) && !seen_hid_ids.contains(&d.id("hid"))
    });
    result.extend(fallback);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    struct MockAsusIo {
        replies: RefCell<VecDeque<Vec<u8>>>,
        writes: RefCell<usize>,
        waits: RefCell<Vec<u32>>,
    }

    impl MockAsusIo {
        fn new(replies: Vec<Vec<u8>>) -> Self {
            Self {
                replies: RefCell::new(replies.into()),
                writes: RefCell::new(0),
                waits: RefCell::new(Vec::new()),
            }
        }
    }

    impl AsusHidIo for MockAsusIo {
        fn write_report(&self, _report: &[u8], _timeout_ms: u32) -> bool {
            *self.writes.borrow_mut() += 1;
            true
        }

        fn set_output_report(&self, _buffer: &[u8]) -> bool {
            false
        }

        fn read_report(&self, destination: &mut [u8], _timeout_ms: u32) -> Option<usize> {
            let reply = self.replies.borrow_mut().pop_front()?;
            let n = reply.len().min(destination.len());
            destination[..n].copy_from_slice(&reply[..n]);
            Some(n)
        }

        fn wait_ms(&self, ms: u32) {
            self.waits.borrow_mut().push(ms);
        }
    }

    fn make_asus(pid: u16, page: u16, usage: u16, mi: &str) -> HidDevice {
        HidDevice {
            path: format!(r"\\?\hid#vid_0b05&pid_{pid:04x}{mi}#7&1&0&0000#{{4d1e55b2}}"),
            vid: ASUS_VID,
            pid,
            usage_page: page,
            usage,
            input_len: 65,
            output_len: 65,
            feature_len: 0,
            product: String::new(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn asus_quarter_step_and_strix_carry_spec_vectors() {
        // Wire spec vector 1: Direct scale-1 mouse (65B): 00 12 07 00 00 4B 00 00 00 00 01 -> 75%, chg=true
        let mut s1 = vec![0u8; 65];
        s1[..11].copy_from_slice(&[
            0x00, 0x12, 0x07, 0x00, 0x00, 0x4B, 0x00, 0x00, 0x00, 0x00, 0x01,
        ]);
        assert_eq!(
            parse_asus_rog_reply_for_pid(0x1A94, AsusRogQuery::Mouse { report_id: 0 }, &s1),
            Some((75, true))
        );
        // Wire spec correction: r[o+3] non-zero does NOT imply charging (only r[o+9] != 0)!
        s1[4] = 0x01; // o+3
        s1[10] = 0x00; // o+9
        assert_eq!(
            parse_asus_rog_reply_for_pid(0x1A94, AsusRogQuery::Mouse { report_id: 0 }, &s1),
            Some((75, false))
        );

        // Wire spec vector 2: Quarter-step mouse (64B stripped): 12 07 00 00 03 00 00 00 00 00 -> 75%, chg=false
        let mut chakram_bare = vec![0u8; 64];
        chakram_bare[..10]
            .copy_from_slice(&[0x12, 0x07, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(
            parse_asus_rog_reply_for_pid(
                0x18E5,
                AsusRogQuery::Mouse { report_id: 0 },
                &chakram_bare
            ),
            Some((75, false))
        );
        // Charging at r[o+9] (index 9 stripped) + step 4 -> 100%, charging=true.
        chakram_bare[4] = 4;
        chakram_bare[9] = 1;
        assert_eq!(
            parse_asus_rog_reply_for_pid(
                0x18E3,
                AsusRogQuery::Mouse { report_id: 0 },
                &chakram_bare
            ),
            Some((100, true))
        );
        // Raw > 4 rejected on quarter-step mouse.
        chakram_bare[4] = 5;
        assert_eq!(
            parse_asus_rog_reply_for_pid(
                0x18E5,
                AsusRogQuery::Mouse { report_id: 0 },
                &chakram_bare
            ),
            None
        );

        // Wire spec vector 3: Strix Carry 18B4 (65B): 00 12 07 00 00 00 00 02 00 00 00 -> 50%, chg=false
        let mut carry = vec![0u8; 65];
        carry[..11].copy_from_slice(&[
            0x00, 0x12, 0x07, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00,
        ]);
        assert_eq!(
            parse_asus_rog_reply_for_pid(0x18B4, AsusRogQuery::Mouse { report_id: 0 }, &carry),
            Some((50, false))
        );
        carry[7] = 0; // asleep / invalid
        assert_eq!(
            parse_asus_rog_reply_for_pid(0x18B4, AsusRogQuery::Mouse { report_id: 0 }, &carry),
            None
        );
        assert!(asus_device_query(&make_asus(0x18B4, 0xFF00, 1, "&mi_01")).is_some());
        assert!(asus_device_query(&make_asus(0x18B4, 0xFF00, 1, "&mi_00")).is_none());
    }

    #[test]
    fn asus_falchion_byte_11_cabled_unblock_and_non_iface0_routing() {
        // Wire spec vector 4: Direct keyboard (65B): 00 12 01 00 00 00 50 00 00 01 -> 80%, chg=true
        let mut kb = vec![0u8; 65];
        kb[..10].copy_from_slice(&[0x00, 0x12, 0x01, 0x00, 0x00, 0x00, 0x50, 0x00, 0x00, 0x01]);
        assert_eq!(
            parse_asus_rog_reply_for_pid(0x1A83, AsusRogQuery::Keyboard { report_id: 0 }, &kb),
            Some((80, true))
        );
        // Wire spec correction: r[o+4] non-zero does NOT imply charging; direct keyboard requires r[o+8] == 1!
        kb[5] = 0x01; // o+4
        kb[9] = 0x00; // o+8
        assert_eq!(
            parse_asus_rog_reply_for_pid(0x1A83, AsusRogQuery::Keyboard { report_id: 0 }, &kb),
            Some((80, false))
        );
        kb[9] = 0x02; // direct keyboard requires exact == 1
        assert_eq!(
            parse_asus_rog_reply_for_pid(0x1A83, AsusRogQuery::Keyboard { report_id: 0 }, &kb),
            Some((80, false))
        );

        // Wire spec vector 5: Direct Falchion 193E: 00 12 01 00 00 00 08 00 00 00 00 4E -> 78%, chg=false
        let mut falchion = vec![0u8; 65];
        falchion[..12].copy_from_slice(&[
            0x00, 0x12, 0x01, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x4E,
        ]);
        assert_eq!(
            parse_asus_rog_reply_for_pid(
                0x193E,
                AsusRogQuery::Keyboard { report_id: 0 },
                &falchion
            ),
            Some((78, false))
        );
        // OMNI Falchion 1B06 (Report ID 0x02): level at [11], charging at [9] != 0
        falchion[0] = 0x02;
        falchion[9] = 0x01;
        falchion[11] = 100;
        assert_eq!(
            parse_asus_rog_reply_for_pid(
                0x1B06,
                AsusRogQuery::Keyboard { report_id: 0x02 },
                &falchion
            ),
            Some((100, true))
        );

        // Wire spec vectors 6, 7, 8: OMNI pair list, mouse ([5]/[10]), keyboard ([6]/[9])
        let mut pairs_rep = vec![0u8; 64];
        pairs_rep[..13].copy_from_slice(&[
            0x01, 0xA0, 0x00, 0x00, 0x00, 0x94, 0x1A, 0x00, 0x00, 0x85, 0x1A, 0x00, 0x00,
        ]);
        assert_eq!(parse_asus_omni_pair_list(&pairs_rep), vec![0x1A94, 0x1A85]);
        let mut omni_mouse = vec![0u8; 64];
        omni_mouse[..11].copy_from_slice(&[
            0x03, 0x12, 0x07, 0x00, 0x00, 0x55, 0x00, 0x00, 0x00, 0x00, 0x01,
        ]);
        assert_eq!(
            parse_asus_rog_reply_for_pid(
                0x1A94,
                AsusRogQuery::Mouse { report_id: 0x03 },
                &omni_mouse
            ),
            Some((85, true))
        );
        let mut omni_kb = vec![0u8; 64];
        omni_kb[..10]
            .copy_from_slice(&[0x02, 0x12, 0x01, 0x00, 0x00, 0x00, 0x48, 0x00, 0x00, 0x01]);
        assert_eq!(
            parse_asus_rog_reply_for_pid(
                0x1A85,
                AsusRogQuery::Keyboard { report_id: 0x02 },
                &omni_kb
            ),
            Some((72, true))
        );

        // Wire spec §3.3: Direct ROG keyboards live on interface 1 (1A07/1B04 any iface;
        // OMNI-capable dongles also accept iface 2 col02 Report ID 0x02); adds 196B & 1CEF.
        for kb_pid in [
            0x196B, 0x1A83, 0x1AAE, 0x1AB0, 0x1B3F, 0x1C10, 0x1C24, 0x1CEA, 0x1CEF, 0x1CF1,
        ] {
            assert_eq!(
                asus_device_query(&make_asus(kb_pid, 0xFF00, 1, "&mi_01")),
                Some(AsusRogQuery::Keyboard { report_id: 0 })
            );
            assert!(asus_device_query(&make_asus(kb_pid, 0xFF00, 1, "&mi_00")).is_none());
        }
        assert_eq!(
            asus_device_query(&make_asus(0x1A07, 0xFF00, 1, "&mi_00")),
            Some(AsusRogQuery::Keyboard { report_id: 0 })
        );
        assert_eq!(
            asus_device_query(&make_asus(0x1B04, 0xFF00, 1, "&mi_02")),
            Some(AsusRogQuery::Keyboard { report_id: 0 })
        );
        assert_eq!(
            asus_device_query(&make_asus(0x1A85, 0xFF00, 1, "&mi_02&col02")),
            Some(AsusRogQuery::Keyboard { report_id: 0x02 })
        );
        for mouse_pid in [0x1A92, 0x1B16, 0x1B63, 0x1B67, 0x1C0C, 0x1C69, 0x1D4C] {
            assert_eq!(
                asus_device_query(&make_asus(mouse_pid, 0xFF00, 1, "&mi_00")),
                Some(AsusRogQuery::Mouse { report_id: 0 })
            );
        }

        // Bug A6: non-interface-0 routing (18A0/1A24 if2, 1CD3/1CD5 if3) & SpeedNova 1AD0 if2.
        assert!(asus_device_query(&make_asus(0x1A24, 0xFF00, 1, "&mi_02")).is_some());
        assert!(asus_device_query(&make_asus(0x1A24, 0xFF00, 1, "&mi_00")).is_none());
        assert!(asus_device_query(&make_asus(0x1CD3, 0xFF00, 1, "&mi_03")).is_some());
        assert!(asus_device_query(&make_asus(0x1CD5, 0xFF00, 1, "&mi_03")).is_some());
        assert_eq!(
            asus_device_query(&make_asus(0x1AD0, 0xFF00, 1, "&mi_02")),
            Some(AsusRogQuery::Keyboard { report_id: 0x02 })
        );
        assert_eq!(
            asus_device_query(&make_asus(0x1AD0, 0xFF01, 1, "&mi_02&col03")),
            Some(AsusRogQuery::Mouse { report_id: 0x03 })
        );
        assert_eq!(
            asus_omni_paired_pid(AsusRogQuery::Keyboard { report_id: 0x02 }, &[0x1C12]),
            Some((0x1C12, "ROG Azoth 96 HE"))
        );
        assert_eq!(
            asus_omni_paired_pid(AsusRogQuery::Keyboard { report_id: 0x02 }, &[0x1C25]),
            Some((0x1C25, "ROG Azoth X"))
        );

        // Deferred 1A05 (battery-less Scope RX TKL cable) and headsets (e.g. 1CAC) are never matched.
        assert!(asus_device_query(&make_asus(0x1A05, 0xFF00, 1, "&mi_01")).is_none());
        assert!(asus_device_query(&make_asus(0x1CAC, 0xFF00, 1, "&mi_00")).is_none());
    }

    #[test]
    fn asus_raikiri_ii_and_ff_aa_retry() {
        // Spec vector: Raikiri II 1C92 on iface 4 FF03:0001: B0 12 04 ... [5]=0x55 [10]=0x01 -> 85% chg.
        let dev = make_asus(ASUS_RAIKIRI_II_PID, 0xFF03, 0x0001, "&mi_04");
        assert_eq!(
            asus_device_query(&dev),
            Some(AsusRogQuery::RaikiriController)
        );
        assert!(asus_device_query(&make_asus(ASUS_RAIKIRI_II_PID, 0xFF00, 1, "&mi_04")).is_none());

        let req = build_raikiri_ii_request(64);
        assert_eq!(&req[..3], &[0xB0, 0x12, 0x04]);
        let mut reply = vec![0u8; 64];
        reply[..11].copy_from_slice(&[0xB0, 0x12, 0x04, 0, 0, 0x55, 0, 0, 0, 0, 0x01]);
        assert_eq!(parse_raikiri_ii_reply(&reply), Some((85, true)));
        // Boundary 100%, wrong echo, >100, short frame, bare zero echo.
        reply[5] = 100;
        reply[10] = 0;
        assert_eq!(parse_raikiri_ii_reply(&reply), Some((100, false)));
        reply[5] = 101;
        assert_eq!(parse_raikiri_ii_reply(&reply), None);
        reply[5] = 50;
        reply[2] = 0x05;
        assert_eq!(parse_raikiri_ii_reply(&reply), None);
        assert_eq!(parse_raikiri_ii_reply(&reply[..8]), None);
        assert_eq!(parse_raikiri_ii_reply(&req), None);

        // Mouse FF AA error triggers one 40 ms wait and retry; keyboard FF AA stops immediately.
        let mut err_pkt = vec![0u8; 64];
        err_pkt[..3].copy_from_slice(&[0x03, 0xFF, 0xAA]);
        let mut ok_pkt = vec![0u8; 64];
        ok_pkt[..6].copy_from_slice(&[0x03, 0x12, 0x07, 0x00, 0x00, 62]);
        let io = MockAsusIo::new(vec![err_pkt, ok_pkt]);
        let budget = Budget::new(900);
        let cancel = AtomicBool::new(false);
        let query = AsusRogQuery::Mouse { report_id: 0x03 };
        let res = asus_transact_with_retry(&io, query, 64, 64, &budget, &cancel)
            .expect("retry after FF AA succeeds");
        assert_eq!(
            parse_asus_rog_reply_for_pid(0x1A94, query, &res),
            Some((62, false))
        );
        assert_eq!(*io.writes.borrow(), 2);
        assert_eq!(*io.waits.borrow(), vec![40]);

        let mut kb_err = vec![0u8; 64];
        kb_err[..3].copy_from_slice(&[0x02, 0xFF, 0xAA]);
        let kb_io = MockAsusIo::new(vec![kb_err]);
        assert_eq!(
            asus_transact_with_retry(
                &kb_io,
                AsusRogQuery::Keyboard { report_id: 0x02 },
                64,
                64,
                &budget,
                &cancel
            ),
            None
        );
        assert_eq!(*kb_io.writes.borrow(), 1);
        assert!(kb_io.waits.borrow().is_empty());
    }
}
