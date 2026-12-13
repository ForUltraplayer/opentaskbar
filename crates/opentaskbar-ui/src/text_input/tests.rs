use super::{
    MAX_TEXT_CHARS, apply_keystroke, caret_phase, clamp_numeric, normalize_numeric, push_char,
};
use std::time::Duration;

#[test]
fn keystrokes_build_and_erase_text() {
    let mut buf = String::new();
    for c in ["w", "e", "a", "t", "h", "e", "r"] {
        assert!(apply_keystroke(&mut buf, c, None, false));
    }
    assert_eq!(buf, "weather");
    assert!(apply_keystroke(&mut buf, "backspace", None, false));
    assert_eq!(buf, "weathe");
    assert!(!apply_keystroke(&mut buf, "shift", None, false));
    assert!(!apply_keystroke(&mut buf, "enter", None, false));
}

#[test]
fn caret_blinks_once_per_system_period_without_staying_hidden() {
    let period = Duration::from_millis(1060);
    assert!(caret_phase(Duration::ZERO, period));
    assert!(caret_phase(Duration::from_millis(529), period));
    assert!(!caret_phase(Duration::from_millis(530), period));
    assert!(!caret_phase(Duration::from_millis(1059), period));
    assert!(caret_phase(Duration::from_millis(1060), period));
    // A zero period means the OS disabled blinking; keep the caret visible.
    assert!(caret_phase(Duration::from_millis(999), Duration::ZERO));
}

#[test]
fn numeric_fields_reject_letters_and_clamp() {
    let mut buf = String::new();
    assert!(apply_keystroke(&mut buf, "1", None, true));
    assert!(apply_keystroke(&mut buf, "4", None, true));
    assert!(!apply_keystroke(&mut buf, "x", None, true));
    assert_eq!(buf, "14");
    clamp_numeric(&mut buf, 1.0, 10.0);
    assert_eq!(buf, "10");
}

#[test]
fn reversed_and_non_finite_bounds_never_panic() {
    let mut buf = "50".to_owned();
    normalize_numeric(&mut buf, 10.0, 1.0);
    assert_eq!(
        buf, "10",
        "reversed bounds are normalized, not passed to clamp"
    );

    let mut buf = "50".to_owned();
    normalize_numeric(&mut buf, f64::NAN, 10.0);
    assert_eq!(buf, "50", "a non-finite bound leaves the value untouched");

    let mut buf = "3.5".to_owned();
    normalize_numeric(&mut buf, 0.0, 1.0);
    assert_eq!(buf, "1");
}

#[test]
fn both_engines_share_the_unicode_character_limit() {
    let mut buf = "é".repeat(MAX_TEXT_CHARS - 1);
    assert!(push_char(&mut buf, 'ğ', false, MAX_TEXT_CHARS));
    assert_eq!(buf.chars().count(), MAX_TEXT_CHARS);
    assert!(!push_char(&mut buf, 'x', false, MAX_TEXT_CHARS));
    assert_eq!(buf.chars().count(), MAX_TEXT_CHARS);
}

#[test]
fn numeric_helpers_reject_duplicate_sign_and_separator() {
    let mut buf = String::new();
    assert!(push_char(&mut buf, '-', true, MAX_TEXT_CHARS));
    assert!(!push_char(&mut buf, '-', true, MAX_TEXT_CHARS));
    assert!(!push_char(&mut buf, '.', true, MAX_TEXT_CHARS));
    assert!(push_char(&mut buf, '5', true, MAX_TEXT_CHARS));
    assert!(push_char(&mut buf, '.', true, MAX_TEXT_CHARS));
    assert!(!push_char(&mut buf, '.', true, MAX_TEXT_CHARS));
    assert!(push_char(&mut buf, '5', true, MAX_TEXT_CHARS));
    assert_eq!(buf, "-5.5");
    normalize_numeric(&mut buf, 0.0, 10.0);
    assert_eq!(buf, "0");
}
