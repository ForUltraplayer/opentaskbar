//! Opt-in, bounded input tracing for the first-click investigation.
//!
//! Disabled unless `OPENTASKBAR_INPUT_TRACE` is set to a non-zero value.
//! Records only button, activation, capture and input-region transitions -
//! never pointer motion, window content or text - so a session stays a few
//! hundred lines. Every record is one `EVENT InputTrace action=...` line in
//! the shared log, next to the per-Dock state it was recorded with.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetCapture;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GWL_EXSTYLE, GWL_STYLE, GWLP_USERDATA, GetForegroundWindow, GetGUIThreadInfo,
    GetWindowLongPtrW, GetWindowThreadProcessId, WM_APP, WindowFromPoint,
};

#[derive(Clone, Copy)]
struct GuiSnapshot {
    thread: u32,
    active: usize,
    focus: usize,
    capture: usize,
    flags: u32,
}

// Read-only, one-shot query. Windows may return transient handles during activation.
fn gui_snapshot(thread: u32) -> Option<GuiSnapshot> {
    if thread == 0 {
        return None;
    }
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure is initialized with the required size.
    (unsafe { GetGUIThreadInfo(thread, &raw mut info) } != 0).then_some(GuiSnapshot {
        thread,
        active: info.hwndActive as usize,
        focus: info.hwndFocus as usize,
        capture: info.hwndCapture as usize,
        flags: info.flags,
    })
}

fn foreground_snapshot() -> (usize, Option<GuiSnapshot>) {
    // SAFETY: these read-only queries accept a window that may have been destroyed.
    unsafe {
        let foreground = GetForegroundWindow();
        let thread = if foreground.is_null() {
            0
        } else {
            GetWindowThreadProcessId(foreground, std::ptr::null_mut())
        };
        (foreground as usize, gui_snapshot(thread))
    }
}

fn describe_gui(snapshot: Option<GuiSnapshot>) -> String {
    snapshot.map_or_else(
        || "unavailable".to_owned(),
        |s| {
            format!(
                "thread={},active={:#x},focus={:#x},capture={:#x},flags={:#x}",
                s.thread, s.active, s.focus, s.capture, s.flags
            )
        },
    )
}

fn describe_style(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return "unavailable".to_owned();
    }
    // SAFETY: style queries do not modify the window.
    unsafe {
        format!(
            "style={:#x},exstyle={:#x}",
            GetWindowLongPtrW(hwnd, GWL_STYLE) as u32,
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32
        )
    }
}

/// Record the overlay at visibility transitions without tracing animation frames.
pub(crate) fn window_lifecycle(surface: &str, action: &str, hwnd: HWND) {
    if !enabled() {
        return;
    }
    let (fg, gui) = foreground_snapshot();
    event(
        action,
        &[
            ("surface", surface.to_owned()),
            ("hwnd", fmt_hwnd(hwnd)),
            ("style", describe_style(hwnd)),
            ("fg", format!("{fg:#x}")),
            ("foreground_gui", describe_gui(gui)),
            (
                "ui_thread",
                describe_gui(gui_snapshot(unsafe { GetCurrentThreadId() })),
            ),
        ],
    );
}

pub(crate) const WM_INPUT_TRACE_HOOK: u32 = WM_APP + 0x7C;

enum HookEvent {
    Click {
        down: bool,
        x: i32,
        y: i32,
        foreground: usize,
        gui: Option<GuiSnapshot>,
    },
    RoutedUp {
        hwnd: usize,
        generation: usize,
    },
}

struct HookQueue {
    sender: SyncSender<HookEvent>,
    receiver: Mutex<Receiver<HookEvent>>,
    dropped: AtomicUsize,
    pending: AtomicBool,
}

static HOOK_QUEUE: OnceLock<HookQueue> = OnceLock::new();

/// Allocate the bounded queue before installing the low-level hook.
pub(crate) fn initialize_hook_trace() {
    if enabled() {
        HOOK_QUEUE.get_or_init(|| {
            let (sender, receiver) = sync_channel(64);
            HookQueue {
                sender,
                receiver: Mutex::new(receiver),
                dropped: AtomicUsize::new(0),
                pending: AtomicBool::new(false),
            }
        });
    }
}

fn queue_hook_event(event: HookEvent) {
    let Some(queue) = HOOK_QUEUE.get() else {
        return;
    };
    if queue.sender.try_send(event).is_err() {
        queue.dropped.fetch_add(1, Ordering::Relaxed);
    }
    // The hook never waits for the UI or writes to disk.
    if !queue.pending.swap(true, Ordering::AcqRel) && !crate::dock::run::post_input_trace() {
        queue.pending.store(false, Ordering::Release);
    }
}

