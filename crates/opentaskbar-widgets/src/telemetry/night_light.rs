#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
use crate::telemetry::*;

pub const NIGHT_LIGHT_REG_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate";

pub const NL_ENVELOPE_PREFIX: [u8; 10] = [0x43, 0x42, 1, 0, 0x0A, 2, 1, 0, 0x2A, 6];
pub const NL_PAYLOAD_PREFIX: [u8; 3] = [0x2A, 0x2B, 0x0E];
pub const NL_BOND_HEADER: [u8; 4] = [0x43, 0x42, 1, 0];
pub const NL_EMPTY_ENVELOPE: [u8; 13] = [0x43, 0x42, 1, 0, 0x0A, 2, 1, 0, 0x2A, 0x2A, 0, 0, 0];
pub const NL_STORE_HEADER_SIZE: usize = 16;
const FILETIME_EPOCH_OFFSET_SECS: u64 = 11_644_473_600;
const FILETIME_TICKS_PER_SECOND: u64 = 10_000_000;
const WRITE_TIMESTAMP_INCREMENT_SECS: u64 = 2;
const MAX_MODIFIED_SECS: u64 = u64::MAX / FILETIME_TICKS_PER_SECOND
    - FILETIME_EPOCH_OFFSET_SECS
    - WRITE_TIMESTAMP_INCREMENT_SECS;

#[derive(Clone, Copy, Debug)]
pub struct NightLightState {
    pub(crate) on: bool,
    pub(crate) usable: bool,
    pub(crate) modified: u64,
    pub(crate) explicit_usable: bool,
    pub(crate) header_size: usize,
}

/// Reads one CompactBinary CloudStore record (`NightLightControl.TryRead`), accepting
/// 13-byte empty envelopes and real Windows 10/11 blobs with optional `ExplicitUsable` and
/// trailing schedule Bond fields.
pub fn decode_night_light_state(data: &[u8]) -> Option<NightLightState> {
    decode_night_light_state_with_tail(data).map(|(state, _, _)| state)
}

/// Decodes `NightLightState` together with the optional `0xD0 0x0A` schema version varint and
/// any unknown trailing Bond fields appearing before the final `0x00` struct terminator.
pub(crate) fn decode_night_light_state_with_tail(
    data: &[u8],
) -> Option<(NightLightState, u64, &[u8])> {
    if data.len() < NL_EMPTY_ENVELOPE.len() {
        return None;
    }
    let header_size = if data.len() >= NL_STORE_HEADER_SIZE && data.starts_with(&[2, 0, 0, 0]) {
        NL_STORE_HEADER_SIZE
    } else {
        0
    };
    let mut envelope = &data[header_size..];
    if envelope == NL_EMPTY_ENVELOPE {
        return Some((
            NightLightState {
                on: false,
                usable: true,
                modified: 0,
                explicit_usable: false,
                header_size,
            },
            2,
            &[],
        ));
    }
    envelope = envelope.strip_prefix(&NL_ENVELOPE_PREFIX)?;
    let (modified, rest) = read_varint(envelope)?;
    if modified > MAX_MODIFIED_SECS {
        return None;
    }
    let payload_section = rest.strip_prefix(&NL_PAYLOAD_PREFIX)?;
    let (length, body_with_tail) = read_varint(payload_section)?;
    if body_with_tail.len() < 3 || length != (body_with_tail.len() - 3) as u64 {
        return None;
    }
    let (payload, tail) = body_with_tail.split_at(body_with_tail.len() - 3);
    if tail != [0, 0, 0] {
        return None;
    }
    let mut rest = payload.strip_prefix(&NL_BOND_HEADER)?;
    let on = rest.starts_with(&[0x10, 0]);
    if on {
        rest = &rest[2..];
    }
    let mut schema_ver = 2u64;
    if rest.starts_with(&[0xD0, 0x0A]) {
        let (ver, next) = read_varint(&rest[2..])?;
        schema_ver = ver;
        rest = next;
    }
    if rest.starts_with(&[0xC6, 0x14]) {
        let (_, next) = read_varint(&rest[2..])?;
        rest = next;
    }
    let explicit_usable = rest.starts_with(&[0xC2, 0x1E]);
    let mut usable = true;
    if explicit_usable {
        rest = &rest[2..];
        usable = match rest.first() {
            Some(0) => false,
            Some(1) => true,
            _ => return None,
        };
        rest = &rest[1..];
    }
    // Bond struct payload must terminate with a `0x00` stop byte; preserve any unknown
    // trailing Bond fields (e.g. Win11 schedule/sunset metadata) verbatim.
    if rest.last() != Some(&0) {
        return None;
    }
    let trailing_bond = &rest[..rest.len() - 1];
    Some((
        NightLightState {
            on,
            usable,
            modified,
            explicit_usable,
            header_size,
        },
        schema_ver,
        trailing_bond,
    ))
}

