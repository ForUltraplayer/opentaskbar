#![allow(clippy::undocumented_unsafe_blocks)]
//! Additional USB/HID wireless headset battery readers (group 2):
//! - AULA A7Pro (`38A6:0001`): interface 0 `0xFF90:0x0001`, 64 B `55 65 01` with strict
//!   `"AULA-A7Pro"` product-string guard.
//! - Akko Verge S9 Ultra (`36EB:1087` rx, `36EB:0087` USB cable presence): `008C:0001` or
//!   `000C:0001`, 64 B Report `0x02` with reflected `0x8005` CRC-16 BE.
//! - DARKRIM SHADOW (`3654:6901`): interface 3 `0xFF02:0x0002`, 65 B unnumbered `FE` + TLV
//!   with CRC-16/CCITT-FALSE BE.
//! - Lenovo Wireless VoIP Headset (`17EF:A07D`): interface 3 `0xFF07:0x0222`, 61 B
//!   `SetFeature(0x24)` + Input Report `0x27`.
//! - IO Graphite 2 Pro Wireless (`4C4A:4155`): strict multi-layer collision guard (single
//!   instance, `&mi_00&col02#`, `FF22:0001`, `0/0/64`, `n_feature_value_caps == 1`,
//!   `bcdDevice == 0x0012`, exact `"Graphite 2 Pro Wireless"`, build `0309` version & pointer
//!   checks before reading power struct).

use crate::wireless_battery::vendors::*;

pub const AULA_AUDIO_VID: u16 = 0x38A6;
pub const AULA_A7PRO_PID: u16 = 0x0001;
pub const AKKO_AUDIO_VID: u16 = 0x36EB;
pub const AKKO_S9_ULTRA_RX_PID: u16 = 0x1087;
pub const AKKO_S9_ULTRA_CABLE_PID: u16 = 0x0087;
pub const DARKRIM_VID: u16 = 0x3654;
pub const DARKRIM_SHADOW_PID: u16 = 0x6901;
pub const LENOVO_VID: u16 = 0x17EF;
pub const LENOVO_VOIP_PID: u16 = 0xA07D;
pub const JIELI_VID: u16 = 0x4C4A;
pub const IO_GRAPHITE_2_PRO_PID: u16 = 0x4155;

const AULA_A7PRO_PRODUCT: &str = "AULA-A7Pro";
const IO_GRAPHITE_PRODUCT: &str = "Graphite 2 Pro Wireless";
const LENOVO_REPORT_LEN: usize = 61;
const AKKO_CACHE_TTL: Duration = Duration::from_secs(300);

