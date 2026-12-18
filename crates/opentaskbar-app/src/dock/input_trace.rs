//! Opt-in, bounded input tracing for the first-click investigation.
//!
//! Disabled unless `OPENTASKBAR_INPUT_TRACE` is set to a non-zero value.
//! Records only button, activation, capture and input-region transitions -
//! never pointer motion, window content or text - so a session stays a few
//! hundred lines. Every record is one `EVENT InputTrace action=...` line in
//! the shared log, next to the per-Dock state it was recorded with.

use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetCapture;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWLP_USERDATA, GetForegroundWindow, GetWindowLongPtrW, WindowFromPoint,
};

/// Whether tracing was requested for this process. Read once; an unset or
/// zero value keeps every call site at one atomic load.
pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("OPENTASKBAR_INPUT_TRACE").is_ok_and(|value| {
            let value = value.trim();
            !value.is_empty() && value != "0"
        })
    })
}

pub(crate) fn event(action: &str, fields: &[(&str, String)]) {
    if !enabled() {
        return;
    }
    let mut all: Vec<(&str, String)> = Vec::with_capacity(fields.len() + 1);
    all.push(("action", action.to_owned()));
    all.extend(fields.iter().cloned());
    opentaskbar_core::log::event("InputTrace", &all);
}

pub(crate) fn fmt_hwnd(hwnd: HWND) -> String {
    format!("{:#x}", hwnd as usize)
}

fn capture() -> String {
    // SAFETY: returns the capture window of the calling (dock UI) thread.
    unsafe { fmt_hwnd(GetCapture()) }
}

fn foreground() -> String {
    // SAFETY: read-only foreground query.
    unsafe { fmt_hwnd(GetForegroundWindow()) }
}

/// One button transition on a Dock or Island window: where it landed, which
/// window the system considers topmost there, who owns foreground/capture and
/// what the Dock hit test said.
pub(crate) fn button(
    surface: &str,
    phase: &str,
    hwnd: HWND,
    lparam: LPARAM,
    over_content: Option<bool>,
) {
    if !enabled() {
        return;
    }
    let x = i32::from((lparam as u32 & 0xffff) as i16);
    let y = i32::from(((lparam as u32 >> 16) & 0xffff) as i16);
    let mut screen = POINT { x, y };
    // SAFETY: `hwnd` is the live window that received the message.
    unsafe { ClientToScreen(hwnd, &raw mut screen) };
    // SAFETY: read-only hit test at the click point.
    let target = unsafe { WindowFromPoint(screen) };
    event(
        phase,
        &[
            ("surface", surface.to_owned()),
            ("hwnd", fmt_hwnd(hwnd)),
            ("client", format!("{x},{y}")),
            ("screen", format!("{},{}", screen.x, screen.y)),
            ("target", fmt_hwnd(target)),
            ("fg", foreground()),
            ("capture", capture()),
            (
                "over_content",
                over_content.map_or_else(|| "-".to_owned(), |value| value.to_string()),
            ),
        ],
    );
    log_dock_states();
}

/// The value a window procedure returned from `WM_MOUSEACTIVATE`.
pub(crate) fn mouse_activate(surface: &str, hwnd: HWND, result: isize) {
    event(
        "mouse-activate",
        &[
            ("surface", surface.to_owned()),
            ("hwnd", fmt_hwnd(hwnd)),
            ("result", format!("{result:#x}")),
            ("fg", foreground()),
            ("capture", capture()),
        ],
    );
}

/// Capture bookkeeping transition (per-button mask).
pub(crate) fn capture_change(op: &str, mask: u8) {
    event(
        "capture",
        &[
            ("op", op.to_owned()),
            ("mask", format!("{mask:#x}")),
            ("capture", capture()),
        ],
    );
}

/// One shell foreground activation, to correlate a lost click with the focus
/// sequence instead of assuming which side consumed it.
pub(crate) fn activation(target: usize) {
    event(
        "shell-activate",
        &[
            ("target", format!("{target:#x}")),
            ("fg", foreground()),
            ("capture", capture()),
        ],
    );
}

/// Raw left-button event as the low-level hook sees it, before any window
/// routing: the point and the foreground owner at that instant. Paired with
/// the UI-side records this separates a click Windows used for activation
/// from one OpenTaskbar consumed.
pub(crate) fn hook_click(phase: &str, point: POINT) {
    event(
        "hook-click",
        &[
            ("phase", phase.to_owned()),
            ("point", format!("{},{}", point.x, point.y)),
            ("fg", foreground()),
        ],
    );
}

/// Low-level hook routing state: armed/cancelled source or a consumed event.
pub(crate) fn hook(action: &str, source: usize, generation: usize) {
    event(
        action,
        &[
            ("source", format!("{source:#x}")),
            ("generation", generation.to_string()),
        ],
    );
}

/// Window-region transition of one Dock window.
pub(crate) fn region(
    hwnd: HWND,
    previous: Option<(i32, i32, i32, i32)>,
    band: Option<(i32, i32, i32, i32)>,
) {
    let render = |value: Option<(i32, i32, i32, i32)>| {
        value.map_or_else(
            || "full".to_owned(),
            |(l, t, r, b)| format!("{l},{t},{r},{b}"),
        )
    };
    event(
        "region",
        &[
            ("hwnd", fmt_hwnd(hwnd)),
            ("previous", render(previous)),
            ("band", render(band)),
        ],
    );
}

/// One line per live Dock with the state the region decision depends on.
fn log_dock_states() {
    for dock in crate::dock::run::active_dock_hwnds() {
        let hwnd = dock as HWND;
        // SAFETY: every Dock window lives on this UI thread; a window without
        // state yet has a null user-data slot and is skipped.
        let state =
            unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const crate::dock::DockState;
        let Some(state) = (unsafe { state.as_ref() }) else {
            continue;
        };
        event(
            "dock-state",
            &[
                ("hwnd", fmt_hwnd(hwnd)),
                ("dpi", format!("{:.3}", state.dpi)),
                (
                    "input_band",
                    state.input_band.map_or_else(
                        || "full".to_owned(),
                        |(l, t, r, b)| format!("{l},{t},{r},{b}"),
                    ),
                ),
                (
                    "pointer_over_content",
                    state.pointer_over_content.to_string(),
                ),
            ],
        );
    }
}