pub fn read_varint(data: &[u8]) -> Option<(u64, &[u8])> {
    let mut value = 0u64;
    for (i, &byte) in data.iter().take(10).enumerate() {
        if i == 9 && byte > 1 {
            return None;
        }
        value |= u64::from(byte & 0x7f) << (i * 7);
        if byte & 0x80 == 0 {
            return Some((value, &data[i + 1..]));
        }
    }
    None
}

pub fn decode_night_light_on(data: &[u8]) -> Option<bool> {
    decode_night_light_state(data)
        .filter(|state| state.usable)
        .map(|state| state.on)
}

pub fn read_night_light() -> Option<bool> {
    let subkey: Vec<u16> = NIGHT_LIGHT_REG_PATH.encode_utf16().chain(Some(0)).collect();
    let val_name: Vec<u16> = "Data\0".encode_utf16().collect();
    unsafe {
        let mut hkey = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return None;
        }
        let mut ty: u32 = 0;
        let mut len: u32 = 0;
        let mut result = None;
        if RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            std::ptr::null_mut(),
            &mut len,
        ) == 0
            && ty == REG_BINARY
            && len > 0
            && len <= 4096
        {
            let mut buf = vec![0u8; len as usize];
            if RegQueryValueExW(
                hkey,
                val_name.as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                buf.as_mut_ptr(),
                &mut len,
            ) == 0
            {
                result = decode_night_light_on(&buf[..len as usize]);
            }
        }
        let _ = RegCloseKey(hkey);
        result
    }
}

/// Synthesizes a fresh Windows 10/11 CloudStore Night Light `Data` blob with its 16-byte
/// store header when the registry value is missing or empty.
pub fn synthesize_night_light_blob(on: bool) -> Option<Vec<u8>> {
    let now_secs = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let filetime = (now_secs + 11_644_473_600) * 10_000_000;
    let mut header = [0u8; NL_STORE_HEADER_SIZE];
    header[..4].copy_from_slice(&[2, 0, 0, 0]);
    header[4..12].copy_from_slice(&filetime.to_le_bytes());
    let body = encode_night_light_toggle(&[], on)?;
    let mut out = Vec::with_capacity(NL_STORE_HEADER_SIZE + body.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&body);
    Some(out)
}

/// Toggles an existing CloudStore `Data` blob (preserving header and trailing Bond fields),
/// or synthesizes an enabled blob when `orig` is empty. Returns `None` if the decoded blob
/// explicitly reports `usable == false`.
pub fn toggle_night_light_blob(orig: &[u8]) -> Option<Vec<u8>> {
    if orig.is_empty() {
        return synthesize_night_light_blob(true);
    }
    if let Some((state, _, _)) = decode_night_light_state_with_tail(orig) {
        if !state.usable {
            return None;
        }
        return encode_night_light_toggle(orig, !state.on);
    }
    None
}