const IO_GRAPHITE_VER_EXPECTED: [u8; 12] = [
    0xAA, 0x01, 0x00, 0x00, 0x03, 0x09, 0xFF, 0x25, 0x12, 0x04, 0x17, 0x08,
];
const IO_GRAPHITE_PTR_EXPECTED: [u8; 9] = [0xAA, 0x03, 0x04, 0xC0, 0xF9, 0x00, 0x01, 0xF9, 0xF8];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MiscUsb2Protocol {
    AulaA7Pro,
    AkkoS9Rx,
    AkkoS9CablePresence,
    DarkrimShadow,
    LenovoVoip,
    IoGraphite2Pro,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MiscUsb2Profile {
    pub vid: u16,
    pub pid: u16,
    pub protocol: MiscUsb2Protocol,
    pub default_name: &'static str,
    pub prefix: &'static str,
}

const MISC_USB2_PROFILES: &[MiscUsb2Profile] = &[
    MiscUsb2Profile {
        vid: AULA_AUDIO_VID,
        pid: AULA_A7PRO_PID,
        protocol: MiscUsb2Protocol::AulaA7Pro,
        default_name: "AULA A7Pro",
        prefix: "aula",
    },
    MiscUsb2Profile {
        vid: AKKO_AUDIO_VID,
        pid: AKKO_S9_ULTRA_RX_PID,
        protocol: MiscUsb2Protocol::AkkoS9Rx,
        default_name: "Akko Verge S9 Ultra",
        prefix: "akko",
    },
    MiscUsb2Profile {
        vid: AKKO_AUDIO_VID,
        pid: AKKO_S9_ULTRA_CABLE_PID,
        protocol: MiscUsb2Protocol::AkkoS9CablePresence,
        default_name: "Akko Verge S9 Ultra",
        prefix: "akko",
    },
    MiscUsb2Profile {
        vid: DARKRIM_VID,
        pid: DARKRIM_SHADOW_PID,
        protocol: MiscUsb2Protocol::DarkrimShadow,
        default_name: "DARKRIM SHADOW",
        prefix: "darkrim",
    },
    MiscUsb2Profile {
        vid: LENOVO_VID,
        pid: LENOVO_VOIP_PID,
        protocol: MiscUsb2Protocol::LenovoVoip,
        default_name: "Lenovo Wireless VoIP Headset",
        prefix: "lenovo",
    },
    MiscUsb2Profile {
        vid: JIELI_VID,
        pid: IO_GRAPHITE_2_PRO_PID,
        protocol: MiscUsb2Protocol::IoGraphite2Pro,
        default_name: "IO Graphite 2 Pro Wireless",
        prefix: "iographite",
    },
];

pub fn misc_usb2_audio_profile(vid: u16, pid: u16) -> Option<MiscUsb2Profile> {
    MISC_USB2_PROFILES
        .iter()
        .copied()
        .find(|p| p.vid == vid && p.pid == pid)
}

/// Exact collection gate shared between runtime probing and `--dump-wireless-hid`.
pub fn misc_usb2_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    let Some(profile) = misc_usb2_audio_profile(d.vid, d.pid) else {
        return Err("pid");
    };
    let mi = hid_interface_number(&d.path);
    match profile.protocol {
        MiscUsb2Protocol::AulaA7Pro => {
            if d.product.trim() != AULA_A7PRO_PRODUCT {
                return Err("product_string");
            }
            if mi.is_some_and(|n| n != 0) {
                return Err("interface");
            }
            if d.usage_page != 0xFF90 || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if d.input_len != 64 || d.output_len != 64 {
                return Err("report_length");
            }
            Ok("aula_a7pro_55")
        }
        MiscUsb2Protocol::AkkoS9Rx => {
            if !matches!(d.usage_page, 0x008C | 0x000C) || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if d.input_len != 64 || d.output_len != 64 {
                return Err("report_length");
            }
            if d.usage_page == 0x008C {
                Ok("akko_s9_008c")
            } else {
                Ok("akko_s9_000c")
            }
        }
        MiscUsb2Protocol::AkkoS9CablePresence => Ok("akko_s9_usb_presence"),
        MiscUsb2Protocol::DarkrimShadow => {
            if mi.is_some_and(|n| n != 3) {
                return Err("interface");
            }
            if d.usage_page != 0xFF02 || d.usage != 0x0002 {
                return Err("usage_page_or_usage");
            }
            if d.input_len != 65 || d.output_len != 65 {
                return Err("report_length");
            }
            Ok("darkrim_65")
        }
        MiscUsb2Protocol::LenovoVoip => {
            if mi.is_some_and(|n| n != 3) {
                return Err("interface");
            }
            if d.usage_page != 0xFF07 || d.usage != 0x0222 {
                return Err("usage_page_or_usage");
            }
            if usize::from(d.feature_len) != LENOVO_REPORT_LEN
                || usize::from(d.input_len) != LENOVO_REPORT_LEN
            {
                return Err("report_length");
            }
            Ok("lenovo_voip_61")
        }
        MiscUsb2Protocol::IoGraphite2Pro => {
            if d.product.trim() != IO_GRAPHITE_PRODUCT {
                return Err("product_string");
            }
            if mi.is_some_and(|n| n != 0) || !d.path.to_ascii_lowercase().contains("&mi_00&col02#")
            {
                return Err("interface");
            }
            if d.usage_page != 0xFF22 || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if d.input_len != 0 || d.output_len != 0 || d.feature_len != 64 {
                return Err("report_length");
            }
            Ok("io_graphite_aa")
        }
    }
}

// ---------------------------------------------------------------------------
// 1. AULA A7Pro (`38A6:0001`)
// ---------------------------------------------------------------------------

