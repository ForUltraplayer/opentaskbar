//! Tracks the virtual keys injected by shell chords so held modifiers can
//! always be released, even when a chord fails halfway through or a session
//! lock swallows the key-up events.
//!
//! `taskbar::send_chord` records every successful `SendInput` keydown with
//! [`note_down`] and every successful key-up with [`note_up`].
//! Cleanup snapshots still-owned keys in reverse order, and forgets them only
//! after their `SendInput` UP succeeds. A failed release remains eligible for
//! a subsequent session-unlock or shutdown retry.

use std::sync::Mutex;

/// Virtual keys currently believed to be held down by one of our chords.
/// Insertion order is preserved so key-ups can be injected in reverse order.
static HELD_KEYS: Mutex<Vec<u16>> = Mutex::new(Vec::new());

/// Records a successful keydown. Duplicate downs are ignored so a single key
/// never produces more than one key-up.
pub fn note_down(vk: u16) {
    let mut keys = HELD_KEYS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !keys.contains(&vk) {
        keys.push(vk);
    }
}

/// Forgets a key only after its synthetic key-up was delivered.
pub fn note_up(vk: u16) {
    HELD_KEYS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .retain(|&held| held != vk);
}

/// Snapshot the keys still owned by our synthetic chords, in release order.
/// Unlike `release_all`, a failed SendInput UP leaves its ownership recorded
/// so a later cleanup attempt can retry. Called only under CHORD_INJECTION.
pub fn held_for_release() -> Vec<u16> {
    HELD_KEYS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .rev()
        .copied()
        .collect()
}

/// Test-only reset of the held-key ledger, in original press order.
/// Callers inject a `KEYEVENTF_KEYUP` for each returned key. A second call
/// returns an empty vector, which makes this safe to use as a finally path.
#[cfg(test)]
pub fn release_all() -> Vec<u16> {
    HELD_KEYS
        .lock()
        .map(|mut keys| std::mem::take(&mut *keys))
        .unwrap_or_default()
}

/// Number of keys currently tracked. Exposed for diagnostics/tests.
pub fn held_count() -> usize {
    HELD_KEYS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .len()
}

#[cfg(test)]
#[path = "../tests/unit/modifiers_tests.rs"]
mod tests;