pub fn toggle_night_light() -> bool {
    let subkey: Vec<u16> = NIGHT_LIGHT_REG_PATH.encode_utf16().chain(Some(0)).collect();
    let val_name: Vec<u16> = "Data\0".encode_utf16().collect();
    unsafe {
        let mut hkey = std::ptr::null_mut();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_READ | KEY_SET_VALUE,
            &mut hkey,
        ) != 0
        {
            return false;
        }
        let mut ty: u32 = 0;
        let mut len: u32 = 0;
        let query_status = RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            std::ptr::null_mut(),
            &mut len,
        );
        let encoded = if query_status == 0
            && ty == REG_BINARY
            && (NL_EMPTY_ENVELOPE.len() as u32..=4096).contains(&len)
        {
            let mut buf = vec![0u8; len as usize];
            if RegQueryValueExW(
                hkey,
                val_name.as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                buf.as_mut_ptr(),
                &mut len,
            ) == 0
            {
                buf.truncate(len as usize);
                toggle_night_light_blob(&buf)
            } else {
                None
            }
        } else if query_status != 0 || (ty == REG_BINARY && len == 0) {
            // CloudStore key exists but `Data` has never been written yet (or is empty).
            synthesize_night_light_blob(true)
        } else {
            None
        };
        let ok = if let Some(encoded) = encoded {
            RegSetValueExW(
                hkey,
                val_name.as_ptr(),
                0,
                REG_BINARY,
                encoded.as_ptr(),
                encoded.len() as u32,
            ) == 0
        } else {
            false
        };
        let _ = RegCloseKey(hkey);
        ok
    }
}

pub fn write_varint(out: &mut Vec<u8>, mut val: u64) {
    while val >= 0x80 {
        out.push(((val as u8) & 0x7f) | 0x80);
        val >>= 7;
    }
    out.push(val as u8);
}

pub fn encode_night_light_toggle(orig: &[u8], on: bool) -> Option<Vec<u8>> {
    let now_secs = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let decoded = if orig.is_empty() {
        None
    } else {
        Some(decode_night_light_state_with_tail(orig)?)
    };
    let state = decoded.map(|(s, _, _)| s);
    let schema_ver = decoded.map_or(2, |(_, ver, _)| ver);
    let trailing_bond = decoded.map_or(&[][..], |(_, _, tail)| tail);
    let header_size = state.map_or(0, |s| s.header_size);
    // Monotonic: CloudStore ignores a timestamp that is not newer than the last write.
    let modified = now_secs.max(state.map_or(0, |s| s.modified + WRITE_TIMESTAMP_INCREMENT_SECS));
    let filetime = modified
        .checked_add(FILETIME_EPOCH_OFFSET_SECS)?
        .checked_mul(FILETIME_TICKS_PER_SECOND)?;
    let mut payload = Vec::with_capacity(32 + trailing_bond.len());
    payload.extend_from_slice(&NL_BOND_HEADER);
    if on {
        payload.extend_from_slice(&[0x10, 0]);
    }
    payload.extend_from_slice(&[0xD0, 0x0A]);
    write_varint(&mut payload, schema_ver);
    payload.extend_from_slice(&[0xC6, 0x14]);
    write_varint(&mut payload, filetime);
    if state.is_some_and(|s| s.explicit_usable) {
        payload.extend_from_slice(&[0xC2, 0x1E, 1]);
    }
    if !trailing_bond.is_empty() {
        payload.extend_from_slice(trailing_bond);
    }
    payload.push(0);

    let mut out = Vec::with_capacity(orig.len() + 16);
    if header_size > 0 {
        out.extend_from_slice(&orig[..header_size]);
    }
    out.extend_from_slice(&NL_ENVELOPE_PREFIX);
    write_varint(&mut out, modified);
    out.extend_from_slice(&NL_PAYLOAD_PREFIX);
    write_varint(&mut out, payload.len() as u64);
    out.extend_from_slice(&payload);
    out.extend_from_slice(&[0, 0, 0]);
    Some(out)
}

#[cfg(test)]
mod bond_tests {
    use super::*;