pub fn build_aula_a7pro_request() -> [u8; 64] {
    let mut frame = [0u8; 64];
    frame[0] = 0x55;
    frame[1] = 0x65;
    frame[2] = 0x01;
    frame
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AulaA7ProReply {
    pub level: u8,
    pub charging: bool,
    pub full: bool,
}

pub fn parse_aula_a7pro_reply(raw: &[u8]) -> Option<AulaA7ProReply> {
    if raw.len() < 4 || raw[0] != 0x55 || raw[1] != 0x65 || raw[2] > 100 {
        return None;
    }
    let level = raw[2];
    match raw[3] {
        0x02 => Some(AulaA7ProReply {
            level,
            charging: false,
            full: false,
        }),
        0x00 => Some(AulaA7ProReply {
            level,
            charging: level < 100,
            full: level == 100,
        }),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// 2. Akko Verge S9 Ultra (`36EB:1087` / `0087`)
// ---------------------------------------------------------------------------

/// Akko S9 Ultra CRC-16: `init = 0xFFFF`, right-shift with literal `0x8005` on LSB.
pub fn akko_s9_crc16(data: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &b in data {
        crc ^= u16::from(b);
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0x8005;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}

pub fn build_akko_s9_request(cmd: u8) -> [u8; 64] {
    let mut frame = [0u8; 64];
    frame[0] = 0x02;
    frame[1] = cmd;
    frame[2] = 0x01;
    let crc = akko_s9_crc16(&frame[..62]);
    frame[62..64].copy_from_slice(&crc.to_be_bytes());
    frame
}

pub fn parse_akko_s9_reply(raw: &[u8], expected_cmd: u8) -> Option<u8> {
    if raw.len() != 64 || raw[0] != 0x02 || raw[1] != expected_cmd || raw[2] != 0x01 {
        return None;
    }
    let got_crc = u16::from_be_bytes([raw[62], raw[63]]);
    if got_crc != akko_s9_crc16(&raw[..62]) {
        return None;
    }
    Some(raw[4])
}

// ---------------------------------------------------------------------------
// 3. DARKRIM SHADOW (`3654:6901`)
// ---------------------------------------------------------------------------

/// CRC-16/CCITT-FALSE (`poly = 0x1021`, `init = 0xFFFF`).
pub fn darkrim_crc16_ccitt_false(data: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &b in data {
        crc ^= u16::from(b) << 8;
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

/// Builds the 65-byte unnumbered DARKRIM SHADOW query for `seq` (`1..=15`).
pub fn build_darkrim_request(seq: u8) -> [u8; 65] {
    let safe_seq = if (1..=15).contains(&seq) { seq } else { 1 };
    let mut frame = [0u8; 65];
    frame[0] = 0x00;
    frame[1..12].copy_from_slice(&[
        0xFE, safe_seq, 0x10, 0x00, 0x01, 0x00, 0x01, 0x02, 0x00, 0x01, 0x00,
    ]);
    let crc = darkrim_crc16_ccitt_false(&frame[1..12]);
    frame[12..14].copy_from_slice(&crc.to_be_bytes());
    frame
}

/// Decodes a DARKRIM SHADOW reply (with or without leading `0x00` report ID) for `seq`.
pub fn parse_darkrim_reply(raw: &[u8], expected_seq: u8) -> Option<(u8, bool)> {
    let r = if raw.len() >= 2 && raw[0] == 0x00 && raw[1] == 0xFE {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 11 || r[..6] != [0xFE, expected_seq, 0x10, 0x00, 0x02, 0x00] || r[6] > 1 {
        return None;
    }
    let tlv_len = usize::from(u16::from_le_bytes([r[7], r[8]]));
    if tlv_len > 53 || 11 + tlv_len > r.len() {
        return None;
    }
    let got_crc = u16::from_be_bytes([r[9 + tlv_len], r[10 + tlv_len]]);
    if got_crc != darkrim_crc16_ccitt_false(&r[..9 + tlv_len]) {
        return None;
    }
    let mut pos = 9usize;
    let end = 9 + tlv_len;
    while pos + 2 <= end {
        let kind = r[pos];
        let size = usize::from(r[pos + 1]);
        if pos + 2 + size > end {
            break;
        }
        if kind == 0x01 && size == 0x01 {
            let b = r[pos + 2];
            let level = b & 0x7F;
            if level <= 100 {
                return Some((level, (b & 0x80) != 0));
            }
        }
        pos += 2 + size;
    }
    None
}

// ---------------------------------------------------------------------------
// 4. Lenovo Wireless VoIP Headset (`17EF:A07D`)
// ---------------------------------------------------------------------------

pub fn build_lenovo_voip_feature_request() -> [u8; LENOVO_REPORT_LEN] {
    let mut frame = [0u8; LENOVO_REPORT_LEN];
    frame[0] = 0x24;
    frame[1] = 0x01;
    frame
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LenovoVoipReply {
    Level(u8),
    Offline,
    Ignore,
}

pub fn parse_lenovo_voip_reply(raw: &[u8]) -> LenovoVoipReply {
    if raw.len() != LENOVO_REPORT_LEN || raw[0] != 0x27 || raw[1] != 0x01 {
        return LenovoVoipReply::Ignore;
    }
    if raw[2] != 0x00 {
        return LenovoVoipReply::Offline;
    }
    if raw[7] <= 100 {
        return LenovoVoipReply::Level(raw[7]);
    }
    LenovoVoipReply::Ignore
}

// ---------------------------------------------------------------------------
// 5. IO Graphite 2 Pro Wireless (`4C4A:4155`)
// ---------------------------------------------------------------------------

pub fn build_io_graphite_version_request() -> [u8; 64] {
    let mut frame = [0u8; 64];
    frame[0] = 0xAA;
    frame[1] = 0x01;
    frame
}

pub fn build_io_graphite_read_request(read_len: u8, addr_be: u32) -> [u8; 64] {
    let mut frame = [0u8; 64];
    frame[..5].copy_from_slice(&[0xAA, 0x03, 0x00, 0x01, read_len]);
    frame[5..9].copy_from_slice(&addr_be.to_be_bytes());
    frame
}

pub fn validate_io_graphite_version(raw: &[u8]) -> bool {
    raw.len() == 64 && raw[..12] == IO_GRAPHITE_VER_EXPECTED
}

pub fn validate_io_graphite_pointer(raw: &[u8]) -> bool {
    raw.len() == 64 && raw[..9] == IO_GRAPHITE_PTR_EXPECTED
}

/// Validates and parses the 16-byte IO Graphite 2 Pro power struct read at `0x0100F9D0`.
/// Requires exact `cutoff == 3_400_000`, `low == 3_600_000`, `voltage_uv in 2_600_000..=4_550_000`,
/// and `percent <= 100`.
pub fn parse_io_graphite_power_struct(raw: &[u8]) -> Option<(u8, u16)> {
    if raw.len() != 64 || raw[..3] != [0xAA, 0x03, 0x10] {
        return None;
    }
    let cutoff = u32::from_le_bytes([raw[3], raw[4], raw[5], raw[6]]);
    let low = u32::from_le_bytes([raw[7], raw[8], raw[9], raw[10]]);
    let voltage_uv = u32::from_le_bytes([raw[11], raw[12], raw[13], raw[14]]);
    let percent = u32::from_le_bytes([raw[15], raw[16], raw[17], raw[18]]);
    if cutoff != 3_400_000
        || low != 3_600_000
        || !(2_600_000..=4_550_000).contains(&voltage_uv)
        || percent > 100
    {
        return None;
    }
    Some((percent as u8, (voltage_uv / 1000) as u16))
}

// ---------------------------------------------------------------------------
// State & Live Probing
// ---------------------------------------------------------------------------

static AKKO_S9_CACHE: OnceLock<Mutex<Option<(u8, Instant)>>> = OnceLock::new();
static DARKRIM_NEXT_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn clear_misc_usb2_state() {
    if let Some(lock) = AKKO_S9_CACHE.get() {
        *lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}

fn next_darkrim_seq() -> u8 {
    ((DARKRIM_NEXT_SEQ.fetch_add(1, Ordering::Relaxed) % 15) as u8) + 1
}

fn sleep_cancellable(ms: u64, cancel: &AtomicBool, budget: &Budget) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if budget.expired(cancel) {
            return false;
        }
        let step = end
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(20) as u32;
        if step > 0 {
            unsafe { Sleep(step) };
        }
    }
    !budget.expired(cancel)
}

fn drain_input_reports(session: &HidSession, buf_len: usize) {
    let mut scratch = vec![0u8; buf_len];
    for _ in 0..8 {
        if session.read_report(&mut scratch, 1).is_none() {
            break;
        }
    }
}

fn display_name(d: &HidDevice, fallback: &str) -> String {
    let trimmed = d.product.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn probe_aula_a7pro(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> Option<AulaA7ProReply> {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    drain_input_reports(&session, 64);
    let req = build_aula_a7pro_request();
    let mut resp = [0u8; 64];
    let wait_ms = budget.remaining_ms().min(450);
    if wait_ms < 40 {
        return None;
    }
    let n = session.transact_bounded(
        &req,
        &mut resp,
        wait_ms,
        16,
        |pkt| parse_aula_a7pro_reply(pkt).is_some(),
        cancel,
    )?;
    parse_aula_a7pro_reply(&resp[..n])
}

fn akko_exchange(
    session: &HidSession,
    cmd: u8,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<u8> {
    let req = build_akko_s9_request(cmd);
    let mut resp = [0u8; 64];
    for attempt in 0..2u8 {
        if attempt > 0 && !sleep_cancellable(50, cancel, budget) {
            return None;
        }
        let wait_ms = budget.remaining_ms().min(300);
        if wait_ms < 40 {
            return None;
        }
        if let Some(n) = session.transact_bounded(
            &req,
            &mut resp,
            wait_ms,
            12,
            |pkt| parse_akko_s9_reply(pkt, cmd).is_some(),
            cancel,
        ) && let Some(val) = parse_akko_s9_reply(&resp[..n], cmd)
        {
            return Some(val);
        }
    }
    None
}

fn probe_akko_s9_rx(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> Option<u8> {
    if budget.expired(cancel) || budget.remaining_ms() < 100 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    drain_input_reports(&session, 64);
    let link = akko_exchange(&session, 0x10, budget, cancel)?;
    if link != 1 {
        return None;
    }
    let level = akko_exchange(&session, 0x12, budget, cancel)?;
    if !(1..=100).contains(&level) {
        return None;
    }
    let mut cache = AKKO_S9_CACHE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *cache = Some((level, Instant::now()));
    drop(cache);
    Some(level)
}

fn probe_darkrim_shadow(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> Option<(u8, bool)> {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    drain_input_reports(&session, 65);
    let seq = next_darkrim_seq();
    let req = build_darkrim_request(seq);
    let mut resp = [0u8; 65];
    let wait_ms = budget.remaining_ms().min(500);
    if wait_ms < 40 {
        return None;
    }
    let n = session.transact_bounded(
        &req,
        &mut resp,
        wait_ms,
        16,
        |pkt| parse_darkrim_reply(pkt, seq).is_some(),
        cancel,
    )?;
    parse_darkrim_reply(&resp[..n], seq)
}

fn probe_lenovo_voip(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> LenovoVoipReply {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return LenovoVoipReply::Ignore;
    }
    let Some(session) = HidSession::open(&d.path, false) else {
        return LenovoVoipReply::Ignore;
    };
    drain_input_reports(&session, LENOVO_REPORT_LEN);
    let req = build_lenovo_voip_feature_request();
    if !session.set_feature(&req) {
        return LenovoVoipReply::Ignore;
    }
    let mut resp = [0u8; LENOVO_REPORT_LEN];
    let wait_ms = budget.remaining_ms().min(500);
    if wait_ms < 40 {
        return LenovoVoipReply::Ignore;
    }
    let Some(n) = read_until_valid(
        &mut resp,
        wait_ms,
        16,
        |buf, rem| session.read_report(buf, rem),
        |pkt| !matches!(parse_lenovo_voip_reply(pkt), LenovoVoipReply::Ignore),
        cancel,
    ) else {
        return LenovoVoipReply::Ignore;
    };
    parse_lenovo_voip_reply(&resp[..n])
}

/// Verifies the additional hardware-level IO Graphite 2 Pro guards (`bcdDevice == 0x0012`
/// and `number_feature_value_caps == 1`) before sending any Feature `0xAA` write.
fn verify_io_graphite_hw_guards(session: &HidSession) -> bool {
    let mut attrs = HiddAttributes {
        size: size_of::<HiddAttributes>() as u32,
        ..Default::default()
    };
    if unsafe { HidD_GetAttributes(session.handle.raw(), &raw mut attrs) } == 0 {
        return false;
    }
    if attrs.vendor_id != JIELI_VID
        || attrs.product_id != IO_GRAPHITE_2_PRO_PID
        || attrs.version_number != 0x0012
    {
        return false;
    }
    let mut pp = 0isize;
    if unsafe { HidD_GetPreparsedData(session.handle.raw(), &raw mut pp) } == 0 || pp == 0 {
        return false;
    }
    let mut caps: HidpCaps = unsafe { std::mem::zeroed() };
    let ok = unsafe { HidP_GetCaps(pp, &raw mut caps) } == HIDP_STATUS_SUCCESS
        && caps.number_feature_value_caps == 1
        && caps.feature_report_byte_length == 64
        && caps.input_report_byte_length == 0
        && caps.output_report_byte_length == 0;
    unsafe { HidD_FreePreparsedData(pp) };
    ok
}

fn io_graphite_exchange(
    session: &HidSession,
    req: &[u8; 64],
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<[u8; 64]> {
    if budget.expired(cancel) || budget.remaining_ms() < 310 {
        return None;
    }
    if !session.set_feature(req) {
        return None;
    }
    if !sleep_cancellable(300, cancel, budget) {
        return None;
    }
    let mut resp = [0u8; 64];
    resp[0] = 0xAA;
    session.get_feature(&mut resp).then_some(resp)
}

fn probe_io_graphite(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> Option<u8> {
    if budget.expired(cancel) || budget.remaining_ms() < 930 {
        return None;
    }
    let session = HidSession::open(&d.path, true)?;
    if !verify_io_graphite_hw_guards(&session) {
        return None;
    }
    let r1 = io_graphite_exchange(
        &session,
        &build_io_graphite_version_request(),
        budget,
        cancel,
    )?;
    if !validate_io_graphite_version(&r1) {
        return None;
    }
    let r2 = io_graphite_exchange(
        &session,
        &build_io_graphite_read_request(0x04, 0x0100_F9F8),
        budget,
        cancel,
    )?;
    if !validate_io_graphite_pointer(&r2) {
        return None;
    }
    let r3 = io_graphite_exchange(
        &session,
        &build_io_graphite_read_request(0x10, 0x0100_F9D0),
        budget,
        cancel,
    )?;
    parse_io_graphite_power_struct(&r3).map(|(pct, _mv)| pct)
}

/// Probes connected AULA A7Pro, Akko Verge S9 Ultra, DARKRIM SHADOW, Lenovo VoIP, and
/// IO Graphite 2 Pro headsets. Zero I/O when absent or vendor-disabled.
pub fn probe_misc_usb2_audio_with_emit(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    if budget.expired(cancel) {
        return;
    }

    let akko_cable_present = devices
        .iter()
        .any(|d| d.vid == AKKO_AUDIO_VID && d.pid == AKKO_S9_ULTRA_CABLE_PID);
    let io_graphite_matches = devices
        .iter()
        .filter(|d| {
            d.vid == JIELI_VID
                && d.pid == IO_GRAPHITE_2_PRO_PID
                && misc_usb2_collection_match(d).is_ok()
        })
        .count();

    let mut akko_emitted = false;
    if akko_cable_present && !policy.is_vid_disabled(AKKO_AUDIO_VID, "Akko") {
        let cached_level = {
            let guard = AKKO_S9_CACHE
                .get_or_init(|| Mutex::new(None))
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let val = guard
                .filter(|(_, ts)| ts.elapsed() <= AKKO_CACHE_TTL)
                .map(|(lvl, _)| lvl);
            drop(guard);
            val
        };
        let id = format!("akko:{AKKO_AUDIO_VID:04X}:{AKKO_S9_ULTRA_RX_PID:04X}:paired");
        let mut row = reading_with_meta(
            id,
            "Akko Verge S9 Ultra".to_owned(),
            cached_level.map_or(-1.0, |v| percent_01(i32::from(v))),
            true,
            true,
            BatterySource::StandardHid,
            WirelessDeviceKind::Headphones,
            None,
        );
        if cached_level.is_none() {
            row.level_01 = -1.0;
        }
        emit(row);
        akko_emitted = true;
    }

    if policy.listen_only {
        return;
    }

    let mut candidates: Vec<(&HidDevice, MiscUsb2Profile)> = devices
        .iter()
        .filter_map(|d| {
            let profile = misc_usb2_audio_profile(d.vid, d.pid)?;
            if profile.protocol == MiscUsb2Protocol::AkkoS9CablePresence {
                return None;
            }
            misc_usb2_collection_match(d).ok()?;
            Some((d, profile))
        })
        .collect();
    if candidates.is_empty() {
        return;
    }
    // Akko S9 Ultra: prefer 0x008C:0x0001 over 0x000C:0x0001.
    candidates.sort_by_key(|(d, _)| if d.usage_page == 0x008C { 0u8 } else { 1u8 });

    let mut seen: HashSet<String> = HashSet::new();
    for (d, profile) in candidates {
        if budget.expired(cancel) {
            break;
        }
        if profile.protocol == MiscUsb2Protocol::IoGraphite2Pro {
            if io_graphite_matches != 1
                || policy.has_disabled_token("io")
                || policy.has_disabled_token("graphite")
                || policy.has_disabled_token("iographite")
            {
                continue;
            }
        } else if policy.is_vid_disabled(d.vid, profile.default_name) {
            continue;
        }
        if profile.protocol == MiscUsb2Protocol::AkkoS9Rx && akko_emitted {
            continue;
        }
        let id = if profile.protocol == MiscUsb2Protocol::AkkoS9Rx {
            format!("akko:{AKKO_AUDIO_VID:04X}:{AKKO_S9_ULTRA_RX_PID:04X}:paired")
        } else {
            d.id(profile.prefix)
        };
        if seen.contains(&id) {
            continue;
        }
        let name = display_name(d, profile.default_name);
        match profile.protocol {
            MiscUsb2Protocol::AulaA7Pro => {
                if let Some(reply) = probe_aula_a7pro(d, budget, cancel) {
                    seen.insert(id.clone());
                    emit(reading_with_meta(
                        id,
                        name,
                        percent_01(i32::from(reply.level)),
                        true,
                        reply.charging || reply.full,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
            }
            MiscUsb2Protocol::AkkoS9Rx => {
                if let Some(level) = probe_akko_s9_rx(d, budget, cancel) {
                    seen.insert(id.clone());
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
            MiscUsb2Protocol::DarkrimShadow => {
                if let Some((level, charging)) = probe_darkrim_shadow(d, budget, cancel) {
                    seen.insert(id.clone());
                    emit(reading_with_meta(
                        id,
                        name,
                        percent_01(i32::from(level)),
                        true,
                        charging,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
            }
            MiscUsb2Protocol::LenovoVoip => match probe_lenovo_voip(d, budget, cancel) {
                LenovoVoipReply::Level(level) => {
                    seen.insert(id.clone());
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
                LenovoVoipReply::Offline => {
                    seen.insert(id);
                }
                LenovoVoipReply::Ignore => {}
            },
            MiscUsb2Protocol::IoGraphite2Pro => {
                if let Some(level) = probe_io_graphite(d, budget, cancel) {
                    seen.insert(id.clone());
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
            MiscUsb2Protocol::AkkoS9CablePresence => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn hid(
        vid: u16,
        pid: u16,
        page: u16,
        usage: u16,
        in_len: u16,
        out_len: u16,
        feat_len: u16,
        product: &str,
        path: &str,
    ) -> HidDevice {
        HidDevice {
            path: path.to_owned(),
            vid,
            pid,
            usage_page: page,
            usage,
            input_len: in_len,
            output_len: out_len,
            feature_len: feat_len,
            product: product.to_owned(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn misc_usb2_product_guards_and_collections() {
        // AULA A7Pro: exact "AULA-A7Pro" required (rejects AULA A700)
        assert_eq!(
            misc_usb2_collection_match(&hid(
                AULA_AUDIO_VID,
                AULA_A7PRO_PID,
                0xFF90,
                0x0001,
                64,
                64,
                0,
                "AULA-A7Pro",
                r"\\?\HID#VID_38A6&PID_0001&MI_00#1"
            )),
            Ok("aula_a7pro_55")
        );
        assert_eq!(
            misc_usb2_collection_match(&hid(
                AULA_AUDIO_VID,
                AULA_A7PRO_PID,
                0xFF90,
                0x0001,
                64,
                64,
                0,
                "AULA-A700",
                r"\\?\HID#VID_38A6&PID_0001&MI_00#1"
            )),
            Err("product_string")
        );

        // Lenovo VoIP: exact 61/61 (NOT 64!)
        assert_eq!(
            misc_usb2_collection_match(&hid(
                LENOVO_VID,
                LENOVO_VOIP_PID,
                0xFF07,
                0x0222,
                61,
                0,
                61,
                "",
                r"\\?\HID#VID_17EF&PID_A07D&MI_03#1"
            )),
            Ok("lenovo_voip_61")
        );
        assert_eq!(
            misc_usb2_collection_match(&hid(
                LENOVO_VID,
                LENOVO_VOIP_PID,
                0xFF07,
                0x0222,
                64,
                0,
                64,
                "",
                r"\\?\HID#VID_17EF&PID_A07D&MI_03#1"
            )),
            Err("report_length")
        );

        // IO Graphite 2 Pro (4C4A:4155): strict path, product, FF22:0001, 0/0/64
        assert_eq!(
            misc_usb2_collection_match(&hid(
                JIELI_VID,
                IO_GRAPHITE_2_PRO_PID,
                0xFF22,
                0x0001,
                0,
                0,
                64,
                "Graphite 2 Pro Wireless",
                r"\\?\HID#VID_4C4A&PID_4155&MI_00&COL02#7&1234#1"
            )),
            Ok("io_graphite_aa")
        );
        assert_eq!(
            misc_usb2_collection_match(&hid(
                JIELI_VID,
                IO_GRAPHITE_2_PRO_PID,
                0xFF22,
                0x0001,
                0,
                0,
                64,
                "Generic Jieli Headset",
                r"\\?\HID#VID_4C4A&PID_4155&MI_00&COL02#7&1234#1"
            )),
            Err("product_string")
        );
    }

    #[test]
    fn misc_usb2_five_protocol_vectors() {
        // Vector 1: AULA A7Pro (80% discharging, 70% charging, 0x07 rejected)
        assert_eq!(
            parse_aula_a7pro_reply(&[0x55, 0x65, 0x50, 0x02]),
            Some(AulaA7ProReply {
                level: 80,
                charging: false,
                full: false
            })
        );
        assert_eq!(
            parse_aula_a7pro_reply(&[0x55, 0x65, 0x46, 0x00]),
            Some(AulaA7ProReply {
                level: 70,
                charging: true,
                full: false
            })
        );
        assert_eq!(parse_aula_a7pro_reply(&[0x55, 0x65, 0x50, 0x07]), None);

        // Vector 2: Akko S9 Ultra (reflected 0x8005 CRC-16 BE)
        let ak_link = build_akko_s9_request(0x10);
        assert_eq!(&ak_link[62..64], &[0x4B, 0x43]);
        let ak_bat = build_akko_s9_request(0x12);
        assert_eq!(&ak_bat[62..64], &[0x71, 0x12]);
        let mut ak_link_rep = [0u8; 64];
        ak_link_rep[..5].copy_from_slice(&[0x02, 0x10, 0x01, 0x00, 0x01]);
        ak_link_rep[62..64].copy_from_slice(&[0x71, 0xE1]);
        assert_eq!(parse_akko_s9_reply(&ak_link_rep, 0x10), Some(1));
        let mut ak_bat_rep = [0u8; 64];
        ak_bat_rep[..5].copy_from_slice(&[0x02, 0x12, 0x01, 0x00, 0x4A]);
        ak_bat_rep[62..64].copy_from_slice(&[0x79, 0xAF]);
        assert_eq!(parse_akko_s9_reply(&ak_bat_rep, 0x12), Some(74));

        // Vector 3: DARKRIM SHADOW (CRC-16/CCITT-FALSE BE, TLV 0x01)
        let dr_req = build_darkrim_request(1);
        assert_eq!(
            &dr_req[..14],
            &[
                0x00, 0xFE, 0x01, 0x10, 0x00, 0x01, 0x00, 0x01, 0x02, 0x00, 0x01, 0x00, 0x45, 0x9F
            ]
        );
        let dr_rep1 = [
            0xFE, 0x01, 0x10, 0x00, 0x02, 0x00, 0x00, 0x03, 0x00, 0x01, 0x01, 0xC0, 0x4A, 0x98,
        ];
        assert_eq!(parse_darkrim_reply(&dr_rep1, 1), Some((64, true)));
        let dr_rep2 = [
            0x00, 0xFE, 0x03, 0x10, 0x00, 0x02, 0x00, 0x00, 0x03, 0x00, 0x01, 0x01, 0x58, 0xE8,
            0x9A,
        ];
        assert_eq!(parse_darkrim_reply(&dr_rep2, 3), Some((88, false)));

        // Vector 4: Lenovo VoIP (61 B: 85% online & r[2] == 1 offline)
        let lv_req = build_lenovo_voip_feature_request();
        assert_eq!(lv_req.len(), 61);
        assert_eq!(&lv_req[..2], &[0x24, 0x01]);
        let mut lv_ok = [0u8; 61];
        lv_ok[..8].copy_from_slice(&[0x27, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x55]);
        assert_eq!(parse_lenovo_voip_reply(&lv_ok), LenovoVoipReply::Level(85));
        let mut lv_off = [0u8; 61];
        lv_off[..3].copy_from_slice(&[0x27, 0x01, 0x01]);
        assert_eq!(parse_lenovo_voip_reply(&lv_off), LenovoVoipReply::Offline);

        // Vector 5: IO Graphite 2 Pro (power struct at 0x0100F9D0 -> 90%, 4045 mV)
        let io_req3 = build_io_graphite_read_request(0x10, 0x0100_F9D0);
        assert_eq!(
            &io_req3[..9],
            &[0xAA, 0x03, 0x00, 0x01, 0x10, 0x01, 0x00, 0xF9, 0xD0]
        );
        let mut io_rep3 = [0u8; 64];
        io_rep3[..19].copy_from_slice(&[
            0xAA, 0x03, 0x10, 0x40, 0xE1, 0x33, 0x00, 0x80, 0xEE, 0x36, 0x00, 0xC8, 0xB8, 0x3D,
            0x00, 0x5A, 0x00, 0x00, 0x00,
        ]);
        assert_eq!(parse_io_graphite_power_struct(&io_rep3), Some((90, 4045)));
        // Wrong cutoff rejected
        let mut bad_cutoff = io_rep3;
        bad_cutoff[3] ^= 0x01;
        assert_eq!(parse_io_graphite_power_struct(&bad_cutoff), None);
    }
}
