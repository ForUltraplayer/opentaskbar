//! Native Win32 keyboard capture subclass for the GPUI Settings hotkey recorder.
//!
//! GPUI's `Keystroke` API does not expose raw Win32 virtual key codes, mutates shifted OEM/number
//! keys (e.g. `Ctrl+Shift+1` arrives as `!` with `shift=false`), and intercepts `Tab`/`Esc` at
//! the window level. Subclassing the Settings HWND captures the exact Win32 `(modifiers, vk)`
//! chord, swallows `WM_SYSKEYDOWN` (`Alt+...`) so Windows never beeps or opens the system menu,
//! swallows matching key-up events so releasing `Space`/`Enter` cannot re-trigger a GPUI button
//! click, and notifies the running dock process to suspend global hotkeys while recording.
#![allow(clippy::borrow_as_ptr)]
#![allow(clippy::cast_lossless)]

use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, MAPVK_VSC_TO_VK_EX, MapVirtualKeyW, VK_CONTROL, VK_F4, VK_LWIN, VK_MENU,
    VK_PROCESSKEY, VK_RWIN, VK_SHIFT, VK_TAB,
};
use windows_sys::Win32::UI::Shell::{
    DefSubclassProc, GetWindowSubclass, RemoveWindowSubclass, SetWindowSubclass,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, PostMessageW, RegisterWindowMessageW, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS,
    WM_NCDESTROY, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

/// Registered Win32 broadcast message used to suspend/resume global hotkeys in the dock process
/// while the Settings hotkey recorder is active (`wparam = 1` suspend / heartbeat, `0` resume).
pub const HOTKEY_CAPTURE_MSG_NAME: &str = "OpenTaskBarHotkeyCapture";

/// Unique `SetWindowSubclass` identifier (`"OTHK"`).
const SUBCLASS_ID: usize = 0x4F54_484B;

/// Modifier bit mask matching `opentaskbar_core::hotkey::Modifiers` / Win32 `RegisterHotKey`.
const MOD_ALT_BIT: u8 = 0x1;
const MOD_CONTROL_BIT: u8 = 0x2;
const MOD_SHIFT_BIT: u8 = 0x4;
const MOD_WIN_BIT: u8 = 0x8;

/// Raw keyboard events queued by the Win32 subclass for the GPUI Settings view to consume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureEvent {
    /// Live held modifier bitmask (`Alt=0x1 | Ctrl=0x2 | Shift=0x4 | Win=0x8`).
    Modifiers(u8),
    /// Non-modifier key press with the live modifier bitmask and Win32 virtual key code.
    Chord { modifiers: u8, vk: u16 },
    /// Capture was cancelled externally (focus loss, `Alt+F4`, or `Tab`/`Shift+Tab`).
    Cancel,
}

#[derive(Default)]
struct State {
    active: bool,
    queue: VecDeque<CaptureEvent>,
    swallowed: HashSet<u16>,
    installed_hwnd: usize,
}

