//! Opt-in, bounded Alt+Tab tracing for the ALT-TAB-01 foreground investigation.
//!
//! Enabled by `--alt-tab-trace` or a non-zero `OPENTASKBAR_ALT_TAB_TRACE`.
//! Every record carries the gesture (`g`) and switcher session (`s`) that
//! produced it plus a monotonic millisecond stamp (`t_ms`), so a successful and
//! a failed switch can be lined up in the same `log.txt`. Only handles, ids,
//! class names and state flags are recorded - never window titles, user text,
//! file paths or other window content.
//!
//! Records are capped per gesture (and per process) so a held Tab key or a
//! forgotten trace cannot flood the shared log; the log itself still rotates
//! at the usual size limit.

use std::fmt::Write as _;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint, MonitorFromWindow,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO, VK_MENU, VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GA_ROOTOWNER, GUITHREADINFO, GWL_EXSTYLE, GWL_STYLE, GetAncestor, GetClassNameW,
    GetForegroundWindow, GetGUIThreadInfo, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SPI_GETFOREGROUNDLOCKTIMEOUT, SystemParametersInfoW,
};

/// Keeps one traced gesture readable; the tail after it shares this budget.
const MAX_GESTURE_RECORDS: u64 = 320;
/// Process-lifetime backstop for a trace left enabled across a long session.
const MAX_TOTAL_RECORDS: u64 = 20_000;
/// How long foreground and attention records keep following the last gesture
/// so the next `EVENT_SYSTEM_FOREGROUND` (the activation outcome) is captured.
const TAIL_MS: u64 = 3_000;
/// Tab repeats beyond this are only counted, never written, so a held Tab key
/// cannot consume the per-gesture budget before FINISH is recorded.
pub(crate) const MAX_LOGGED_TABS: u32 = 8;
static EPOCH: OnceLock<Instant> = OnceLock::new();
static LAST_GESTURE: AtomicUsize = AtomicUsize::new(0);
static SESSION: AtomicU64 = AtomicU64::new(0);
static TAIL_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static GESTURE_RECORDS: AtomicU64 = AtomicU64::new(0);
static TOTAL_RECORDS: AtomicU64 = AtomicU64::new(0);
static GESTURE_CAPPED: AtomicBool = AtomicBool::new(false);
static TAB_EVENTS: AtomicU32 = AtomicU32::new(0);

fn now_ms() -> u64 {
    let epoch = EPOCH.get_or_init(Instant::now);
    u64::try_from(epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Whether tracing was requested for this process. Read once; an unset or
/// zero value keeps every call site at one cached check.
pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::args_os()
            .skip(1)
            .any(|arg| arg == "--alt-tab-trace")
            || std::env::var("OPENTASKBAR_ALT_TAB_TRACE").is_ok_and(|value| {
                let value = value.trim();
                !value.is_empty() && value != "0"
            })
    })
}

fn tail_active() -> bool {
    now_ms() < TAIL_UNTIL_MS.load(Ordering::Acquire)
}

/// True while an Alt+Tab gesture, its pending activation or its short tail can
/// still produce meaningful foreground records.
pub(crate) fn relevant() -> bool {
    enabled()
        && (tail_active()
            || super::ACTIVE.load(Ordering::Acquire) != 0
            || super::PENDING.with(|pending| pending.get().is_some()))
}

/// Gesture that the next foreground record should be attributed to: the live
/// gesture, or the last one while its tail is still open.
pub(crate) fn correlation() -> usize {
    let active = super::ACTIVE.load(Ordering::Acquire);
    if active != 0 {
        active
    } else {
        LAST_GESTURE.load(Ordering::Acquire)
    }
}

/// Starts a new correlation scope and resets the per-gesture budget.
pub(crate) fn begin_gesture(gesture: usize) {
    if !enabled() {
        return;
    }
    LAST_GESTURE.store(gesture, Ordering::Release);
    GESTURE_RECORDS.store(0, Ordering::Release);
    GESTURE_CAPPED.store(false, Ordering::Release);
    TAIL_UNTIL_MS.store(0, Ordering::Release);
}

/// Keeps foreground records flowing briefly after a gesture retires.
pub(crate) fn end_gesture() {
    if !enabled() {
        return;
    }
    TAB_EVENTS.store(0, Ordering::Release);
    TAIL_UNTIL_MS.store(now_ms().saturating_add(TAIL_MS), Ordering::Release);
}

/// Counts one Tab press; only the first few are written in full.
pub(crate) fn tab_event() -> u32 {
    TAB_EVENTS.fetch_add(1, Ordering::Relaxed) + 1
}

pub(crate) fn tab_events() -> u32 {
    TAB_EVENTS.load(Ordering::Relaxed)
}

pub(crate) fn next_session() -> u64 {
    SESSION.fetch_add(1, Ordering::AcqRel) + 1
}

pub(crate) fn end_session(session: u64) {
    let _ = SESSION.compare_exchange(session, 0, Ordering::AcqRel, Ordering::Acquire);
}

pub(crate) fn hex(value: usize) -> String {
    format!("{value:#x}")
}

