//! ESC delivery, close/open verification and the non-blocking shell open.
#![allow(clippy::undocumented_unsafe_blocks)] // legacy Win32 wrappers; new unsafe blocks must carry SAFETY comments

use std::mem::size_of;
use std::thread;
use std::time::{Duration, Instant};

use opentaskbar_core::log;
use windows_sys::Win32::Foundation::{HWND, TRUE};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
    MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput, VK_ESCAPE, VK_LWIN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, IsWindow, PostMessageW, SC_TASKLIST, SetForegroundWindow, WM_KEYDOWN,
    WM_KEYUP, WM_SYSCOMMAND,
};

use super::discovery::{find_search_window, find_start_window, is_window_live, window_pid};
use super::model::{EscDelivery, FlyoutKind};
use super::state::{
    CloseSessionGuard, begin_close, bump_generation, cancelled, clear_close_session_if_current,
    close_session_is_current, invalidate_anchor, mark_closed_for_session,
    restore_moved_canvas_if_hidden, with_close_session,
};
use crate::flyout_writer;

/// `ESC` is delivered as a key-down/key-up pair, never as a `WM_CLOSE`: the
/// Start XAML island only handles the keyboard dismissal. These posted
/// messages are a best-effort fallback and are never reported as a verified
/// close on their own.
#[must_use]
pub fn escape_messages() -> [(u32, u32); 2] {
    [
        (WM_KEYDOWN, u32::from(VK_ESCAPE)),
        (WM_KEYUP, u32::from(VK_ESCAPE)),
    ]
}

/// Injected `VK_ESCAPE` pair: physical scan code plus the extended-key flag,
/// which is what the Win10 `CoreWindow` XAML island listens for.
#[must_use]
pub fn escape_inputs(scan: u16) -> [KEYBDINPUT; 2] {
    [
        KEYBDINPUT {
            wVk: VK_ESCAPE,
            wScan: scan,
            dwFlags: KEYEVENTF_EXTENDEDKEY,
            time: 0,
            dwExtraInfo: 0,
        },
        KEYBDINPUT {
            wVk: VK_ESCAPE,
            wScan: scan,
            dwFlags: KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP,
            time: 0,
            dwExtraInfo: 0,
        },
    ]
}

fn keyboard_input(ki: KEYBDINPUT) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki },
    }
}
#[must_use]
pub fn esc_delivery(foreground_acquired: bool) -> EscDelivery {
    if foreground_acquired {
        EscDelivery::SendInput
    } else {
        EscDelivery::Posted
    }
}

/// True when `SendInput(VK_ESCAPE)` is safe to route to `target_hwnd`: either
/// `SetForegroundWindow` succeeded, or the target window (or another window in
/// the same shell host process) already owns the foreground. A `WS_EX_NOACTIVATE`
/// dock does not hold the foreground lock, so `SetForegroundWindow` commonly
/// returns `0` even when Start/Search is already the active foreground window.
#[must_use]
pub fn target_ready_for_escape(
    target_hwnd: usize,
    foreground_hwnd: usize,
    target_pid: u32,
    foreground_pid: u32,
    set_foreground_ok: bool,
) -> bool {
    target_hwnd != 0
        && (set_foreground_ok
            || foreground_hwnd == target_hwnd
            || (target_pid != 0 && target_pid == foreground_pid))
}

/// The `VK_LWIN` fallback fires only when the shell post failed or the open
/// could not be verified. Pure so the worker policy is testable.
#[must_use]
pub fn open_fallback_needed(posted: bool, verified: bool) -> bool {
    !posted || !verified
}
/// Pure close verification: a close is genuine only when the original window
/// is no longer live *and* discovery cannot find that same handle again.
#[must_use]
pub fn close_is_verified(still_live: bool, found_same_hwnd: bool) -> bool {
    !still_live && !found_same_hwnd
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartCloseResult {
    Verified,
    Scheduled,
    Failed,
}

pub(super) fn complete_start_close(session: (u64, usize), on_verified: impl FnOnce()) -> bool {
    if !mark_closed_for_session(session) {
        return false;
    }
    restore_moved_canvas_if_hidden();
    on_verified();
    true
}

pub(super) fn close_worker_spawn_failed(session: (u64, usize)) -> StartCloseResult {
    log::error("StartAnchor could not spawn its close verification worker.");
    clear_close_session_if_current(session);
    StartCloseResult::Failed
}

fn start_is_closed(hwnd: usize) -> bool {
    close_is_verified(is_window_live(hwnd), find_start_window() == Some(hwnd))
}

fn wait_for_close(hwnd: usize, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if start_is_closed(hwnd) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(30));
    }
}

/// Pure open verification: the window we saw before the trigger must not be the
/// one reported afterwards.
#[must_use]
pub fn open_is_verified(before: Option<usize>, found: Option<usize>) -> bool {
    found.is_some() && found != before
}

