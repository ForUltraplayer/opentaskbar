//! Guaranteed modifier release after secure-desktop / session transitions.
#![allow(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::cast_lossless)]

use std::sync::Mutex;

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput, VK_LCONTROL,
    VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, keybd_event,
};

#[cfg(test)]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_MENU, VK_SHIFT};
#[cfg(test)]
const VK_A_U16: u16 = 0x41;

#[cfg(test)]
static HELD_MODIFIERS: Mutex<Vec<u16>> = Mutex::new(Vec::new());

/// Generic `VK_SHIFT` / `VK_CONTROL` / `VK_MENU` are aliases: a key-up for the
/// alias does not reliably release a physical left/right key after a secure
/// desktop transition. Track the real keys instead.
const PHYSICAL_MODIFIERS: [u16; 8] = [
    VK_LSHIFT,
    VK_RSHIFT,
    VK_LCONTROL,
    VK_RCONTROL,
    VK_LMENU,
    VK_RMENU,
    VK_LWIN,
    VK_RWIN,
];

/// Maps a generic or physical modifier to the physical key we can release.
#[cfg(test)]
fn physical_modifier(vk: u16) -> Option<u16> {
    match vk {
        VK_SHIFT => Some(VK_LSHIFT),
        VK_CONTROL => Some(VK_LCONTROL),
        VK_MENU => Some(VK_LMENU),
        vk if PHYSICAL_MODIFIERS.contains(&vk) => Some(vk),
        _ => None,
    }
}

/// Extended-key flag: right Ctrl/Alt, both Win keys and the right Shift are
/// delivered with `KEYEVENTF_EXTENDEDKEY` on a standard US layout.
fn modifier_keyup(vk: u16) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as u16 };
    let extended = matches!(vk, VK_RCONTROL | VK_RMENU | VK_LWIN | VK_RWIN);
    let flags =
        KEYEVENTF_KEYUP | KEYEVENTF_SCANCODE | if extended { KEYEVENTF_EXTENDEDKEY } else { 0 };
    key_input(0, flags, scan)
}

/// Releases the most recently noted modifier first and drops duplicates, so a
/// key tracked both by `note_modifier_pressed` and `GetAsyncKeyState` gets one
/// physical key-up, not two.
fn release_order(keys: Vec<u16>) -> Vec<u16> {
    let mut out = Vec::with_capacity(keys.len());
    for vk in keys.into_iter().rev() {
        if !out.contains(&vk) {
            out.push(vk);
        }
    }
    out
}

/// Remembers a modifier pressed by a chord sender so `release_stuck_modifiers`
/// can clean it up if a keystroke is lost during a session lock transition.
#[cfg(test)]
pub fn note_modifier_pressed(vk: u16) {
    let Some(vk) = physical_modifier(vk) else {
        return;
    };
    if let Ok(mut held) = HELD_MODIFIERS.lock()
        && !held.contains(&vk)
    {
        held.push(vk);
    }
}

#[cfg(test)]
pub fn note_modifier_released(vk: u16) {
    let Some(vk) = physical_modifier(vk) else {
        return;
    };
    if let Ok(mut held) = HELD_MODIFIERS.lock() {
        held.retain(|&key| key != vk);
    }
}

fn physical_modifiers() -> Vec<u16> {
    PHYSICAL_MODIFIERS
        .into_iter()
        // SAFETY: `GetAsyncKeyState` is a read-only key-state query.
        .filter(|&vk| unsafe { GetAsyncKeyState(vk as i32) < 0 })
        .collect()
}

fn send_inputs(inputs: &[INPUT]) -> usize {
    // SAFETY: every INPUT is initialized and the count matches the slice length.
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        ) as usize
    }
}

fn keybd_fallback(vk: u16, scan: u16, flags: u32, extra: usize) {
    // SAFETY: plain scalars, no pointers.
    unsafe { keybd_event(vk as u8, scan as u8, flags, extra) };
}

/// Shared release implementation with injectable input sinks so the emitted
/// key-ups can be verified without synthesising real keystrokes in tests.
fn release_stuck_modifiers_with<H, F, G>(
    physical: &H,
    held: &Mutex<Vec<u16>>,
    send: &F,
    fallback: &G,
) where
    H: Fn() -> Vec<u16>,
    F: Fn(&[INPUT]) -> usize,
    G: Fn(u16, u16, u32, usize),
{
    let mut keys = physical();
    if let Ok(mut tracked) = held.lock() {
        for key in tracked.iter().copied() {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        tracked.clear();
    }
    let keys = release_order(keys);
    if keys.is_empty() {
        return;
    }
    let inputs: Vec<INPUT> = keys.iter().copied().map(modifier_keyup).collect();
    if send(&inputs) != inputs.len() {
        // Legacy fallback: same physical key-ups, accepted in more contexts.
        // `modifier_keyup` deliberately zeroes wVk and uses a scan code, so the
        // original virtual key must be passed through to `keybd_event`.
        for (vk, input) in keys.iter().zip(inputs.iter()) {
            // SAFETY: the INPUT was produced by `modifier_keyup` on this stack.
            let ki = unsafe { input.Anonymous.ki };
            fallback(*vk, ki.wScan, ki.dwFlags, ki.dwExtraInfo);
        }
    }
}

/// Releases every modifier we pressed plus any that are physically stuck down.
/// Called on session unlock, so a modifier lost during a secure-desktop
/// transition cannot leak into the next keystroke. `SendInput` emits real
/// scan-code key-ups; `keybd_event` is the fallback if UIPI blocks injection.
pub fn release_stuck_modifiers() {
    #[cfg(test)]
    let held = &HELD_MODIFIERS;
    #[cfg(not(test))]
    let held = &Mutex::new(Vec::new());
    release_stuck_modifiers_with(&physical_modifiers, held, &send_inputs, &keybd_fallback);
}

fn key_input(vk: u16, flags: u32, scan: u16) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

#[cfg(test)]
#[path = "../tests/unit/shell_shortcuts_ex_tests.rs"]
mod tests;