impl State {
    fn swallow_inactive_key_down(&mut self, vk: u16, is_repeat: bool) -> bool {
        if is_repeat {
            return self.swallowed.contains(&vk);
        }
        // A fresh press starts a new key sequence even if the old release was lost.
        self.swallowed.remove(&vk);
        false
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn capture_message_id() -> u32 {
    static MSG_ID: OnceLock<u32> = OnceLock::new();
    *MSG_ID.get_or_init(|| {
        let wide: Vec<u16> = HOTKEY_CAPTURE_MSG_NAME
            .encode_utf16()
            .chain(Some(0))
            .collect();
        // SAFETY: `wide` is a valid null-terminated UTF-16 string that outlives the call.
        unsafe { RegisterWindowMessageW(wide.as_ptr()) }
    })
}

/// Broadcasts a non-blocking capture suspend (`true`) or resume (`false`) notification to the
/// dock process so global hotkeys do not steal the combination the user is trying to record.
pub fn notify_dock(suspend: bool) {
    let msg = capture_message_id();
    if msg != 0 {
        // SAFETY: `PostMessageW` is always asynchronous, even to same-thread
        // windows, so it never re-enters GPUI's `AppCell` borrow during capture.
        unsafe {
            PostMessageW(HWND_BROADCAST, msg, usize::from(suspend), 0);
        }
    }
}

/// Returns true when `vk` is a standalone modifier virtual key (generic or left/right).
fn is_modifier_vk(vk: u16) -> bool {
    matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

/// Returns true for system/accessibility navigation chords that must never be trapped:
/// `Alt+F4` (close window) and bare or `Shift+Tab` (keyboard focus traversal).
fn is_passthrough_navigation(vk: u16, modifiers: u8) -> bool {
    (vk == VK_F4 && modifiers == MOD_ALT_BIT) || (vk == VK_TAB && (modifiers & !MOD_SHIFT_BIT) == 0)
}

/// Reads the live held modifier state from the calling thread's Win32 message queue.
fn current_modifiers() -> u8 {
    let is_down = |vk: u16| -> bool {
        // SAFETY: `GetKeyState` is a pure query on the current thread's keyboard state.
        unsafe { GetKeyState(vk as i32) < 0 }
    };
    let mut mods = 0u8;
    if is_down(VK_MENU) {
        mods |= MOD_ALT_BIT;
    }
    if is_down(VK_CONTROL) {
        mods |= MOD_CONTROL_BIT;
    }
    if is_down(VK_SHIFT) {
        mods |= MOD_SHIFT_BIT;
    }
    if is_down(VK_LWIN) || is_down(VK_RWIN) {
        mods |= MOD_WIN_BIT;
    }
    mods
}

/// Installs the capture subclass on `hwnd` if not already installed. Never holds a `RefCell`
/// borrow across any Win32 subclass call.
fn ensure_subclass_installed(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let hwnd_usize = hwnd as usize;
    let prev_hwnd = STATE.with(|state| state.borrow().installed_hwnd);
    if prev_hwnd != 0 && prev_hwnd != hwnd_usize {
        // SAFETY: removing our own subclass from a previously registered window on this thread.
        unsafe {
            RemoveWindowSubclass(prev_hwnd as HWND, Some(capture_subclass_proc), SUBCLASS_ID);
        }
        STATE.with(|state| {
            let mut s = state.borrow_mut();
            if s.installed_hwnd == prev_hwnd {
                s.installed_hwnd = 0;
                s.swallowed.clear();
            }
        });
    }

    let mut ref_data = 0usize;
    // SAFETY: `hwnd` is a live window owned by the calling GPUI UI thread.
    let already_installed = unsafe {
        GetWindowSubclass(
            hwnd,
            Some(capture_subclass_proc),
            SUBCLASS_ID,
            &mut ref_data,
        ) != 0
    };
    if !already_installed {
        // SAFETY: installing our subclass on the live GPUI Settings window on its owning thread.
        if unsafe { SetWindowSubclass(hwnd, Some(capture_subclass_proc), SUBCLASS_ID, 0) } == 0 {
            return false;
        }
    }
    STATE.with(|state| {
        state.borrow_mut().installed_hwnd = hwnd_usize;
    });
    true
}

unsafe extern "system" fn capture_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _ref_data: usize,
) -> LRESULT {
    match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let raw_vk = wparam as u16;
            let is_repeat = (lparam & (1isize << 30)) != 0;
            let active = STATE.with(|state| state.borrow().active);
            if !active {
                if STATE.with(|state| {
                    state
                        .borrow_mut()
                        .swallow_inactive_key_down(raw_vk, is_repeat)
                }) {
                    return 0;
                }
                // SAFETY: forwarding unhandled key message to the next handler in the subclass chain.
                return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            }

            let vk = if raw_vk == VK_PROCESSKEY {
                let scancode = ((lparam as usize >> 16) & 0xFF) as u32;
                // SAFETY: pure Win32 scancode-to-VK lookup.
                let mapped = unsafe { MapVirtualKeyW(scancode, MAPVK_VSC_TO_VK_EX) } as u16;
                if mapped != 0 { mapped } else { raw_vk }
            } else {
                raw_vk
            };
            let mods = current_modifiers();

            if is_passthrough_navigation(vk, mods) {
                STATE.with(|state| {
                    let mut s = state.borrow_mut();
                    s.active = false;
                    s.queue.push_back(CaptureEvent::Cancel);
                });
                notify_dock(false);
                // SAFETY: forwarding Alt+F4 / Tab so window close and keyboard navigation keep working.
                return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            }

            STATE.with(|state| {
                let mut s = state.borrow_mut();
                s.swallowed.insert(raw_vk);
                if vk != raw_vk {
                    s.swallowed.insert(vk);
                }
                if !is_repeat {
                    if is_modifier_vk(vk) {
                        s.queue.push_back(CaptureEvent::Modifiers(mods));
                    } else {
                        s.queue.push_back(CaptureEvent::Chord {
                            modifiers: mods,
                            vk,
                        });
                    }
                }
            });
            0
        }
        WM_KEYUP | WM_SYSKEYUP => {
            let raw_vk = wparam as u16;
            let (ours, active) = STATE.with(|state| {
                let mut s = state.borrow_mut();
                let ours = s.swallowed.remove(&raw_vk);
                (ours, s.active)
            });
            if active && is_modifier_vk(raw_vk) {
                let mods = current_modifiers();
                STATE.with(|state| {
                    let mut s = state.borrow_mut();
                    if s.active {
                        s.queue.push_back(CaptureEvent::Modifiers(mods));
                    }
                });
            }
            if ours || active {
                0
            } else {
                // SAFETY: forwarding key-up that does not belong to an active or just-finished capture.
                unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
            }
        }
        WM_KILLFOCUS => {
            let was_active = STATE.with(|state| {
                let mut s = state.borrow_mut();
                s.swallowed.clear();
                if s.active {
                    s.active = false;
                    s.queue.push_back(CaptureEvent::Cancel);
                    true
                } else {
                    false
                }
            });
            if was_active {
                notify_dock(false);
            }
            // SAFETY: forwarding WM_KILLFOCUS so GPUI updates focus state normally.
            unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
        }
        WM_NCDESTROY => {
            let was_active = STATE.with(|state| {
                let mut s = state.borrow_mut();
                let active = s.active;
                s.active = false;
                s.swallowed.clear();
                s.queue.clear();
                if active {
                    s.queue.push_back(CaptureEvent::Cancel);
                }
                if s.installed_hwnd == hwnd as usize {
                    s.installed_hwnd = 0;
                }
                active
            });
            if was_active {
                notify_dock(false);
            }
            // SAFETY: `hwnd` is still valid during WM_NCDESTROY; remove our subclass before chaining.
            unsafe {
                RemoveWindowSubclass(hwnd, Some(capture_subclass_proc), id);
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
        }
        // SAFETY: forwarding all other messages to the next handler in the subclass chain.
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}

/// Starts capturing raw key chords on `hwnd` and suspends global hotkeys in the dock process.
pub fn begin(hwnd: isize) -> bool {
    if !ensure_subclass_installed(hwnd as HWND) {
        return false;
    }
    let initial_mods = current_modifiers();
    STATE.with(|state| {
        let mut s = state.borrow_mut();
        s.active = true;
        s.queue.clear();
        if initial_mods != 0 {
            s.queue.push_back(CaptureEvent::Modifiers(initial_mods));
        }
    });
    notify_dock(true);
    true
}

/// Sends a watchdog heartbeat (`suspend = true`) or resume (`suspend = false`) to the dock process.
pub fn heartbeat(suspend: bool) {
    notify_dock(suspend);
}

/// Stops active key capture and resumes global hotkeys in the dock process.
///
/// The subclass remains installed until `WM_NCDESTROY` and `swallowed` stays populated so any
/// repeats and releases for keys pressed during capture stay out of GPUI input handling.
pub fn end(_hwnd: isize) {
    let was_active = STATE.with(|state| {
        let mut s = state.borrow_mut();
        let active = s.active;
        s.active = false;
        s.queue.clear();
        active
    });
    if was_active {
        notify_dock(false);
    }
}

/// Drains all queued capture events in FIFO order.
pub fn drain() -> Vec<CaptureEvent> {
    STATE.with(|state| state.borrow_mut().queue.drain(..).collect())
}

#[cfg(test)]
mod tests;
