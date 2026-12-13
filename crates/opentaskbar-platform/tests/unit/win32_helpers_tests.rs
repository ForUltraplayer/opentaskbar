// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::cast_lossless)]
use super::*;

#[test]
fn wide_is_null_terminated_and_preserves_non_ascii() {
    assert_eq!(wide(""), vec![0]);
    assert_eq!(wide("AB"), vec![b'A' as u16, b'B' as u16, 0]);
    assert_eq!(wide("ğ"), vec![0x011F, 0]);
}

#[test]
fn wm_char_joins_surrogate_pairs_and_drops_lone_halves() {
    let mut pending = None;
    let units: Vec<u16> = "📅".encode_utf16().collect();
    assert_eq!(units.len(), 2);
    assert_eq!(decode_wm_char(&mut pending, u32::from(units[0])), None);
    assert_eq!(
        decode_wm_char(&mut pending, u32::from(units[1])),
        Some('📅')
    );
    assert_eq!(pending, None);

    // A low half on its own is not a character.
    assert_eq!(decode_wm_char(&mut pending, u32::from(units[1])), None);
    // An interrupted pair is dropped; the next character is unaffected.
    assert_eq!(decode_wm_char(&mut pending, u32::from(units[0])), None);
    assert_eq!(decode_wm_char(&mut pending, u32::from('ş')), Some('ş'));
    assert_eq!(decode_wm_char(&mut pending, u32::from(units[1])), None);
}