fn wait_for_open(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        // Start can reuse a previously cloaked HWND. Discovery only returns
        // visible, uncloaked windows, so visibility verifies this open.
        if open_is_verified(None, find_start_window()) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(30));
    }
}
fn post_escape(handle: HWND) {
    for (message, key) in escape_messages() {
        // SAFETY: posting a keyboard notification with no pointer payload.
        unsafe {
            PostMessageW(handle, message, key as usize, 0);
        }
    }
}
fn send_escape_to_window(hwnd: usize, label: &str) {
    let handle = hwnd as HWND;
    // SAFETY: querying the current foreground handle is read-only.
    let foreground = unsafe { GetForegroundWindow() as usize };
    let target_pid = window_pid(hwnd);
    let foreground_pid = if foreground != 0 {
        window_pid(foreground)
    } else {
        0
    };
    let already_focused =
        target_ready_for_escape(hwnd, foreground, target_pid, foreground_pid, false);
    let set_foreground_ok = if already_focused {
        true
    } else {
        // SAFETY: focusing a window that just passed the liveness check.
        unsafe { SetForegroundWindow(handle) != 0 }
    };
    let focused = target_ready_for_escape(
        hwnd,
        foreground,
        target_pid,
        foreground_pid,
        set_foreground_ok,
    );
    match esc_delivery(focused) {
        EscDelivery::SendInput => {
            let mapped = unsafe { MapVirtualKeyW(u32::from(VK_ESCAPE), MAPVK_VK_TO_VSC) };
            let scan = if mapped == 0 { 1 } else { mapped as u16 };
            let inputs = escape_inputs(scan).map(keyboard_input);
            // SAFETY: two properly sized keyboard INPUT structures sent in order.
            let sent = unsafe {
                SendInput(
                    inputs.len() as u32,
                    inputs.as_ptr(),
                    size_of::<INPUT>() as i32,
                ) == inputs.len() as u32
            };
            if !sent {
                log::warn(format!("{label} ESC SendInput failed for hwnd {hwnd:#x}."));
            }
        }
        EscDelivery::Posted => {
            log::warn(format!(
                "{label} could not focus hwnd {hwnd:#x}; posting ESC directly."
            ));
            post_escape(handle);
        }
    }
}

fn search_is_closed(hwnd: usize) -> bool {
    close_is_verified(is_window_live(hwnd), find_search_window() == Some(hwnd))
}

fn wait_for_search_close(hwnd: usize, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if search_is_closed(hwnd) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(30));
    }
}

/// Dismisses the flyout with an `VK_ESCAPE` pair and verifies the specific
/// HWND is gone before clearing state.
///
/// `mark_closed()` is fenced by a token/HWND session: a new open clears the
/// session and advances the generation, so a delayed close can no longer
/// invalidate the newer open's worker. If the flyout cannot be focused, no
/// global `SendInput` is injected — the ESC is posted directly to its HWND so
/// it cannot land in an unrelated foreground window.
pub fn close_start(hwnd: usize, on_verified: impl FnOnce() + Send + 'static) -> StartCloseResult {
    // Win11 can report an auxiliary/transient Start HWND from cloak hooks while
    // the visible Start panel lives on a different handle. Prefer a live handle.
    let hwnd = if is_window_live(hwnd) {
        hwnd
    } else if let Some(live) = find_start_window() {
        live
    } else {
        hwnd
    };
    let session = begin_close(hwnd);

    if !is_window_live(hwnd) {
        let _guard = CloseSessionGuard(session);
        if close_session_is_current(session)
            && start_is_closed(hwnd)
            && complete_start_close(session, on_verified)
        {
            return StartCloseResult::Verified;
        }
        return StartCloseResult::Failed;
    }
    let spawned = thread::Builder::new()
        .name("opentaskbar-start-close".into())
        .spawn(move || {
            let _guard = CloseSessionGuard(session);
            if !with_close_session(session, || send_escape_to_window(hwnd, "StartAnchor")) {
                return;
            }
            if wait_for_close(hwnd, Duration::from_millis(180)) {
                complete_start_close(session, on_verified);
                return;
            }
            if !close_session_is_current(session) {
                return;
            }
            // If Start is still live (e.g. another window took foreground so ESC
            // could not be injected safely), toggle Start closed with VK_LWIN
            // while verifying the window is still live right before injection.
            if is_window_live(hwnd) {
                if !with_close_session(session, || {
                    let _: bool = crate::taskbar::send_chord(&[VK_LWIN]);
                }) {
                    return;
                }
                if wait_for_close(hwnd, Duration::from_millis(180)) {
                    complete_start_close(session, on_verified);
                    return;
                }
            }
            if !close_session_is_current(session) {
                return;
            }
            if !with_close_session(session, || post_escape(hwnd as HWND)) {
                return;
            }
            if wait_for_close(hwnd, Duration::from_millis(120)) {
                complete_start_close(session, on_verified);
            } else {
                log::warn(format!(
                    "StartAnchor ESC could not verify close of hwnd {hwnd:#x}."
                ));
            }
        });
    if spawned.is_err() {
        return close_worker_spawn_failed(session);
    }
    StartCloseResult::Scheduled
}