pub(crate) fn activation_name(activation: opentaskbar_shell::tracker::Activation) -> &'static str {
    use opentaskbar_shell::tracker::Activation;
    match activation {
        Activation::Stale => "stale",
        Activation::Denied => "denied",
        Activation::Requested => "requested",
        Activation::Foreground => "foreground",
    }
}

/// One trace record. `g` stays 0 for records that precede the first gesture
/// (hook installation, hotkey registration).
pub(crate) fn event(gesture: usize, action: &str, fields: &[(&str, String)]) {
    if !enabled() {
        return;
    }
    if TOTAL_RECORDS.fetch_add(1, Ordering::Relaxed) >= MAX_TOTAL_RECORDS {
        return;
    }
    if GESTURE_RECORDS.fetch_add(1, Ordering::Relaxed) >= MAX_GESTURE_RECORDS {
        if !GESTURE_CAPPED.swap(true, Ordering::AcqRel) {
            write(
                "capped",
                gesture,
                &[("max", MAX_GESTURE_RECORDS.to_string())],
            );
        }
        return;
    }
    write(action, gesture, fields);
}

/// Like [`event`] but only for records that belong to a traced gesture; Genie
/// work started by an ordinary dock click stays out of the Alt+Tab trace.
pub(crate) fn gesture_event(gesture: usize, action: &str, fields: &[(&str, String)]) {
    if gesture != 0 {
        event(gesture, action, fields);
    }
}

fn write(action: &str, gesture: usize, fields: &[(&str, String)]) {
    let mut all: Vec<(&str, String)> = Vec::with_capacity(fields.len() + 5);
    all.push(("action", action.to_owned()));
    all.push(("g", gesture.to_string()));
    all.push(("s", SESSION.load(Ordering::Acquire).to_string()));
    all.push(("t_ms", now_ms().to_string()));
    // SAFETY: plain thread id query, no pointers.
    all.push(("tid", unsafe { GetCurrentThreadId() }.to_string()));
    all.extend(fields.iter().cloned());
    opentaskbar_core::log::event("AltTabTrace", &all);
}

pub(crate) fn class_name(hwnd: usize) -> String {
    if hwnd == 0 {
        return "-".to_owned();
    }
    let mut buffer = [0u16; 128];
    // SAFETY: `buffer` is valid for `buffer.len()` UTF-16 units and Win32
    // validates the window handle.
    let len = unsafe { GetClassNameW(hwnd as HWND, buffer.as_mut_ptr(), buffer.len() as i32) };
    let len = usize::try_from(len).unwrap_or(0).min(buffer.len());
    String::from_utf16_lossy(&buffer[..len])
}

pub(crate) fn primary_monitor() -> usize {
    // SAFETY: pure monitor query for the origin point, no pointers.
    unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) as usize }
}

pub(crate) fn monitor_of(hwnd: usize) -> usize {
    if hwnd == 0 {
        return 0;
    }
    // SAFETY: read-only monitor lookup that accepts any HWND.
    unsafe { MonitorFromWindow(hwnd as HWND, MONITOR_DEFAULTTONEAREST) as usize }
}

/// The live foreground window: HWND, owning PID/TID, root owner, class and
/// monitor, plus whether that monitor is Windows' primary and the window
/// belongs to OpenTaskbar itself.
pub(crate) fn foreground_fields() -> Vec<(&'static str, String)> {
    let mut fields = Vec::with_capacity(8);
    // SAFETY: read-only foreground query.
    let foreground = unsafe { GetForegroundWindow() };
    let mut pid = 0u32;
    // SAFETY: writes the owner PID of the (possibly null) window into a local.
    let thread = unsafe { GetWindowThreadProcessId(foreground, &raw mut pid) };
    // SAFETY: read-only ancestor query.
    let root = unsafe { GetAncestor(foreground, GA_ROOTOWNER) };
    let monitor = monitor_of(foreground as usize);
    fields.push(("fg", hex(foreground as usize)));
    fields.push(("fg_pid", pid.to_string()));
    fields.push(("fg_tid", thread.to_string()));
    fields.push(("fg_root", hex(root as usize)));
    fields.push(("fg_class", class_name(foreground as usize)));
    fields.push(("fg_mon", hex(monitor)));
    fields.push((
        "fg_primary",
        u8::from(monitor == primary_monitor()).to_string(),
    ));
    fields.push(("fg_own", u8::from(pid == std::process::id()).to_string()));
    fields
}