    fn build_win11_blob(
        on: bool,
        modified: u64,
        explicit_usable: Option<bool>,
        trailing_bond: &[u8],
    ) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&NL_BOND_HEADER);
        if on {
            payload.extend_from_slice(&[0x10, 0x00]);
        }
        payload.extend_from_slice(&[0xD0, 0x0A, 0x02, 0xC6, 0x14]);
        write_varint(&mut payload, (modified + 11_644_473_600) * 10_000_000);
        if let Some(u) = explicit_usable {
            payload.extend_from_slice(&[0xC2, 0x1E, u8::from(u)]);
        }
        payload.extend_from_slice(trailing_bond);
        payload.push(0x00);

        let mut blob = vec![2, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 0];
        blob.extend_from_slice(&NL_ENVELOPE_PREFIX);
        write_varint(&mut blob, modified);
        blob.extend_from_slice(&NL_PAYLOAD_PREFIX);
        write_varint(&mut blob, payload.len() as u64);
        blob.extend_from_slice(&payload);
        blob.extend_from_slice(&[0, 0, 0]);
        blob
    }

    #[test]
    fn rejects_modified_timestamp_that_overflows_on_toggle() {
        let mut blob = build_win11_blob(false, 1_900_000_000, None, &[]);
        let offset = NL_STORE_HEADER_SIZE + NL_ENVELOPE_PREFIX.len();
        let mut oversized = Vec::new();
        write_varint(&mut oversized, MAX_MODIFIED_SECS + 1);
        let (_, remaining) = read_varint(&blob[offset..]).expect("original timestamp");
        let end = blob.len() - remaining.len();
        blob.splice(offset..end, oversized);

        assert!(decode_night_light_state(&blob).is_none());
        assert!(encode_night_light_toggle(&blob, true).is_none());
    }

    #[test]
    fn empty_13_byte_envelope_decodes_and_toggles_on() {
        assert_eq!(NL_EMPTY_ENVELOPE.len(), 13);
        let state = decode_night_light_state(&NL_EMPTY_ENVELOPE).expect("13-byte envelope");
        assert!(!state.on);
        assert!(state.usable);
        assert_eq!(state.header_size, 0);

        let toggled = toggle_night_light_blob(&NL_EMPTY_ENVELOPE).expect("toggle empty envelope");
        assert_eq!(decode_night_light_on(&toggled), Some(true));

        let mut with_header = vec![2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        with_header.extend_from_slice(&NL_EMPTY_ENVELOPE);
        let toggled_hdr = toggle_night_light_blob(&with_header).expect("toggle headed empty");
        assert_eq!(decode_night_light_on(&toggled_hdr), Some(true));
        assert!(toggled_hdr.starts_with(&[2, 0, 0, 0]));
    }

    #[test]
    fn standard_win11_blob_toggles_and_increments_timestamp() {
        let initial = build_win11_blob(false, 2_000_000_000, Some(true), &[]);
        let decoded = decode_night_light_state(&initial).expect("decode standard win11 blob");
        assert!(!decoded.on);
        assert!(decoded.explicit_usable);
        assert_eq!(decoded.header_size, NL_STORE_HEADER_SIZE);

        let turned_on = toggle_night_light_blob(&initial).expect("toggle on");
        let on_state = decode_night_light_state(&turned_on).expect("decode toggled on");
        assert!(on_state.on);
        assert!(on_state.explicit_usable);
        assert!(on_state.modified >= decoded.modified + 2);

        let turned_off = toggle_night_light_blob(&turned_on).expect("toggle off");
        let off_state = decode_night_light_state(&turned_off).expect("decode toggled off");
        assert!(!off_state.on);
        assert!(off_state.modified >= on_state.modified + 2);
    }

    #[test]
    fn win11_blob_with_trailing_schedule_bond_fields_preserves_tail() {
        // Extra Bond schedule fields (e.g. sunset/sunrise preview schedule metadata) before 0x00.
        let schedule_tail = [0xCA, 0x28, 0x0E, 0x01, 0xCF, 0x32, 0x15, 0x00, 0x01];
        let initial = build_win11_blob(true, 1_900_000_000, Some(true), &schedule_tail);
        let (state, _, tail) =
            decode_night_light_state_with_tail(&initial).expect("decode blob with schedule tail");
        assert!(state.on);
        assert_eq!(tail, schedule_tail);

        let toggled = toggle_night_light_blob(&initial).expect("toggle with trailing bond");
        let (next_state, _, next_tail) =
            decode_night_light_state_with_tail(&toggled).expect("re-decode toggled blob");
        assert!(!next_state.on);
        assert!(next_state.explicit_usable);
        assert_eq!(
            next_tail, schedule_tail,
            "unknown trailing Bond fields must be preserved verbatim"
        );
    }

    #[test]
    fn missing_or_empty_blob_synthesizes_valid_enabled_record() {
        let synth = toggle_night_light_blob(&[]).expect("synthesize enabled blob");
        assert!(synth.starts_with(&[2, 0, 0, 0]));
        assert_eq!(decode_night_light_on(&synth), Some(true));
        let state = decode_night_light_state(&synth).expect("decode synthesized blob");
        assert_eq!(state.header_size, NL_STORE_HEADER_SIZE);
    }
}