pub(crate) fn drain_hook_events() {
    let Some(queue) = HOOK_QUEUE.get() else {
        return;
    };
    queue.pending.store(false, Ordering::Release);
    let Ok(receiver) = queue.receiver.try_lock() else {
        return;
    };
    for _ in 0..64 {
        let Ok(record) = receiver.try_recv() else {
            break;
        };
        match record {
            HookEvent::Click {
                down,
                x,
                y,
                foreground,
                gui,
            } => {
                // WindowFromPoint is deliberately deferred off the low-level hook.
                // The result describes the drain time and can differ from the click.
                let hit = unsafe { WindowFromPoint(POINT { x, y }) };
                event(
                    "hook-click",
                    &[
                        ("phase", if down { "down" } else { "up" }.to_owned()),
                        ("point", format!("{x},{y}")),
                        ("fg", format!("{foreground:#x}")),
                        ("gui_at_hook", describe_gui(gui)),
                        ("hit_at_drain", fmt_hwnd(hit)),
                        ("hit_style_at_drain", describe_style(hit)),
                        (
                            "dock_thread_at_drain",
                            describe_gui(gui_snapshot(unsafe { GetCurrentThreadId() })),
                        ),
                    ],
                );
            }
            HookEvent::RoutedUp { hwnd, generation } => hook("hook-route-up", hwnd, generation),
        }
    }
    let dropped = queue.dropped.swap(0, Ordering::Relaxed);
    if dropped != 0 {
        event("hook-dropped", &[("count", dropped.to_string())]);
    }
}

pub(crate) fn hook_routed_up(hwnd: usize, generation: usize) {
    queue_hook_event(HookEvent::RoutedUp { hwnd, generation });
}

/// Whether tracing was requested for this process. Read once; an unset or
/// zero value keeps every call site at one atomic load.
pub(crate) fn enabled() -> bool {
    opentaskbar_core::input_trace::enabled()
}

pub(crate) fn event(action: &str, fields: &[(&str, String)]) {
    opentaskbar_core::input_trace::event(action, fields);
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
    dock_state: Option<&crate::dock::DockState>,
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
    let (fg, gui) = foreground_snapshot();
    event(
        phase,
        &[
            ("surface", surface.to_owned()),
            ("hwnd", fmt_hwnd(hwnd)),
            ("client", format!("{x},{y}")),
            ("screen", format!("{},{}", screen.x, screen.y)),
            ("target", fmt_hwnd(target)),
            ("fg", foreground()),
            ("fg_snapshot", format!("{fg:#x}")),
            ("foreground_gui", describe_gui(gui)),
            ("surface_style", describe_style(hwnd)),
            ("target_style", describe_style(target)),
            ("capture", capture()),
            (
                "over_content",
                over_content.map_or_else(|| "-".to_owned(), |value| value.to_string()),
            ),
        ],
    );
    log_dock_states(dock_state);
}

/// The value a window procedure returned from `WM_MOUSEACTIVATE`.
pub(crate) fn mouse_activate(surface: &str, hwnd: HWND, result: isize) {
    if !enabled() {
        return;
    }
    let (fg, gui) = foreground_snapshot();
    event(
        "mouse-activate",
        &[
            ("surface", surface.to_owned()),
            ("hwnd", fmt_hwnd(hwnd)),
            ("result", format!("{result:#x}")),
            ("fg", foreground()),
            ("capture", capture()),
            ("foreground_snapshot", format!("{fg:#x}")),
            ("foreground_gui", describe_gui(gui)),
            ("surface_style", describe_style(hwnd)),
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
    if !enabled() {
        return;
    }
    let (fg, gui) = foreground_snapshot();
    event(
        "shell-activate",
        &[
            ("target", format!("{target:#x}")),
            ("fg", foreground()),
            ("capture", capture()),
            ("foreground_snapshot", format!("{fg:#x}")),
            ("foreground_gui", describe_gui(gui)),
        ],
    );
}

/// Raw left-button event as the low-level hook sees it, before any window
/// routing: the point and the foreground owner at that instant. Paired with
/// the UI-side records this separates a click Windows used for activation
/// from one OpenTaskbar consumed.
pub(crate) fn hook_click(down: bool, point: POINT) {
    if HOOK_QUEUE.get().is_some() {
        let (foreground, gui) = foreground_snapshot();
        queue_hook_event(HookEvent::Click {
            down,
            x: point.x,
            y: point.y,
            foreground,
            gui,
        });
    }
}

/// Low-level hook routing state: armed/cancelled source or a mirrored release.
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
fn log_dock_states(current: Option<&crate::dock::DockState>) {
    for dock in crate::dock::run::active_dock_hwnds() {
        let hwnd = dock as HWND;
        // An active procedure already owns its mutable state. Reborrow the
        // caller's state for this Dock and skip any other active procedure.
        let state = if let Some(state) = current.filter(|state| state.hwnd == dock) {
            state
        } else {
            if crate::dock::messages::DockWndProcGuard::is_entered(dock) {
                continue;
            }
            // SAFETY: inactive Dock windows live on this UI thread. A null slot
            // means the window has not acquired or has released its state.
            let ptr =
                unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const crate::dock::DockState;
            let Some(state) = (unsafe { ptr.as_ref() }) else {
                continue;
            };
            state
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