/// Keyboard ownership at the moment of the record: the GUI thread's active,
/// focus, capture and menu windows, its flags, the last input age, Alt/Tab key
/// state and the configured foreground-lock timeout.
pub(crate) fn input_fields() -> Vec<(&'static str, String)> {
    let mut fields = Vec::with_capacity(12);
    // SAFETY: read-only foreground query.
    let foreground = unsafe { GetForegroundWindow() };
    // SAFETY: returns the owning thread id without writing anything.
    let thread = unsafe { GetWindowThreadProcessId(foreground, std::ptr::null_mut()) };
    let mut gui = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `gui` is initialized with its documented size; the query is read-only.
    let gui_ok = thread != 0 && unsafe { GetGUIThreadInfo(thread, &raw mut gui) } != 0;
    if gui_ok {
        fields.push(("gui_flags", format!("{:#x}", gui.flags)));
        fields.push(("gui_active", hex(gui.hwndActive as usize)));
        fields.push(("gui_focus", hex(gui.hwndFocus as usize)));
        fields.push(("gui_capture", hex(gui.hwndCapture as usize)));
        fields.push(("gui_menu", hex(gui.hwndMenuOwner as usize)));
    } else {
        for key in [
            "gui_flags",
            "gui_active",
            "gui_focus",
            "gui_capture",
            "gui_menu",
        ] {
            fields.push((key, "-".to_owned()));
        }
    }
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `last` is initialized with its documented size.
    if unsafe { GetLastInputInfo(&raw mut last) } != 0 {
        // SAFETY: plain tick counter query, no pointers.
        let now = unsafe { GetTickCount() };
        fields.push(("last_input_ms", now.wrapping_sub(last.dwTime).to_string()));
    } else {
        fields.push(("last_input_ms", "-".to_owned()));
    }
    // SAFETY: asynchronous key-state queries are read-only.
    let alt = unsafe { GetAsyncKeyState(i32::from(VK_MENU)) } < 0;
    // SAFETY: same read-only key-state query.
    let tab = unsafe { GetAsyncKeyState(i32::from(VK_TAB)) } < 0;
    fields.push(("alt", alt.to_string()));
    fields.push(("tab", tab.to_string()));
    let mut lock_timeout = 0u32;
    // SAFETY: SPI_GETFOREGROUNDLOCKTIMEOUT writes one DWORD into `lock_timeout`.
    if unsafe {
        SystemParametersInfoW(
            SPI_GETFOREGROUNDLOCKTIMEOUT,
            0,
            (&raw mut lock_timeout).cast(),
            0,
        )
    } != 0
    {
        fields.push(("fg_lock_ms", lock_timeout.to_string()));
    }
    fields
}

/// Minimized / visible / cloaked state of one window.
pub(crate) fn window_fields(hwnd: usize) -> Vec<(&'static str, String)> {
    if hwnd == 0 {
        return vec![
            ("min", "-".to_owned()),
            ("vis", "-".to_owned()),
            ("cloak", "-".to_owned()),
        ];
    }
    // SAFETY: Win32 validates the handle and reports false state for dead windows.
    let minimized = unsafe { IsIconic(hwnd as HWND) } != 0;
    // SAFETY: same read-only window-state query.
    let visible = unsafe { IsWindowVisible(hwnd as HWND) } != 0;
    let mut cloaked = 0u32;
    // SAFETY: DWMWA_CLOAKED writes one DWORD into the local `cloaked`.
    let status = unsafe {
        DwmGetWindowAttribute(
            hwnd as HWND,
            DWMWA_CLOAKED as u32,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    vec![
        ("min", minimized.to_string()),
        ("vis", visible.to_string()),
        (
            "cloak",
            if status >= 0 {
                cloaked.to_string()
            } else {
                "-".to_owned()
            },
        ),
    ]
}

/// Style and visibility of the Alt+Tab overlay window.
pub(crate) fn overlay_fields() -> Vec<(&'static str, String)> {
    let hwnd = super::TARGET_HWND.load(Ordering::Acquire);
    if hwnd == 0 {
        return vec![("overlay", "-".to_owned())];
    }
    let window = hwnd as HWND;
    // SAFETY: read-only style/visibility queries for our own live popup.
    unsafe {
        vec![
            ("overlay", hex(hwnd)),
            (
                "overlay_style",
                format!("{:#x}", GetWindowLongPtrW(window, GWL_STYLE)),
            ),
            (
                "overlay_ex",
                format!("{:#x}", GetWindowLongPtrW(window, GWL_EXSTYLE)),
            ),
            ("overlay_vis", (IsWindowVisible(window) != 0).to_string()),
        ]
    }
}

/// Compact `hwnd:monitor:role:primary` list of the live docks, main first.
pub(crate) fn dock_topology_from(docks: &[usize]) -> String {
    let mut out = String::new();
    let primary_monitor = primary_monitor();
    for (index, dock) in docks.iter().enumerate() {
        if index != 0 {
            out.push(',');
        }
        let monitor = monitor_of(*dock);
        let role = if index == 0 { "main" } else { "sec" };
        let is_primary = u8::from(monitor == primary_monitor);
        let _ = write!(out, "{dock:#x}:{monitor:#x}:{role}:{is_primary}");
    }
    out
}

pub(crate) fn dock_topology() -> String {
    dock_topology_from(&crate::dock::run::active_dock_hwnds())
}

/// First live dock hosted by `monitor` (0 when none matches).
pub(crate) fn dock_on_monitor(monitor: usize) -> usize {
    crate::dock::run::active_dock_hwnds()
        .into_iter()
        .find(|&dock| monitor_of(dock) == monitor)
        .unwrap_or(0)
}