/// Dismisses the native Windows Search flyout with `VK_ESCAPE` and cancels any
/// in-flight Search reposition worker so a second button click closes Search
/// cleanly instead of reopening it.
pub fn close_search(hwnd: usize) -> bool {
    let _: u64 = bump_generation(FlyoutKind::Search);
    let hwnd = if is_window_live(hwnd) {
        hwnd
    } else if let Some(live) = find_search_window() {
        live
    } else {
        return true;
    };
    send_escape_to_window(hwnd, "SearchAnchor");
    if wait_for_search_close(hwnd, Duration::from_millis(180)) {
        return true;
    }
    post_escape(hwnd as HWND);
    let verified = wait_for_search_close(hwnd, Duration::from_millis(120));
    if !verified {
        log::warn(format!(
            "SearchAnchor ESC could not verify close of hwnd {hwnd:#x}."
        ));
    }
    verified
}
/// Verification of a shell open, moved off the UI thread. It only logs and may
/// inject the `VK_LWIN` fallback: the UNCLOAKED hook is the sole owner of
/// `mark_opened()`, and a generation change means that hook already took over.
fn verify_open_worker(owner_hwnd: usize, posted: bool, token: u64, writer_token: u64) {
    if cancelled(FlyoutKind::Start, token, writer_token) {
        return;
    }
    let mut verified = posted && wait_for_open(Duration::from_millis(220));
    if open_fallback_needed(posted, verified) {
        if cancelled(FlyoutKind::Start, token, writer_token) {
            return;
        }
        // Posting to a secondary tray can succeed even when Explorer ignores
        // the command. Recheck visibility immediately before the fallback.
        if find_start_window().is_some() {
            verified = true;
        } else {
            if !crate::taskbar::send_chord(&[VK_LWIN]) {
                log::warn("StartAnchor VK_LWIN fallback could not inject a chord.");
            }
            verified = wait_for_open(Duration::from_millis(260));
        }
    }
    if verified {
        log::result(
            "StartAnchor",
            "opened",
            true,
            true,
            &[("owner", format!("{owner_hwnd:#x}"))],
        );
    } else {
        log::warn("StartAnchor open could not be verified (SC_TASKLIST + VK_LWIN).");
    }
}

/// Opens Start by posting `SC_TASKLIST` to Explorer's real `Shell_TrayWnd`
/// on the clicked display. The verification worker uses the Windows key when
/// no validated shell tray is available.
///
/// **Non-blocking**: it returns the post result immediately. The old UI-thread
/// `find_start_window()` scan and both verification waits now run in
/// [`verify_open_worker`]. `mark_opened()` is never called here — it belongs
/// exclusively to the UNCLOAKED hook, which fires *before* the new anchor
/// worker captures its token. That removes the double generation bump which
/// used to cancel the fresh worker.
pub fn open_start_via_syscommand(owner_hwnd: usize) -> bool {
    if owner_hwnd == 0 || unsafe { IsWindow(owner_hwnd as HWND) != TRUE } {
        log::warn(format!(
            "StartAnchor open_start_via_syscommand rejected owner {owner_hwnd:#x}."
        ));
        return false;
    }
    let token = invalidate_anchor();
    let writer_token = flyout_writer::generation();
    // Address the tray on the clicked display when Explorer exposes one.
    // SC_TASKLIST handling on secondary trays is Windows-version dependent.
    let target_hwnd = crate::native_tray::for_window(owner_hwnd)
        .map(|lease| lease.hwnd)
        .filter(|hwnd| *hwnd != 0);
    // SAFETY: a parameterless system command posted to a validated window.
    let posted = target_hwnd.is_some_and(|target| unsafe {
        PostMessageW(target as HWND, WM_SYSCOMMAND, SC_TASKLIST as usize, 0) == TRUE
    });
    if !posted {
        log::warn(format!(
            "StartAnchor SC_TASKLIST post failed for target {target_hwnd:?} (owner {owner_hwnd:#x})."
        ));
    }
    let spawned = thread::Builder::new()
        .name("opentaskbar-start-verify".into())
        .spawn(move || verify_open_worker(owner_hwnd, posted, token, writer_token));
    if spawned.is_err() {
        log::error("StartAnchor could not spawn its open verification worker.");
    }
    posted
}
