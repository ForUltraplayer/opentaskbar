#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::cast_lossless)]
use crate::dock::layout::{
    ShowDesktopKeyPhase, ShowDesktopShortcutAction, ShowDesktopShortcutEvent,
    show_desktop_shortcut_decide, show_desktop_shortcut_target,
};
use crate::dock::*;
pub use opentaskbar_widgets_ui::GenieWindowAction;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
    MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput,
};

type HotkeySignature = (
    usize,
    Option<opentaskbar_core::hotkey::HotkeyBinding>,
    Option<opentaskbar_core::hotkey::HotkeyBinding>,
    Vec<(i32, Option<opentaskbar_core::hotkey::HotkeyBinding>)>,
);

thread_local! {
    static UPDATE_DOCK_READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static UPDATE_RECOVERY_CHECKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static UPDATE_RECOVERY_RETRIES: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    /// Cached hotkey bindings last applied on the primary dock HWND so unrelated
    /// settings edits never churn `UnregisterHotKey`/`RegisterHotKey`.
    static LAST_HOTKEY_SIGNATURE: std::cell::RefCell<Option<HotkeySignature>> =
        const { std::cell::RefCell::new(None) };
    /// `(hotkey_id, binding_display)` pairs whose 1409 registration failure was already
    /// logged; prevents flooding the log on repeated reloads or session unlocks.
    static WARNED_HOTKEY_FAILURES: std::cell::RefCell<HashSet<(i32, String)>> =
        std::cell::RefCell::new(HashSet::new());
    /// True after `win_key_hook` consumes a `Win+1..9` chord so releasing `Win`
    /// never triggers a standalone Win-key dock reveal or Start menu popup.
    static WIN_COMBO_CONSUMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// `D` key-down owned by the `Win+D` Show Desktop interception. Auto-repeat
    /// is swallowed until the matching key-up clears it, so one press toggles
    /// exactly once.
    static SHOW_DESKTOP_KEY_LATCH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// First `D` key-down of the current press: a failed dispatch is logged once
    /// per press instead of on every auto-repeat.
    static SHOW_DESKTOP_KEY_SEEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Win press swallowed at keydown by the buffered-key pattern (see
    /// `layout::win_tap_decide`); cleared when its keyup is answered.
    static BUFFERED_WIN_KEY: std::cell::Cell<Option<BufferedWinKey>> =
        const { std::cell::Cell::new(None) };
    /// Latch dispatched `Win+0..9` and `Win+B` presses until key-up so holding
    /// a shortcut cannot repeatedly toggle a slot or reset tray focus.
    static WIN_SLOT_KEY_LATCH: std::cell::Cell<u16> = const { std::cell::Cell::new(0) };
    /// Bit 0/1: synthetic LWIN/RWIN DOWN successfully injected by this hook.
    /// Record both sides independently; never overwrite an unreleased side.
    static REPLAYED_WIN_DOWN: std::cell::Cell<u8> =
        const { std::cell::Cell::new(0) };
    /// Debounce stamp for `WM_APP_WINKEY_REVEAL` (~120 ms) so Win-key spam doesn't stutter.
    static LAST_WIN_REVEAL_POST: std::cell::Cell<Option<Instant>> =
        const { std::cell::Cell::new(None) };
    /// Debounce stamp for the buffered Win-tap Start toggle. It must not be
    /// shorter than the dock's `START_TOGGLE_DEBOUNCE`, otherwise the hook
    /// swallows a tap that the dock then silently drops.
    static LAST_WIN_TOGGLE_POST: std::cell::Cell<Option<Instant>> =
        const { std::cell::Cell::new(None) };
    /// Monitor snapshotted on Win *keydown* (before Windows switches foreground
    /// to Start or the shell), forwarded via `wparam` of `WM_APP_WINKEY_REVEAL`.
    static WIN_KEY_DOWN_MONITOR: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Pure filter selecting non-zero dock HWNDs to receive wake messages.
#[must_use]
pub(crate) fn collect_live_dock_hwnds(hwnds: &[usize]) -> Vec<usize> {
    hwnds.iter().copied().filter(|&h| h != 0).collect()
}

/// Whether the thread of `hwnd` stopped reading its messages. Never blocks:
/// the window manager keeps this state itself.
pub(crate) fn window_hangs(hwnd: usize) -> bool {
    // SAFETY: accepts any window value and only reads its input state.
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsHungAppWindow(hwnd as HWND) != 0 }
}

/// Docks that can act on a key which the hook then swallows. A post to a hung
/// window succeeds although nobody reads it: the key would be lost for the
/// whole system until the watchdog ends the dock, so it must reach Windows.
fn answering_docks(hwnds: &[usize], hangs: impl Fn(usize) -> bool) -> Vec<usize> {
    let mut docks = collect_live_dock_hwnds(hwnds);
    docks.retain(|&hwnd| !hangs(hwnd));
    docks
}

/// [`answering_docks`] for the hook thread. A busy registry counts as no dock,
/// because the hook must never wait.
fn answering_dock_hwnds() -> Vec<usize> {
    let hwnds = match ACTIVE_DOCK_HWNDS.try_lock() {
        Ok(list) => list.clone(),
        Err(_) => return Vec::new(),
    };
    answering_docks(&hwnds, window_hangs)
}

pub(crate) fn attention_relay_targets(
    docks: &[usize],
    source: usize,
) -> impl Iterator<Item = usize> + '_ {
    docks
        .iter()
        .copied()
        .filter(move |&dock| dock != 0 && dock != source)
}

/// Windows delivers shell hook attention events to the main dock. Post them
/// to the other docks so they can update their own window slots.
pub(crate) fn post_attention_relay(source: usize, event: usize, target_hwnd: usize) {
    DOCK_HWNDS.with_borrow(|docks| {
        for dock in attention_relay_targets(docks, source) {
            // SAFETY: this only queues a message to each dock window on the UI thread.
            unsafe {
                let _ = PostMessageW(
                    dock as HWND,
                    WM_APP_ATTENTION_RELAY,
                    event,
                    target_hwnd as LPARAM,
                );
            }
        }
    });
}

/// Upper bound for the teardown after a shutdown request. The updater gives
/// the dock 12 s to exit after `WM_CLOSE`; a teardown blocked on a worker join
/// must not keep the process (and the single-instance lock) alive past it.
const SHUTDOWN_DEADLINE: Duration = Duration::from_secs(8);

pub(crate) use super::lifecycle::{RebuildReason, ShutdownReason};
static LIFECYCLE: super::lifecycle::Lifecycle = super::lifecycle::Lifecycle::new();
static SHUTDOWN_DEADLINE_ARMED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) fn shutdown_requested() -> bool {
    LIFECYCLE.shutdown_requested()
}

pub(crate) fn request_rebuild(reason: RebuildReason) -> bool {
    LIFECYCLE.request_rebuild(reason)
}

pub(crate) fn rebuild_pending() -> bool {
    LIFECYCLE.rebuilding()
}

fn stop_shutdown_monitors() {
    #[cfg(not(feature = "store"))]
    crate::platform::live_tray::stop();
    crate::platform::radio::stop_state_monitor();
}

/// The updater passes an inherited event to the installed executable. Signal
/// it only after a dock exists and native taskbar replacement is verified.
pub(crate) fn acknowledge_update_startup() {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::SetEvent;

    static EVENT: OnceLock<Option<usize>> = OnceLock::new();
    static FINISHED: AtomicBool = AtomicBool::new(false);
    if shutdown_requested() || rebuild_pending() || !UPDATE_DOCK_READY.get() {
        return;
    }
    if crate::taskbar_consent::replacement_enabled()
        && !opentaskbar_shell::taskbar::replacement_is_verified()
    {
        return;
    }
    if !UPDATE_RECOVERY_CHECKED.get() {
        let checked = opentaskbar_platform::update::recover_update_transaction_after_startup();
        let retries = UPDATE_RECOVERY_RETRIES.get().saturating_add(1);
        UPDATE_RECOVERY_RETRIES.set(retries);
        UPDATE_RECOVERY_CHECKED.set(checked || retries >= 90);
    }
    if FINISHED.load(Ordering::Acquire) {
        return;
    }
    let event = EVENT.get_or_init(|| {
        std::env::args_os().skip(1).find_map(|arg| {
            arg.to_str()?
                .strip_prefix("--update-ack=")?
                .parse::<usize>()
                .ok()
                .filter(|&value| value != 0)
        })
    });
    let Some(event) = *event else {
        FINISHED.store(true, Ordering::Release);
        return;
    };
    if FINISHED.swap(true, Ordering::AcqRel) {
        return;
    }
    // SAFETY: The updater explicitly inherits this event into the new process.
    // A malformed handle fails without acknowledging the transaction.
    unsafe {
        let handle = event as windows_sys::Win32::Foundation::HANDLE;
        let signalled = SetEvent(handle) != 0;
        // This process owns the inherited handle whether or not the signal
        // succeeded; leaving it open would leak it for the process lifetime.
        // CloseHandle normally returns an error for an invalid handle, but a
        // debugger can surface that failure as an exception for an invalid or
        // pseudo handle, so a malformed --update-ack can still interrupt the
        // process under a debugger.
        let _ = CloseHandle(handle);
        if !signalled {
            opentaskbar_core::log::warn("Could not acknowledge update startup.");
        }
    }
}

/// Records why the dock is shutting down and arms a bounded exit deadline in
/// case a teardown step blocks. Call before posting `WM_QUIT` on every real
/// shutdown path. The forced exit is a shutdown backstop, not a crash report,
/// so it keeps exit code 0 for the updater.
pub(crate) fn prepare_shutdown(reason: ShutdownReason) {
    use std::sync::atomic::Ordering;
    let first_request = LIFECYCLE.request_shutdown(reason);
    if SHUTDOWN_DEADLINE_ARMED.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("opentaskbar-exit-deadline".into())
        .spawn(|| {
            std::thread::sleep(SHUTDOWN_DEADLINE);
            // Never acquire the logger or another application lock on this path.
            // `TerminateProcess` skips CRT/DLL detach, which can itself block
            // on a loader lock held by the hung UI thread; `std::process::exit`
            // would run that machinery first. Exit code 0 keeps the updater
            // treating this as the intended shutdown.
            // SAFETY: this is the final statement of the deadline backstop.
            unsafe {
                windows_sys::Win32::System::Threading::TerminateProcess(
                    windows_sys::Win32::System::Threading::GetCurrentProcess(),
                    0,
                );
            }
        });
    if let Err(err) = spawned {
        SHUTDOWN_DEADLINE_ARMED.store(false, Ordering::SeqCst);
        opentaskbar_core::log::warn(format!(
            "Could not start the shutdown deadline thread: {err}"
        ));
    }
    if first_request {
        opentaskbar_core::log::info(format!("Dock shutdown requested: {reason}."));
        // Forensic breadcrumb, written once per shutdown and removed only after
        // the native taskbar has been restored. If the process is terminated by
        // the deadline (or crashes) before restoration, the next start reports
        // the unfinished reason instead of leaving the user with a hidden
        // taskbar and no diagnosis. One small file write, never per frame.
        let _ = std::fs::write(
            opentaskbar_core::paths::journal_path(SHUTDOWN_MARKER),
            reason.to_string(),
        );
    }
}

/// Publishes the outcome of a replacement start and returns the retries left.
/// A changed outcome moves every dock beside the native taskbar or off it.
pub(crate) fn taskbar_started(
    start: opentaskbar_shell::taskbar::ReplacementStart,
    retries: u8,
) -> u8 {
    let active = opentaskbar_shell::session::replacement_active();
    let (phase, retries) = crate::taskbar_consent::after_start(start, active, retries);
    if crate::taskbar_consent::set_phase(phase) {
        opentaskbar_core::log::info(format!("Native taskbar: {phase:?} after {start:?}."));
        notify_native_bar_changed(phase);
    }
    retries
}

/// The native taskbar came back while the dock keeps running.
pub(crate) fn taskbar_replacement_lost() {
    let phase = crate::taskbar_consent::TaskbarPhase::Kept;
    if crate::taskbar_consent::set_phase(phase) {
        notify_native_bar_changed(phase);
    }
}

fn notify_native_bar_changed(phase: crate::taskbar_consent::TaskbarPhase) {
    dispatch_native_bar_change(
        phase,
        || {
            crate::platform::live_tray::request_stop();
            crate::platform::taskbar_overlay::request_stop();
        },
        post_native_bar_changed,
    );
}

fn dispatch_native_bar_change(
    phase: crate::taskbar_consent::TaskbarPhase,
    stop_observers: impl FnOnce(),
    refresh_docks: impl FnOnce(),
) {
    // A failed start or lost recovery can leave the dock running beside
    // Explorer. Stop both observers now, but defer joins to normal shutdown.
    if phase == crate::taskbar_consent::TaskbarPhase::Kept {
        stop_observers();
    }
    refresh_docks();
}

fn post_native_bar_changed() {
    let docks = ACTIVE_DOCK_HWNDS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    for hwnd in collect_live_dock_hwnds(&docks) {
        // SAFETY: a pointer-free post to our own dock window; it fails safely
        // when that window has closed.
        unsafe {
            let _ = PostMessageW(hwnd as HWND, crate::dock::messages::WM_APP_NATIVE_BAR, 0, 0);
        }
    }
}

/// Marks a shutdown that has not yet restored the native taskbar.
pub const SHUTDOWN_MARKER: &str = "shutdown-in-progress.txt";

/// Hides every dock window before the native taskbar is restored.
///
/// Restore deliberately runs ahead of the remaining teardown (window
/// destruction, GPU/DComp release, worker joins) so a hung teardown can never
/// leave the user without a taskbar. The dock windows therefore outlive the
/// restore by up to a second; if they stay visible, the topmost dock covers
/// Explorer's freshly restored taskbar until it is destroyed. Hiding here is
/// cheap and idempotent, and never depends on teardown completing.
fn hide_dock_windows_for_shutdown() {
    DOCK_HWNDS.with_borrow(|docks| {
        for &dock in docks {
            if dock == 0 {
                continue;
            }
            // SAFETY: dock HWNDs are live top-level windows owned by this UI thread.
            unsafe { crate::dock::autohide::apply_hwnd_hidden(dock as HWND, true) };
        }
    });
}

/// Restores the native taskbar and clears the forensic marker only when no
/// recovery is pending. A failed or unverified restore keeps the marker so the
/// next start can report the unfinished shutdown. Idempotent: every shutdown
/// path may call it, and only the first call does the restore work.
pub(crate) fn end_replacement_for_shutdown() {
    // A prepared-but-unused watchdog image holds file handles; release them
    // with the session that requested them.
    opentaskbar_shell::watchdog::cancel_preparation();
    design::glass_guard::shutdown();
    hide_dock_windows_for_shutdown();
    opentaskbar_shell::taskbar::end_replacement();
    if opentaskbar_shell::taskbar::should_clear_shutdown_marker(
        opentaskbar_shell::journal::has_pending(),
        opentaskbar_shell::taskbar::final_shutdown_verified(),
    ) {
        let _ = std::fs::remove_file(opentaskbar_core::paths::journal_path(SHUTDOWN_MARKER));
    }
}

/// Monitor that owns the active Win tap: foreground window's monitor, falling
/// back to the cursor's monitor when no foreground window exists.
#[must_use]
pub(crate) fn foreground_monitor_or_cursor_fallback() -> usize {
    // SAFETY: read-only Win32 queries; both monitor lookups are side-effect free.
    unsafe {
        let foreground = GetForegroundWindow();
        if !foreground.is_null() {
            return MonitorFromWindow(foreground, MONITOR_DEFAULTTONEAREST) as usize;
        }
        cursor_monitor_handle()
    }
}

/// Monitor under the pointer, `0` when the cursor position cannot be read.
#[must_use]
fn cursor_monitor_handle() -> usize {
    // SAFETY: read-only cursor and monitor queries.
    unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut pt) != 0 {
            return MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) as usize;
        }
        0
    }
}

/// Monitor of the eligible foreground application window, `0` when the
/// foreground is not an external application window. Reuses the Alt+Tab anchor
/// policy so OpenTaskbar's own surfaces, the desktop and the shell taskbar
/// never decide which display `Win+D` targets.
#[must_use]
fn active_window_monitor_handle() -> usize {
    // SAFETY: read-only foreground and monitor queries.
    unsafe {
        let foreground = GetForegroundWindow();
        if switcher_anchor_window(foreground) {
            return MonitorFromWindow(foreground, MONITOR_DEFAULTTONEAREST) as usize;
        }
        0
    }
}

/// Shell/desktop classes whose windows span monitors (or belong to the shell),
/// so they cannot identify the display the user is actually working on.
const SWITCHER_IGNORED_CLASSES: [&str; 5] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
];

/// True when `hwnd` is a real external application window that can anchor the
/// Alt+Tab overlay: not OpenTaskbar's own overlay/dock/island, not the desktop
/// or the shell taskbar.
fn switcher_anchor_window(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let mut pid = 0u32;
    // SAFETY: read-only identity query; invalid handles are reported as 0.
    unsafe { GetWindowThreadProcessId(hwnd, &raw mut pid) };
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    let mut buffer = [0u16; 128];
    // SAFETY: `buffer` is valid for `buffer.len()` UTF-16 units.
    let len = unsafe { GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
    let len = usize::try_from(len).unwrap_or(0).min(buffer.len());
    let class = String::from_utf16_lossy(&buffer[..len]);
    !SWITCHER_IGNORED_CLASSES
        .iter()
        .any(|ignored| class.eq_ignore_ascii_case(ignored))
}

/// Monitor that hosts the Alt+Tab gesture plus the source of that choice:
/// `foreground` for the active application window, `cursor` when no external
/// application window is active, and `desktop` when even the cursor is
/// unavailable. Skipping OpenTaskbar's own windows keeps a failed previous
/// session (whose overlay may still be the active window) from pinning the
/// switcher to the main Dock's display, and keeps the Windows primary monitor
/// independent from the active one.
#[must_use]
pub(crate) fn switcher_monitor_or_cursor() -> (usize, &'static str) {
    // SAFETY: read-only Win32 queries; every monitor lookup is side-effect free.
    unsafe {
        let foreground = GetForegroundWindow();
        if switcher_anchor_window(foreground) {
            return (
                MonitorFromWindow(foreground, MONITOR_DEFAULTTONEAREST) as usize,
                "foreground",
            );
        }
        let mut pt = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut pt) != 0 {
            return (
                MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) as usize,
                "cursor",
            );
        }
        (
            MonitorFromWindow(GetDesktopWindow(), MONITOR_DEFAULTTONEAREST) as usize,
            "desktop",
        )
    }
}

/// Posted by `win_key_hook` for `Win+1..9`/`Win+0` (`wParam = slot index 0..9`, `lParam = shift_down`).
pub(crate) const WM_APP_WIN_SLOT: u32 = WM_APP + 0x23;
pub(crate) const WIN_TRAY_FOCUS: usize = usize::MAX;
static TRAY_KEYBOARD_ENABLED: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_tray_keyboard_gate(settings: &DockSettings) {
    TRAY_KEYBOARD_ENABLED.store(
        crate::runtime_mode::hooks_enabled() && settings.show_tray_button,
        Ordering::Relaxed,
    );
}
/// Posted by `win_key_hook` when Dynamic Island intercepts hardware volume keys.
pub(crate) const WM_APP_VOLUME_KEY: u32 = WM_APP + 0x24;
/// Core Audio reported a new output level (`VolumeWatcher::take_level`).
pub(crate) const WM_APP_VOLUME_CHANGED: u32 = WM_APP + 0x27;
/// The default output device changed (`VolumeWatcher::rebind`).
pub(crate) const WM_APP_AUDIO_ENDPOINT_CHANGED: u32 = WM_APP + 0x28;
/// An app set, changed or cleared its taskbar overlay badge (`taskbar_overlay`).
pub(crate) const WM_APP_OVERLAY_ICONS: u32 = WM_APP + 0x29;
/// The pointer moved off dock content into the headroom (`sync_input_region`).
pub(crate) const WM_APP_INPUT_REGION: u32 = WM_APP + 0x2B;
/// A dock must rescan for a fullscreen app on its monitor (`post_fullscreen_recheck`).
pub(crate) const WM_APP_FULLSCREEN_RECHECK: u32 = WM_APP + 0x2A;
/// The window picker activated another app; re-read the external foreground.
pub(crate) const WM_APP_EXTERNAL_FOREGROUND: u32 = WM_APP + 0x2C;
/// An external Command Palette / CLI invocation delivered a validated command via `WM_COPYDATA`.
pub(crate) const WM_APP_EXTERNAL_COMMAND: u32 = WM_APP + 0x2D;
/// Auxiliary surfaces (hover preview, window picker, groups widget) route
/// window activate/toggle/close through the dock UI thread so Genie runs.
pub(crate) const WM_APP_GENIE_WINDOW_ACTION: u32 = WM_APP + 0x31;
/// Global `EVENT_SYSTEM_MINIMIZESTART` (`lparam = 0`) / `EVENT_SYSTEM_MINIMIZEEND`
/// (`lparam = 1`) notification for external minimize/restore snapshot capture.
pub(crate) const WM_APP_EXTERNAL_MINIMIZE: u32 = WM_APP + 0x32;
/// An attention flash or redraw received by the dock that owns the shell hook.
pub(crate) const WM_APP_ATTENTION_RELAY: u32 = WM_APP + 0x33;
pub(crate) const WM_APP_WINDOW_MOVED: u32 = WM_APP + 0x35;
pub(crate) const WM_APP_SHELL_RESTARTED: u32 = WM_APP + 0x36;
/// The Show Desktop edge strip routes clicks back to its owning dock so the
/// existing Genie engine can animate the operation on the UI thread.
pub(crate) const WM_APP_SHOW_DESKTOP: u32 = WM_APP + 0x37;
/// Posted by `win_key_hook` for an intercepted `Win+D` in a per-monitor mode
/// (`wParam` = target monitor handle, `0` = the receiving dock's monitor). The
/// operation is always monitor-local and limited to the current virtual desktop.
pub(crate) const WM_APP_SHOW_DESKTOP_SHORTCUT: u32 = WM_APP + 0x3E;
pub(crate) const WM_APP_SHELL_WINDOW_EVENT: u32 = WM_APP + 0x38;
/// First message-loop turn after the dock painted: applies startup work that
/// was kept out of the first frame (Dynamic Island windows).
pub(crate) const WM_APP_STARTUP_DEFERRED: u32 = WM_APP + 0x3C;

/// Only the main dock registers the shell hook. Relay window lifecycle events
/// so secondary docks run the same creation follow-ups and reconciliation.
pub(crate) fn relay_shell_window_event(owner: usize, event: usize, hwnd: usize) {
    DOCK_HWNDS.with(|list| {
        for &dock in list.borrow().iter().filter(|&&dock| dock != owner) {
            // SAFETY: the message carries values only, with no borrowed pointers.
            unsafe {
                PostMessageW(
                    dock as HWND,
                    WM_APP_SHELL_WINDOW_EVENT,
                    event,
                    hwnd as isize,
                )
            };
        }
    });
}
/// Effective power mode or power plan changed via OS notification (`PowerModeWatcher`).
pub(crate) const WM_APP_POWER_MODE_CHANGED: u32 = WM_APP + 0x3A;

const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
const EVENT_SYSTEM_MOVESIZEEND: u32 = 0x000B;

static WINDOW_MOVE_PENDING: AtomicBool = AtomicBool::new(false);

pub(crate) fn clear_window_move_pending() {
    WINDOW_MOVE_PENDING.store(false, Ordering::Release);
}

unsafe extern "system" fn window_move_hook(
    _hook: HANDLE,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if hwnd.is_null() || id_object != 0 || id_child != 0 {
        return;
    }
    // A fullscreen window can move between monitors without changing focus.
    post_fullscreen_recheck();
    // Coalesce rapid move/resize bursts so each dock gets one message per drain.
    if WINDOW_MOVE_PENDING.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut delivered = false;
    DOCK_HWNDS.with(|list| {
        for &dock in list.borrow().iter() {
            // SAFETY: the posted message contains no borrowed pointers.
            if unsafe { PostMessageW(dock as HWND, WM_APP_WINDOW_MOVED, 0, 0) } != 0 {
                delivered = true;
            }
        }
    });
    if !delivered {
        // Never leave the latch stuck when no dock received the message.
        WINDOW_MOVE_PENDING.store(false, Ordering::Release);
    }
}

fn install_window_move_hook() -> HANDLE {
    // SAFETY: the out-of-context callback only posts to this thread's docks.
    unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_MOVESIZEEND,
            EVENT_SYSTEM_MOVESIZEEND,
            std::ptr::null_mut(),
            Some(window_move_hook),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    }
}

const MAX_PENDING_GENIE_ACTIONS: usize = 16;

pub(super) enum QueuedGenieAction {
    Native(GenieWindowAction),
    Visual(super::genie::ActivationVisual),
}

static PENDING_GENIE_ACTIONS: Mutex<std::collections::VecDeque<(usize, QueuedGenieAction)>> =
    Mutex::new(std::collections::VecDeque::new());

/// Routes a window activate/toggle/close request to a live dock HWND so Genie
/// handles the transition on the dock UI thread. Returns `false` if no dock
/// window is currently registered (caller should fall back to `tracker`).
pub(crate) fn post_genie_window_action(
    target_dock_hwnd: Option<usize>,
    action: GenieWindowAction,
) -> bool {
    let action_hwnd = match action {
        GenieWindowAction::Activate { hwnd, .. }
        | GenieWindowAction::ActivateOrToggle { hwnd, .. }
        | GenieWindowAction::Close { hwnd, .. } => hwnd,
    };
    queue_genie_action(
        target_dock_hwnd,
        action_hwnd,
        QueuedGenieAction::Native(action),
    )
}

pub(super) fn queue_genie_action(
    target_dock_hwnd: Option<usize>,
    action_hwnd: usize,
    action: QueuedGenieAction,
) -> bool {
    let dock_hwnd = target_dock_hwnd.filter(|&h| h != 0).or_else(|| {
        let guard = ACTIVE_DOCK_HWNDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let live = collect_live_dock_hwnds(&guard);
        drop(guard);
        if action_hwnd != 0 && live.len() > 1 {
            // SAFETY: MonitorFromWindow safely returns the nearest monitor handle for any HWND.
            let target_mon = unsafe {
                windows_sys::Win32::Graphics::Gdi::MonitorFromWindow(
                    action_hwnd as HWND,
                    windows_sys::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST,
                )
            };
            if !target_mon.is_null()
                && let Some(&matched) = live.iter().find(|&&h| {
                    // SAFETY: MonitorFromWindow on a live dock HWND.
                    unsafe {
                        windows_sys::Win32::Graphics::Gdi::MonitorFromWindow(
                            h as HWND,
                            windows_sys::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST,
                        ) == target_mon
                    }
                })
            {
                return Some(matched);
            }
        }
        live.into_iter().next()
    });
    let Some(dock_hwnd) = dock_hwnd else {
        return false;
    };
    let mut queue = PENDING_GENIE_ACTIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // PostMessage does not dispatch synchronously. Keep the lock until the
    // command is visible, and never leave a failed post for a later click.
    if queue.len() >= MAX_PENDING_GENIE_ACTIONS
        || unsafe { PostMessageW(dock_hwnd as HWND, WM_APP_GENIE_WINDOW_ACTION, 0, 0) } == 0
    {
        return false;
    }
    queue.push_back((dock_hwnd, action));
    true
}

/// A different monitor may process its wake-up first.
pub(super) fn take_genie_action(hwnd: usize) -> Option<QueuedGenieAction> {
    let mut queue = PENDING_GENIE_ACTIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let index = queue.iter().position(|(owner, _)| *owner == hwnd)?;
    queue.remove(index).map(|(_, action)| action)
}

/// Redirects an all-monitor Show Desktop click from a secondary dock to the
/// main dock. The main dock owns the process-wide toggle state, while the
/// default mode remains local to the clicked monitor.
pub(crate) fn post_show_desktop_to_main(target_monitor: usize) -> bool {
    post_show_desktop_message_to_main(WM_APP_SHOW_DESKTOP, target_monitor, 0)
}

/// Redirects a `Win+D` handled by a light-strip dock to the main dock without
/// losing the shortcut scope: the main dock must not fall back to the
/// dock-button all-monitor / cross-desktop settings.
pub(crate) fn post_show_desktop_shortcut_to_main(target_monitor: usize, exclude: usize) -> bool {
    post_show_desktop_message_to_main(WM_APP_SHOW_DESKTOP_SHORTCUT, target_monitor, exclude)
}

fn post_show_desktop_message_to_main(message: u32, target_monitor: usize, exclude: usize) -> bool {
    let dock_hwnd = {
        let guard = ACTIVE_DOCK_HWNDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        collect_live_dock_hwnds(&guard)
            .into_iter()
            .find(|hwnd| *hwnd != exclude)
    };
    let Some(dock_hwnd) = dock_hwnd else {
        return false;
    };
    // SAFETY: the message carries no pointers or owned data.
    unsafe { PostMessageW(dock_hwnd as HWND, message, target_monitor, 0) != 0 }
}

/// Live Dock hosted by the monitor that owns `hwnd` (0 when that display has no
/// Dock). Used to keep Genie on the target window's own monitor instead of
/// animating from an unrelated Dock.
pub(crate) fn dock_on_monitor_of_window(hwnd: usize) -> usize {
    if hwnd == 0 {
        return 0;
    }
    // SAFETY: read-only monitor lookup for any HWND.
    let monitor = unsafe { MonitorFromWindow(hwnd as HWND, MONITOR_DEFAULTTONEAREST) };
    let docks = {
        let active = ACTIVE_DOCK_HWNDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        collect_live_dock_hwnds(&active)
    };
    docks
        .into_iter()
        .find(|dock| {
            // SAFETY: registered Dock HWNDs are live; the lookup is read-only.
            unsafe { MonitorFromWindow(*dock as HWND, MONITOR_DEFAULTTONEAREST) == monitor }
        })
        .unwrap_or(0)
}

pub(crate) fn post_show_desktop_to_monitor(monitor: usize) -> bool {
    if monitor == 0 {
        return false;
    }
    let docks = {
        let active = ACTIVE_DOCK_HWNDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        collect_live_dock_hwnds(&active)
    };
    let owner = docks.iter().copied().find(|hwnd| {
        // SAFETY: the registry contains borrowed dock HWNDs.
        unsafe { MonitorFromWindow(*hwnd as HWND, MONITOR_DEFAULTTONEAREST) as usize == monitor }
    });
    let dock_hwnd = owner.or_else(|| docks.first().copied());
    let target_monitor = if owner.is_some() { 0 } else { monitor };
    let Some(dock_hwnd) = dock_hwnd else {
        return false;
    };
    // SAFETY: the message carries no pointers or owned data.
    unsafe { PostMessageW(dock_hwnd as HWND, WM_APP_SHOW_DESKTOP, target_monitor, 0) != 0 }
}

/// `Win+D` variant of the Show Desktop routing used by the low-level hook: the
/// target monitor comes from the hook (cursor or active window). Unlike
/// [`post_show_desktop_to_monitor`] it runs on the hook thread, so it must never
/// block: a busy dock registry or a hung dock fails the post and the caller lets
/// the key pass through to Windows instead of swallowing it.
pub(crate) fn post_show_desktop_shortcut(target_monitor: usize) -> bool {
    let docks = answering_dock_hwnds();
    let owner = docks.iter().copied().find(|hwnd| {
        // SAFETY: the registry contains borrowed dock HWNDs.
        target_monitor != 0
            && unsafe { MonitorFromWindow(*hwnd as HWND, MONITOR_DEFAULTTONEAREST) as usize }
                == target_monitor
    });
    let Some(dock_hwnd) = owner.or_else(|| docks.first().copied()) else {
        return false;
    };
    // SAFETY: the message carries no pointers or owned data.
    unsafe {
        PostMessageW(
            dock_hwnd as HWND,
            WM_APP_SHOW_DESKTOP_SHORTCUT,
            target_monitor,
            0,
        ) != 0
    }
}

const MAX_PENDING_EXTERNAL_COMMANDS: usize = 16;

static PENDING_EXTERNAL_COMMANDS: Mutex<
    std::collections::VecDeque<opentaskbar_core::external_command::ExternalCommand>,
> = Mutex::new(std::collections::VecDeque::new());

/// Enqueues a validated external command delivered over `WM_COPYDATA` (bounded to avoid flood).
pub(crate) fn enqueue_external_command(
    command: opentaskbar_core::external_command::ExternalCommand,
) {
    let mut queue = PENDING_EXTERNAL_COMMANDS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if queue.len() >= MAX_PENDING_EXTERNAL_COMMANDS {
        queue.pop_front();
    }
    queue.push_back(command);
}

/// Drains queued external commands on the dock UI thread in FIFO order.
pub(crate) fn drain_external_commands() -> Vec<opentaskbar_core::external_command::ExternalCommand>
{
    let mut queue = PENDING_EXTERNAL_COMMANDS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    queue.drain(..).collect()
}
pub(crate) const VOLUME_KEY_MUTE: usize = 0;
pub(crate) const VOLUME_KEY_UP: usize = 1;
pub(crate) const VOLUME_KEY_DOWN: usize = 2;

const VK_VOLUME_MUTE_CODE: u32 = 0xAD;
const VK_VOLUME_DOWN_CODE: u32 = 0xAE;
const VK_VOLUME_UP_CODE: u32 = 0xAF;
const LLKHF_ALTDOWN_FLAG: u32 = 0x20;
const KEYEVENTF_KEYUP_FLAG: u32 = 0x0002;
/// Unassigned virtual-key code injected as a harmless mask key when swallowing a
/// `Win+1..9` chord so Windows does not pop open the Start menu on `Win` release.
const VK_WIN_COMBO_MASK: u8 = 0xE8;
const WIN_KEY_REVEAL_DEBOUNCE_MS: u64 = 120;
/// Auto-repeat gap between repeated key-downs of one held key.
const ESCAPE_REPEAT_GAP_MS: u32 = 100;
/// Upper bound on queued repeat messages when their timestamps are unusable.
const ESCAPE_LONG_HOLD_MS: u128 = 100;
/// A release after an Escape-cancelled drag is swallowed only within this window;
/// an auto-repeat cancel inside the same burst keeps the latch armed.
pub(crate) const ESCAPE_BURST_GUARD_MS: u64 = 300;

thread_local! {
    /// Dock windows that currently have an active or armed item drag.
    static DRAG_ACTIVE_DOCKS: std::cell::RefCell<Vec<usize>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
mod escape_hook_tests {
    use super::{
        ESCAPE_LONG_HOLD_MS, ESCAPE_REPEAT_GAP_MS, LAST_ESCAPE_KEYDOWN, escape_repeat_suppressed,
        record_escape_keydown, record_escape_keyup,
    };
    use std::time::{Duration, Instant};

    #[test]
    fn only_a_real_escape_release_ends_the_repeat_burst() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
        use windows_sys::Win32::UI::WindowsAndMessaging::{LLKHF_INJECTED, LLKHF_UP};

        let t = Instant::now();
        let press = |ms| record_escape_keydown(ms, t + Duration::from_millis(u64::from(ms)));
        LAST_ESCAPE_KEYDOWN.set(None);
        assert!(!press(0));
        record_escape_keyup(u32::from(VK_ESCAPE), LLKHF_UP | LLKHF_INJECTED);
        assert!(press(30));
        record_escape_keyup(u32::from(VK_RETURN), LLKHF_UP);
        assert!(press(60));
        record_escape_keyup(u32::from(VK_ESCAPE), LLKHF_UP);
        assert!(!press(90));
        LAST_ESCAPE_KEYDOWN.set(None);
    }

    #[test]
    fn queued_escape_presses_use_the_gap_between_input_events() {
        let t = Instant::now();
        let press = |time, ms| record_escape_keydown(time, t + Duration::from_millis(ms));
        LAST_ESCAPE_KEYDOWN.set(None);
        assert!(!press(1_000, 0));
        // With a missed release, two separate presses can arrive back-to-back.
        assert!(!press(1_220, 10));
        assert!(press(1_250, 20));
        assert!(press(1_350, 25));
        LAST_ESCAPE_KEYDOWN.set(None);
        assert!(!press(1_380, 27));
        assert!(!press(u32::MAX - 20, 30));
        assert!(press(9, 40));
        assert!(!press(110, 50));
        LAST_ESCAPE_KEYDOWN.set(None);
    }

    #[test]
    fn escape_repeat_guard_forwards_fresh_taps_and_skips_held_key() {
        let t0 = Instant::now();
        // First key-down of a burst always forwards.
        assert!(!escape_repeat_suppressed(None, 1_000, t0));
        // Auto-repeat continues the same press (close timestamps, quick delivery).
        assert!(escape_repeat_suppressed(
            Some((1_000, t0)),
            1_030,
            t0 + Duration::from_millis(30)
        ));
        // A genuinely new tap after Escape was released is forwarded again.
        assert!(!escape_repeat_suppressed(
            Some((1_000, t0)),
            2_000,
            t0 + Duration::from_millis(500)
        ));
        // A queued stale message must not be mistaken for a live repeat forever.
        assert!(!escape_repeat_suppressed(
            Some((1_000, t0)),
            1_000 + ESCAPE_REPEAT_GAP_MS,
            t0 + Duration::from_millis(ESCAPE_LONG_HOLD_MS as u64 + 1)
        ));
    }
}

/// True while `win_key_hook` should intercept hardware volume keys and route them to
/// the Dynamic Island Volume HUD instead of Windows's default volume OSD.
pub(crate) static REPLACE_VOLUME_OSD: AtomicBool = AtomicBool::new(false);

/// `Win+D` ownership mirrored from settings for the hook thread: `0` keeps the
/// native global Show Desktop, `1` targets the monitor under the cursor and `2`
/// targets the active window's monitor. The hook thread has no `DockState`, so
/// it reads this instead of the settings snapshot.
static SHOW_DESKTOP_INTERCEPT: AtomicU32 = AtomicU32::new(0);
const SHOW_DESKTOP_INTERCEPT_OFF: u32 = 0;
const SHOW_DESKTOP_INTERCEPT_CURSOR: u32 = 1;
const SHOW_DESKTOP_INTERCEPT_ACTIVE_WINDOW: u32 = 2;

/// Publishes the configured `Win+D` mode to the hook thread. Called whenever a
/// settings snapshot is applied, before the hook is installed or removed.
pub(crate) fn sync_show_desktop_shortcut(settings: &DockSettings) {
    SHOW_DESKTOP_INTERCEPT.store(
        match settings.show_desktop_mode {
            ShowDesktopMode::MonitorUnderCursor => SHOW_DESKTOP_INTERCEPT_CURSOR,
            ShowDesktopMode::ActiveWindowMonitor => SHOW_DESKTOP_INTERCEPT_ACTIVE_WINDOW,
            ShowDesktopMode::WindowsDefault | ShowDesktopMode::Unknown => {
                SHOW_DESKTOP_INTERCEPT_OFF
            }
        },
        Ordering::Relaxed,
    );
}

fn show_desktop_intercept_mode() -> ShowDesktopMode {
    match SHOW_DESKTOP_INTERCEPT.load(Ordering::Relaxed) {
        SHOW_DESKTOP_INTERCEPT_CURSOR => ShowDesktopMode::MonitorUnderCursor,
        SHOW_DESKTOP_INTERCEPT_ACTIVE_WINDOW => ShowDesktopMode::ActiveWindowMonitor,
        _ => ShowDesktopMode::WindowsDefault,
    }
}

/// Process-wide mirror of the thread-local `DOCK_HWNDS` list, updated wherever
/// `DOCK_HWNDS` is populated and cleared so `notify_start_menu_state_changed`
/// can safely post wake messages from any caller (including WinEvent callbacks).
static ACTIVE_DOCK_HWNDS: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// Snapshot of the live Dock HWNDs for diagnostics; never blocks the UI thread.
pub(crate) fn active_dock_hwnds() -> Vec<usize> {
    ACTIVE_DOCK_HWNDS
        .try_lock()
        .map(|docks| docks.clone())
        .unwrap_or_default()
}

/// Queue a diagnostic drain without waiting on the hook thread.
pub(crate) fn post_input_trace() -> bool {
    if let Ok(docks) = ACTIVE_DOCK_HWNDS.try_lock()
        && let Some(&hwnd) = docks.first()
    {
        // SAFETY: this only posts to a registered Dock HWND.
        return unsafe {
            PostMessageW(hwnd as HWND, super::input_trace::WM_INPUT_TRACE_HOOK, 0, 0) != 0
        };
    }
    false
}

pub(crate) fn dock_at_screen_point(point: POINT, source: usize) -> Option<usize> {
    super::widget_transfer::target_at(point)
        .filter(|target| {
            target.surface == super::widget_transfer::WidgetTransferSurface::Dock
                && target.hwnd != source
        })
        .map(|target| target.hwnd)
}

pub(crate) fn notify_external_foreground() {
    if let Ok(docks) = ACTIVE_DOCK_HWNDS.try_lock() {
        if alt_tab_3d::trace::relevant() {
            let mut fields = alt_tab_3d::trace::foreground_fields();
            fields.push((
                "docks",
                alt_tab_3d::trace::dock_topology_from(docks.as_slice()),
            ));
            fields.push(("pending", alt_tab_3d::pending_activation().to_string()));
            alt_tab_3d::trace::event(
                alt_tab_3d::trace::correlation(),
                "foreground-event",
                &fields,
            );
        }
        for &hwnd in docks.iter() {
            // SAFETY: pointer-free notification only. The regular poll also
            // refreshes history if a dock is rebuilding or its queue is full.
            unsafe { PostMessageW(hwnd as HWND, WM_APP_EXTERNAL_FOREGROUND, 0, 0) };
        }
    }
}

pub(crate) fn notify_window_moved() {
    let hwnds = {
        let active = ACTIVE_DOCK_HWNDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        collect_live_dock_hwnds(&active)
    };
    for hwnd in hwnds {
        // SAFETY: This notification contains no pointers and may be posted to a closing dock.
        unsafe { PostMessageW(hwnd as HWND, WM_APP_WINDOW_MOVED, 0, 0) };
    }
}

pub(crate) fn notify_shell_restarted() {
    let hwnds = {
        let guard = ACTIVE_DOCK_HWNDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        collect_live_dock_hwnds(&guard)
    };
    for hwnd in hwnds {
        // SAFETY: posting a pointer-free message to a published dock HWND.
        unsafe { PostMessageW(hwnd as HWND, WM_APP_SHELL_RESTARTED, 0, 0) };
    }
}

/// Posts `WM_APP_SYSTEM_THEME_CHANGED` to every live dock window after the
/// glass guard disables live glass so sibling monitors and islands repaint plain.
pub(crate) fn notify_glass_stopped() {
    let hwnds = {
        let guard = ACTIVE_DOCK_HWNDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        collect_live_dock_hwnds(&guard)
    };
    for hwnd in hwnds {
        // SAFETY: posting a pointer-free message to a published dock HWND.
        unsafe { PostMessageW(hwnd as HWND, super::WM_APP_SYSTEM_THEME_CHANGED, 0, 0) };
    }
}

/// Posts `WM_APP_DISMISS_POPUPS` to every live dock window so any open flyout
/// or context menu closes immediately (for example, when 3D Alt+Tab opens).
pub(crate) fn dismiss_active_popups() {
    let hwnds = {
        let guard = ACTIVE_DOCK_HWNDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        collect_live_dock_hwnds(&guard)
    };
    for hwnd in hwnds {
        // SAFETY: HWNDs were published by live dock windows on their UI thread;
        // `PostMessageW` is thread-safe and safely fails if a window already closed.
        unsafe {
            let _ = PostMessageW(hwnd as HWND, WM_APP_DISMISS_POPUPS, 0, 0);
        }
    }
}

/// Wakes every active dock window to repaint widget chips immediately after a
/// background telemetry worker (such as wireless battery probing) publishes
/// fresh data, avoiding up to a 2 s wait for the next `TIMER_WIDGETS` tick.
pub fn notify_widget_data_ready() {
    let hwnds = {
        let guard = ACTIVE_DOCK_HWNDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        collect_live_dock_hwnds(&guard)
    };
    for hwnd in hwnds {
        // SAFETY: HWNDs were published by live dock windows on their UI thread;
        // `PostMessageW` is thread-safe and safely fails if a window already closed.
        unsafe {
            let _ = PostMessageW(hwnd as HWND, WM_TIMER, TIMER_WIDGETS, 0);
        }
    }
}

/// Posts `WM_APP_START_MENU_STATE` to every active dock window: `wparam` is
/// `usize::from(open)` and `lparam` is the Start HWND (`0` on close). Registered
/// as the `start_menu_state::on_state_changed` subscriber from `main` so an
/// elevated fullscreen app that blocks `WH_KEYBOARD_LL` (UIPI) cannot stop
/// hidden docks from waking on Start open/close.
pub fn notify_start_menu_state_changed(open: bool, start_hwnd: usize) {
    let hwnds = {
        let guard = ACTIVE_DOCK_HWNDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        collect_live_dock_hwnds(&guard)
    };
    for hwnd in hwnds {
        // SAFETY: HWNDs were published by live dock windows on their UI thread;
        // `PostMessageW` is thread-safe and safely fails if a window already closed.
        unsafe {
            let _ = PostMessageW(
                hwnd as HWND,
                WM_APP_START_MENU_STATE,
                usize::from(open),
                start_hwnd as isize,
            );
        }
    }
}

#[link(name = "user32")]
unsafe extern "system" {
    fn keybd_event(b_vk: u8, b_scan: u8, dw_flags: u32, dw_extra_info: usize);
}

#[must_use]
pub(crate) fn replace_volume_osd_enabled(settings: &DockSettings) -> bool {
    let replace = settings
        .extra
        .get("DynamicIslandReplaceVolumeOsd")
        .and_then(|v| {
            v.as_bool()
                .or_else(|| v.as_str().map(|s| s.eq_ignore_ascii_case("true")))
        })
        .unwrap_or(true);
    settings.dynamic_island_enable && settings.hud_volume_enabled() && replace
}

/// Only consume the key if the dock actually accepted the corresponding action.
fn dispatch_volume_key(vk_code: u32, post: impl FnOnce(usize) -> bool) -> bool {
    match vk_code {
        VK_VOLUME_MUTE_CODE => post(VOLUME_KEY_MUTE),
        VK_VOLUME_UP_CODE => post(VOLUME_KEY_UP),
        VK_VOLUME_DOWN_CODE => post(VOLUME_KEY_DOWN),
        _ => false,
    }
}

pub(crate) fn sync_replace_volume_osd(settings: &DockSettings) {
    REPLACE_VOLUME_OSD.store(replace_volume_osd_enabled(settings), Ordering::Relaxed);
}

/// Whether to install shell-wide `Shell_TrayWnd` interception
/// (`live_tray::spy` and `taskbar_overlay::OverlayIconTap`).
///
/// Safe Mode skips them for isolation. When the native Windows taskbar stays
/// visible (`replace_windows_taskbar = false` or `--no-hide-taskbar`),
/// hijacking `Shell_TrayWnd`, broadcasting `TaskbarCreated` twice, and
/// rewriting `TaskbandHWND` interfere with Explorer coexistence (#683); the
/// dock falls back to UI Automation (`explorer_tray`) when the spy is absent,
/// matching Store builds.
#[must_use]
pub(crate) const fn should_start_shell_interception(
    shell_event_hooks: bool,
    replacement_enabled: bool,
) -> bool {
    shell_event_hooks && replacement_enabled
}

/// Pure gate for the global `WH_KEYBOARD_LL` hook ([`win_key_hook`]): it is
/// installed only while at least one of its consumers is enabled.
// One explicit flag per consumer keeps the gate readable and each feature's
// contribution testable; a bitmask or struct would obscure four independent
// settings checks.
#[allow(clippy::fn_params_excessive_bools)]
#[must_use]
pub(crate) const fn keyboard_hook_required(
    win_key_reveal: bool,
    replace_volume_osd: bool,
    win_slot_shortcuts: bool,
    show_desktop_shortcut: bool,
) -> bool {
    win_key_reveal || replace_volume_osd || win_slot_shortcuts || show_desktop_shortcut
}

/// Returns the 0-based dock slot index when a `Win+1..9` / `Win+0` (or
/// `Win+Shift+1..9` / `Win+Shift+0`) shortcut should be intercepted by the
/// dock, matching the native taskbar layout (1-9 = slots 1-9, 0 = slot 10).
/// Active only while OpenTaskbar replaces the Windows taskbar so native
/// Explorer keeps handling the shortcuts when running alongside it.
#[must_use]
pub(crate) const fn win_slot_shortcut_index(
    replacement_enabled: bool,
    vk_code: u32,
    ctrl_down: i16,
    alt_down: bool,
) -> Option<usize> {
    if replacement_enabled && ctrl_down >= 0 && !alt_down && vk_code >= 0x31 && vk_code <= 0x39 {
        Some((vk_code - 0x31) as usize)
    } else if replacement_enabled && ctrl_down >= 0 && !alt_down && vk_code == 0x30 {
        Some(9)
    } else {
        None
    }
}

/// Whether `settings` needs [`win_key_hook`]: Win-key dock reveal, the Dynamic
/// Island volume OSD, the `Win+1..9` dock slot shortcuts, or the per-monitor
/// Show Desktop `Win+D` modes. The slot shortcuts stand in for the Windows
/// taskbar's own, so they are active only while the dock replaces it; alongside
/// the native taskbar Windows keeps handling them.
#[must_use]
pub(crate) fn keyboard_hook_required_for(settings: &DockSettings) -> bool {
    keyboard_hook_required(
        win_key_reveal_enabled(settings.reveal_dock_on_win_key, settings.auto_hide),
        replace_volume_osd_enabled(settings),
        crate::taskbar_consent::replacement_enabled(),
        settings.show_desktop_mode.intercepts_win_d(),
    )
}

/// Adds or removes `hwnd` from the docks with an active or armed item drag and
/// reports whether any dock still has one.
pub(crate) fn update_drag_active_docks(docks: &mut Vec<usize>, hwnd: usize, active: bool) -> bool {
    let present = docks.contains(&hwnd);
    if active && !present {
        docks.push(hwnd);
    } else if !active && present {
        docks.retain(|&dock| dock != hwnd);
    }
    !docks.is_empty()
}

/// Scopes the Escape hook ([`escape_cancel_hook`]) to dock drags: it is
/// installed when a dock item drag starts (or is armed by a press) and removed
/// as soon as no dock has one, instead of running a permanent global hook.
pub(crate) fn sync_escape_hook_for_drag(hwnd: usize, drag_active: bool) {
    let any_active = DRAG_ACTIVE_DOCKS
        .with(|docks| update_drag_active_docks(&mut docks.borrow_mut(), hwnd, drag_active));
    sync_escape_hook(any_active);
}

/// Forgets every tracked drag and removes the Escape hook (dock teardown).
pub(crate) fn clear_escape_hook_drags() {
    DRAG_ACTIVE_DOCKS.with(|docks| docks.borrow_mut().clear());
    // A rebuilt dock gets a fresh hook thread: never trust the old sync cache.
    ESCAPE_HOOK_SYNCED.with(|state| state.set(None));
    sync_escape_hook(false);
}

#[must_use]
pub(crate) fn win_key_reveal_debounce_allowed(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|prev| {
        now.saturating_duration_since(prev) >= Duration::from_millis(WIN_KEY_REVEAL_DEBOUNCE_MS)
    })
}

/// Spawns the on-demand GPUI Settings window focused on `widget_id`'s settings card
/// (`["--settings", "--settings-widget", canonical_id]`).
pub(crate) fn spawn_settings_for_widget(widget_id: &str) {
    let trimmed = widget_id.trim();
    let target = if trimmed.len() > 7
        && trimmed
            .get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("custom:"))
    {
        trimmed
    } else {
        registry::canonical_widget_id(trimmed)
    };
    // Zero-spawn shortcut: when Settings is already open, forward the widget deep link
    // directly over WM_COPYDATA instead of spawning a short-lived child process.
    if let Some(hwnd) = settings_ui::find_settings_window() {
        if let Some(link) = settings_ui::DeepLink::for_widget(target) {
            if settings_ui::forward_settings_deep_link(hwnd, &link) {
                return;
            }
        } else {
            settings_ui::window_chrome::focus_settings_hwnd(hwnd);
            return;
        }
    }
    let Ok(exe) = std::env::current_exe() else {
        opentaskbar_core::log::error("Cannot open widget settings: current_exe failed.");
        return;
    };
    match std::process::Command::new(exe)
        .args([settings_ui::SETTINGS_ARG, "--settings-widget", target])
        .spawn()
    {
        Ok(child) => {
            if let Ok(mut children) = settings_ui::SETTINGS_CHILDREN.lock() {
                children.retain_mut(|existing| matches!(existing.try_wait(), Ok(None)));
                children.push(child);
            }
        }
        Err(error) => {
            opentaskbar_core::log::error(format!("Cannot open widget settings: {error}"));
        }
    }
}

/// Spawns the app-group editor process (`--app-group-editor ...`).
///
/// Mirrors [`spawn_settings_for_widget`]: the editor is a separate short-lived
/// process that reads settings, applies the draft and broadcasts the dock
/// reload message before exiting. Failures are logged like the settings
/// spawner because the user can retry from the same menu.
pub(crate) fn spawn_app_group_editor(args: &opentaskbar_core::settings::AppGroupEditorArgs) {
    let Ok(exe) = std::env::current_exe() else {
        opentaskbar_core::log::error("Cannot open app group editor: current_exe failed.");
        return;
    };
    match std::process::Command::new(exe)
        .arg(opentaskbar_core::settings::APP_GROUP_EDITOR_ARG)
        .args(args.to_args())
        .spawn()
    {
        Ok(child) => {
            // The dock owns the foreground after the menu click; hand that
            // right to the editor so its window opens focused.
            // SAFETY: plain Win32 call with a process id; no pointers.
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(child.id());
            }
        }
        Err(error) => {
            opentaskbar_core::log::error(format!("Cannot open app group editor: {error}"));
        }
    }
}

/// Vertical room the dock occupies at the bottom of a work area, in physical
/// px: the distance from the dock window's top edge down to the work-area
/// bottom plus a small gap. `None` on every edge except the bottom one.
#[must_use]
pub(crate) fn group_editor_dock_reserve(
    dock_on_bottom: bool,
    dock_top_px: i32,
    work_area_bottom_px: i32,
    gap_px: i32,
) -> Option<i32> {
    dock_on_bottom.then(|| (work_area_bottom_px - dock_top_px + gap_px).max(0))
}

pub(crate) fn hotkey_signature(hwnd: usize, settings: &DockSettings) -> HotkeySignature {
    let launcher = settings.launcher_binding();
    let dock = settings.dock_binding();
    let extras = EXTRA_HOTKEYS
        .iter()
        .map(|&(id, key)| (id, settings.extra_hotkey_binding(key)))
        .collect();
    (hwnd, launcher, dock, extras)
}

fn log_hotkey_failure_once(id: i32, kind: &str, display: &str, error: u32) {
    let first_time =
        WARNED_HOTKEY_FAILURES.with(|set| set.borrow_mut().insert((id, display.to_owned())));
    if first_time {
        opentaskbar_core::log::warn(format!("RegisterHotKey {kind} ({display}) failed: {error}"));
    }
}

fn clear_hotkey_failure_warning(id: i32) {
    WARNED_HOTKEY_FAILURES.with(|set| set.borrow_mut().retain(|(k, _)| *k != id));
}

/// Releases every global hotkey id this process may have registered on `hwnd`.
pub fn unregister_global_hotkeys(hwnd: HWND) {
    for id in ALL_HOTKEY_IDS {
        // SAFETY: unregistering an id that is not registered is a harmless no-op.
        unsafe {
            UnregisterHotKey(hwnd, id);
        }
    }
    LAST_HOTKEY_SIGNATURE.with(|slot| {
        if slot
            .borrow()
            .as_ref()
            .is_some_and(|sig| sig.0 == hwnd as usize)
        {
            *slot.borrow_mut() = None;
        }
    });
}

/// Re-registers global hotkeys only when the target HWND or any configured hotkey
/// binding actually changed since the last registration.
pub fn register_global_hotkeys_if_changed(hwnd: HWND, settings: &DockSettings) {
    if HOTKEYS_SUSPENDED.get() {
        return;
    }
    let next = hotkey_signature(hwnd as usize, settings);
    let unchanged = LAST_HOTKEY_SIGNATURE.with(|slot| slot.borrow().as_ref() == Some(&next));
    if unchanged {
        return;
    }
    register_global_hotkeys(hwnd, settings);
}

/// Re-registers the launcher/dock hotkeys plus the optional island toggle, Smart OCR,
/// quick screenshot and clipboard hotkeys for the primary dock window. Bindings that
/// fail (another app owns the combination) log a warning at most once per binding.
pub fn register_global_hotkeys(hwnd: HWND, settings: &DockSettings) {
    if !crate::runtime_mode::hooks_enabled() {
        return;
    }
    let previous = HOTKEY_OWNER.replace(hwnd as usize);
    if previous != 0 && previous != hwnd as usize {
        unregister_global_hotkeys(previous as HWND);
    }
    unregister_global_hotkeys(hwnd);
    if HOTKEYS_SUSPENDED.get() {
        return;
    }
    let sig = hotkey_signature(hwnd as usize, settings);
    // A failed registration must not be cached as done, or the binding is
    // never retried after the conflicting application releases it.
    let mut registration_failed = false;
    unsafe {
        let launcher = settings.launcher_binding();
        let dock = settings.dock_binding();
        let no_repeat = opentaskbar_core::hotkey::MOD_NOREPEAT;
        if let Some(binding) = &launcher {
            if RegisterHotKey(
                hwnd,
                HOTKEY_LAUNCHER_ID,
                binding.modifiers | no_repeat,
                binding.virtual_key,
            ) == 0
            {
                log_hotkey_failure_once(
                    HOTKEY_LAUNCHER_ID,
                    "launcher",
                    &binding.display,
                    windows_sys::Win32::Foundation::GetLastError(),
                );
                registration_failed = true;
            } else {
                clear_hotkey_failure_warning(HOTKEY_LAUNCHER_ID);
            }
        }
        if let Some(binding) = &dock
            && launcher.as_ref() != Some(binding)
        {
            if RegisterHotKey(
                hwnd,
                HOTKEY_DOCK_ID,
                binding.modifiers | no_repeat,
                binding.virtual_key,
            ) == 0
            {
                log_hotkey_failure_once(
                    HOTKEY_DOCK_ID,
                    "dock",
                    &binding.display,
                    windows_sys::Win32::Foundation::GetLastError(),
                );
                registration_failed = true;
            } else {
                clear_hotkey_failure_warning(HOTKEY_DOCK_ID);
            }
        }

        let mut taken: Vec<opentaskbar_core::hotkey::HotkeyBinding> =
            launcher.into_iter().chain(dock).collect();
        for (id, key) in EXTRA_HOTKEYS {
            let Some(binding) = settings.extra_hotkey_binding(key) else {
                continue;
            };
            if taken.contains(&binding) {
                opentaskbar_core::log::warn(format!(
                    "Hotkey {key} ({}) conflicts with another OpenTaskbar hotkey; skipped",
                    binding.display
                ));
                continue;
            }
            if RegisterHotKey(hwnd, id, binding.modifiers | no_repeat, binding.virtual_key) == 0 {
                log_hotkey_failure_once(
                    id,
                    key,
                    &binding.display,
                    windows_sys::Win32::Foundation::GetLastError(),
                );
                registration_failed = true;
            } else {
                clear_hotkey_failure_warning(id);
                taken.push(binding);
            }
        }
    }
    LAST_HOTKEY_SIGNATURE.with(|slot| {
        *slot.borrow_mut() = (!registration_failed).then_some(sig);
    });
}

/// Localized string with an English fallback while a catalog lacks the key.
/// Caption of an alerting window (bounded; empty when it has none).
pub fn window_title_text(hwnd: isize) -> String {
    let mut buffer = [0u16; 256];
    // SAFETY: `buffer` is valid for `buffer.len()` UTF-16 units.
    let len = unsafe { GetWindowTextW(hwnd as HWND, buffer.as_mut_ptr(), buffer.len() as i32) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..(len as usize).min(buffer.len())])
}

/// Reconciles the background WinRT radio state monitor with the Quick Settings widget:
/// starts it only when `quicksettings` is enabled and stops it immediately otherwise.
pub fn sync_radio_state_monitor(settings: &DockSettings) {
    if settings.is_widget_enabled("quicksettings") {
        crate::platform::radio::install_state_monitor();
    } else {
        crate::platform::radio::stop_state_monitor();
    }
}

/// Enables the EVENT_SYSTEM_ALERT -> island forwarding queue only while island
/// notifications can show (the hook itself is shared with the dock badges).
pub fn sync_island_alert_forwarding(settings: &DockSettings) {
    let enabled = settings.dynamic_island_enable && settings.island_notifications_enabled();
    ISLAND_ALERTS_ENABLED.store(enabled, Ordering::Relaxed);
    if !enabled && let Ok(mut queue) = ISLAND_ALERTS.lock() {
        queue.clear();
    }
}

/// Win32 thread ID of the dock UI thread, used by `escape_cancel_hook` (which
/// runs on `DockHookThread`) to detect whether the foreground window belongs to
/// the dock UI thread.
static DOCK_UI_THREAD_ID: AtomicU32 = AtomicU32::new(0);
/// Win32 thread ID of the dedicated `DockHookThread` (`0` when stopped).
static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);
const WM_HOOK_SYNC_KEYBOARD: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_USER + 1;
const WM_HOOK_SYNC_ESCAPE: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_USER + 2;
const WM_HOOK_RESET_INPUT: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_USER + 3;

/// Drops the hook thread's per-key state after a secure-desktop transition.
/// Key-ups are lost across lock/unlock, so a buffered Win press or an owned
/// synthetic Win down must not survive into the next session. A normal
/// settings sync deliberately keeps this state (see [`reset_win_key_hook_state`]).
pub fn reset_input_state_after_session() {
    let tid = HOOK_THREAD_ID.load(Ordering::Acquire);
    if tid != 0 {
        // SAFETY: `tid` is the live `DockHookThread` message queue.
        unsafe {
            let _ = windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                tid,
                WM_HOOK_RESET_INPUT,
                0,
                0,
            );
        }
    }
}

/// Installs or removes the global `WH_KEYBOARD_LL` hook on the dedicated
/// [`DockHookThread`].
/// The hook serves three consumers: the Win-key dock reveal (gated per event by
/// `WIN_KEY_REVEAL_GATE`, so keystrokes are ignored while the setting is off),
/// the `Win+1..9` dock slot shortcuts, and the hardware volume keys routed to
/// the Dynamic Island volume OSD. Callers pass [`keyboard_hook_required_for`]
/// so the hook is installed only while at least one of these features is
/// enabled, and removed as soon as none is.
pub fn sync_keyboard_hook(enabled: bool) {
    let enabled = enabled && crate::runtime_mode::hooks_enabled();
    let tid = HOOK_THREAD_ID.load(Ordering::Acquire);
    if tid != 0 {
        // SAFETY: `tid` is the live `DockHookThread` message queue.
        unsafe {
            let _ = windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                tid,
                WM_HOOK_SYNC_KEYBOARD,
                usize::from(enabled),
                0,
            );
        }
    }
}

/// Installs or removes the dedicated `WH_KEYBOARD_LL` hook on [`DockHookThread`]
/// that routes Escape to the dock windows (`WM_APP_DOCK_ESCAPE`) while a dock
/// item drag is active (see [`sync_escape_hook_for_drag`]). A dock slot drag
/// keeps `WM_MOUSEACTIVATE` at `MA_NOACTIVATE`, so the dock never owns
/// `WM_KEYDOWN` while dragging and cannot rely on [`win_key_hook`] (installed
/// only for its optional features). Failure is non-fatal and logged: every
/// other Escape path keeps working.
pub fn sync_escape_hook(enabled: bool) {
    let tid = HOOK_THREAD_ID.load(Ordering::Acquire);
    if tid == 0 {
        return;
    }
    // Called after every dock message; only a real state change may reach the
    // hook thread, otherwise the repeat guard there is reset continuously.
    if ESCAPE_HOOK_SYNCED.with(std::cell::Cell::get) == Some(enabled) {
        return;
    }
    // SAFETY: `tid` is the live `DockHookThread` message queue.
    let posted = unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
            tid,
            WM_HOOK_SYNC_ESCAPE,
            usize::from(enabled),
            0,
        )
    } != 0;
    if posted {
        ESCAPE_HOOK_SYNCED.with(|state| state.set(Some(enabled)));
    }
}

thread_local! {
    /// Windows event time and local delivery time of the last Escape key-down.
    static LAST_ESCAPE_KEYDOWN: std::cell::Cell<Option<(u32, Instant)>> =
        const { std::cell::Cell::new(None) };
    /// When the dock last cancelled a gesture for Escape; bounds how long the
    /// release-swallow latch may re-arm itself.
    pub(crate) static LAST_ESCAPE_CANCEL_AT: std::cell::Cell<Option<Instant>> =
        const { std::cell::Cell::new(None) };
    /// Last Escape-hook state successfully posted to [`DockHookThread`], so
    /// per-message syncing does not flood its queue or reset its repeat guard.
    static ESCAPE_HOOK_SYNCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// True when a real Escape key-down continues one long-held repeat burst: its
/// previous key-down was recorded by the hook and is queued close enough to be
/// the same burst. A quick second tap after release is a fresh press and routes.
fn escape_repeat_suppressed(previous: Option<(u32, Instant)>, time: u32, now: Instant) -> bool {
    let Some((last_time, last_at)) = previous else {
        return false;
    };
    let queue_delay = now.saturating_duration_since(last_at).as_millis();
    time.wrapping_sub(last_time) <= ESCAPE_REPEAT_GAP_MS && queue_delay <= ESCAPE_LONG_HOLD_MS
}

/// Records each press, including repeats, and reports whether it continues the burst.
fn record_escape_keydown(time: u32, now: Instant) -> bool {
    let previous = LAST_ESCAPE_KEYDOWN.replace(Some((time, now)));
    escape_repeat_suppressed(previous, time, now)
}

fn record_escape_keyup(vk_code: u32, flags: u32) {
    // An injected Escape pair can dismiss a flyout while the user still holds Escape.
    if vk_code == u32::from(VK_ESCAPE) && !is_injected_key_event(flags) {
        LAST_ESCAPE_KEYDOWN.set(None);
    }
}

/// A low-level hook callback must return well inside Windows'
/// `LowLevelHooksTimeout`; a slower one delays every keystroke in the session.
const HOOK_CALLBACK_WARN: Duration = Duration::from_millis(200);

static HOOK_SLOW_WARNED: AtomicBool = AtomicBool::new(false);

/// One-shot diagnostic for hook callbacks. Returns a message only for the first
/// callback above the threshold, and does no formatting on the fast path; the
/// caller logs it, so a slow callback pays for one warning, never a flood.
fn slow_hook_warning(hook: &str, elapsed: Duration, warned: &AtomicBool) -> Option<String> {
    if elapsed < HOOK_CALLBACK_WARN || warned.swap(true, Ordering::Relaxed) {
        return None;
    }
    Some(format!(
        "{hook} hook callback took {} ms; a blocked low-level hook delays system-wide input.",
        elapsed.as_millis()
    ))
}

/// Drop guard timing one hook callback. Drop runs on every return path, so the
/// callbacks need no per-return bookkeeping and add only a clock read.
struct HookCallbackTimer {
    hook: &'static str,
    started: Instant,
}

impl HookCallbackTimer {
    fn new(hook: &'static str) -> Self {
        Self {
            hook,
            started: Instant::now(),
        }
    }
}

impl Drop for HookCallbackTimer {
    fn drop(&mut self) {
        if let Some(message) =
            slow_hook_warning(self.hook, self.started.elapsed(), &HOOK_SLOW_WARNED)
        {
            opentaskbar_core::log::warn(message);
        }
    }
}

/// Routes a real Escape key-down to every dock window. Never swallows the key:
/// the focused application and the dock's own `WM_KEYDOWN` path still see it.
/// `win_key_hook` may be installed on the same thread; whichever hook is later in
/// the chain forwards the burst and the other one skips it.
pub unsafe extern "system" fn escape_cancel_hook(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let latency = super::input_trace::hook_latency(super::input_trace::HookKind::Escape);
    let _slow = HookCallbackTimer::new("escape");
    let msg = wparam as u32;
    if code < 0
        || lparam == 0
        || !matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP)
    {
        return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
    }
    let info = unsafe { &*(lparam as *const KbdLlHookStruct) };
    latency.note_event_time(info.time);
    if matches!(msg, WM_KEYUP | WM_SYSKEYUP) {
        record_escape_keyup(info.vk_code, info.flags);
        return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
    }
    // SAFETY: modifier probing from a low-level hook only reads the key state.
    let win_down =
        unsafe { GetAsyncKeyState(VK_LWIN as i32) < 0 || GetAsyncKeyState(VK_RWIN as i32) < 0 };
    let ctrl_down = unsafe { GetAsyncKeyState(VK_CONTROL as i32) < 0 };
    if !keyboard_escape_should_route(
        true,
        is_injected_key_event(info.flags),
        info.vk_code,
        VK_ESCAPE as u32,
        win_down,
        ctrl_down,
    ) {
        return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
    }
    if record_escape_keydown(info.time, Instant::now()) {
        return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
    }
    let mut pid = 0u32;
    let foreground = unsafe { GetForegroundWindow() };
    let foreground_thread = unsafe { GetWindowThreadProcessId(foreground, &mut pid) };
    let dock_ui_thread = DOCK_UI_THREAD_ID.load(Ordering::Relaxed);
    // A foreground window created on the dock UI thread is one of our
    // dock/island/settings windows handling Escape itself.
    let own_window = !foreground.is_null()
        && dock_ui_thread != 0
        && keyboard_escape_owns_foreground(
            foreground_thread,
            dock_ui_thread,
            pid,
            std::process::id(),
        );
    if !own_window && let Ok(list) = ACTIVE_DOCK_HWNDS.try_lock() {
        for hwnd in list.iter() {
            if *hwnd != 0 {
                // SAFETY: `hwnd` is a live dock window; `PostMessageW` is thread-safe.
                unsafe {
                    let _ = PostMessageW(*hwnd as HWND, WM_APP_DOCK_ESCAPE, 0, 0);
                }
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

#[repr(C)]
pub struct KbdLlHookStruct {
    pub(crate) vk_code: u32,
    pub(crate) scan_code: u32,
    pub(crate) flags: u32,
    pub(crate) time: u32,
    pub(crate) extra_info: usize,
}

/// Whether an answering dock window sits on `target_monitor` (`0` matches every
/// dock, mirroring the snapshotted-monitor fallback in the wndproc handlers).
fn dock_owns_monitor(target_monitor: usize) -> bool {
    answering_dock_hwnds().into_iter().any(|hwnd| {
        target_monitor == 0
            || unsafe { MonitorFromWindow(hwnd as HWND, MONITOR_DEFAULTTONEAREST) as usize }
                == target_monitor
    })
}

/// Builds one synthetic Win key event. The Win keys are extended keys and
/// carry their scan code: without both flags the shell's keyboard handling can
/// drop the injected event and leave the modifier state unbalanced.
fn win_input(vk_code: u16, up: bool) -> INPUT {
    // SAFETY: maps a virtual-key value without accessing caller memory.
    let scan = unsafe { MapVirtualKeyW(u32::from(vk_code), MAPVK_VK_TO_VSC) } as u16;
    let extended = if matches!(vk_code, VK_LWIN | VK_RWIN) {
        KEYEVENTF_EXTENDEDKEY
    } else {
        0
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk_code,
                wScan: scan,
                dwFlags: extended | if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_win_inputs(inputs: &[INPUT]) -> usize {
    // SAFETY: `inputs` is a valid contiguous array of `INPUT` structs.
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        ) as usize
    }
}

fn replayed_win_bit(vk_code: u16) -> u8 {
    match vk_code {
        VK_LWIN => 1,
        VK_RWIN => 2,
        _ => 0,
    }
}

fn inject_win_key_down_with(
    vk_code: u16,
    system_down: impl Fn(u32) -> bool,
    send_down: impl FnOnce(u16) -> bool,
) -> bool {
    let bit = replayed_win_bit(vk_code);
    if bit == 0 {
        return false;
    }
    if REPLAYED_WIN_DOWN.with(|held| held.get() & bit != 0) {
        // Never send a duplicate DOWN while the earlier injected press is still
        // active in the OS. If the OS already released it (e.g. lock screen,
        // UAC secure desktop, or UIPI blocking an earlier release), drop the
        // stale ownership bit so the next Win shortcut works on the first press.
        if system_down(u32::from(vk_code)) {
            return false;
        }
        REPLAYED_WIN_DOWN.with(|held| held.set(held.get() & !bit));
    }
    if send_down(vk_code) {
        REPLAYED_WIN_DOWN.with(|held| held.set(held.get() | bit));
        true
    } else {
        opentaskbar_core::log::warn(format!(
            "Could not replay swallowed Win DOWN (vk=0x{vk_code:02X})."
        ));
        false
    }
}

fn inject_win_key_down(vk_code: u16) {
    let _ = inject_win_key_down_with(vk_code, win_side_down, |vk| {
        send_win_inputs(&[win_input(vk, false)]) == 1
    });
}

/// Finish only the synthetic Win DOWN actually injected by this hook.
fn release_replayed_win_down(vk_code: u16) {
    let bit = replayed_win_bit(vk_code);
    if bit == 0 || !REPLAYED_WIN_DOWN.with(|held| held.get() & bit != 0) {
        return;
    }
    if send_win_inputs(&[win_input(vk_code, true)]) == 1 {
        REPLAYED_WIN_DOWN.with(|held| held.set(held.get() & !bit));
    } else {
        opentaskbar_core::log::warn(format!(
            "Could not release owned replayed Win DOWN (vk=0x{vk_code:02X})."
        ));
    }
}

/// A hook setting change or shutdown must drain both independently owned
/// synthetic Win presses, without releasing physical modifier keys.
fn drain_replayed_win_down() {
    release_replayed_win_down(VK_LWIN);
    release_replayed_win_down(VK_RWIN);
}

/// The system's own view of one Win key. Inside the hook this is the state
/// before the current event.
fn win_side_down(vk_code: u32) -> bool {
    // SAFETY: `GetAsyncKeyState` only reads the state of a virtual key.
    unsafe { GetAsyncKeyState(vk_code as i32) < 0 }
}

/// Reads the buffered Win press for a physical keydown and forgets it first when
/// its keyup was lost ([`layout::win_press_lost`]). The system released the
/// replayed down with the keyup it saw, so the replay is not owed any more;
/// keeping it recorded would block the replay of the next chord.
fn buffered_win_press(time: u32, system_down: impl Fn(u32) -> bool) -> Option<BufferedWinKey> {
    let buffered = BUFFERED_WIN_KEY.with(std::cell::Cell::get)?;
    if !layout::win_press_lost(buffered, system_down(buffered.vk_code), time) {
        return Some(buffered);
    }
    BUFFERED_WIN_KEY.with(|slot| slot.set(None));
    if buffered.combo_seen {
        let bit = replayed_win_bit(buffered.vk_code as u16);
        REPLAYED_WIN_DOWN.with(|held| held.set(held.get() & !bit));
        WIN_COMBO_CONSUMED.with(|flag| flag.set(false));
    }
    None
}

/// Clears the per-key state owned by `win_key_hook`. Only an actual hook
/// install or removal may do this: resetting on every settings sync would drop
/// a swallowed Win press mid-chord, lose the Win+D/digit latch while the key is
/// still held, clear the Show Desktop latch while `D` is held (letting the next
/// auto-repeat dispatch a second toggle), or clear the consumed flag before the
/// Win key-up and open the Start menu.
fn reset_win_key_hook_state() {
    drain_replayed_win_down();
    WIN_KEY_ALONE.with(|flag| flag.set(false));
    WIN_COMBO_CONSUMED.with(|flag| flag.set(false));
    WIN_SLOT_KEY_LATCH.with(|latch| latch.set(0));
    WIN_KEY_DOWN_MONITOR.with(|monitor| monitor.set(0));
    LAST_WIN_TOGGLE_POST.with(|slot| slot.set(None));
    SHOW_DESKTOP_KEY_LATCH.with(|latch| latch.set(false));
    SHOW_DESKTOP_KEY_SEEN.with(|seen| seen.set(false));
    // A buffered press whose keyup will now pass unanswered must not leak into
    // the next press after the hook is reinstalled.
    BUFFERED_WIN_KEY.with(|slot| slot.set(None));
}

/// Injects a complete Win tap in one `SendInput` batch, so the down and up stay
/// adjacent in the input stream and the down can never be split from its up.
fn inject_win_tap(vk_code: u16) {
    let inputs = [win_input(vk_code, false), win_input(vk_code, true)];
    let sent = send_win_inputs(&inputs);
    if sent != inputs.len() {
        opentaskbar_core::log::warn(format!(
            "Win-key tap SendInput sent {sent} of {} events (vk=0x{vk_code:02X}).",
            inputs.len()
        ));
        if sent == 1 {
            // Only our synthetic DOWN was delivered. The physical UP was
            // swallowed by the hook, so attempt to balance that owned DOWN
            // before leaving the callback. Never release a physical key.
            let released = send_win_inputs(&[win_input(vk_code, true)]);
            if released != 1 {
                REPLAYED_WIN_DOWN.with(|held| held.set(held.get() | replayed_win_bit(vk_code)));
                opentaskbar_core::log::warn(format!(
                    "Could not balance partially injected Win tap (vk=0x{vk_code:02X})."
                ));
            }
        }
    }
}

/// Owns the release of a swallowed Win chord. The consumed latch stops the
/// Win key-up from re-arming the alone-tap path, and the harmless unassigned
/// mask key tells Windows the Win press had company, so releasing Win cannot
/// open the Start menu. The mask events are injected and therefore ignored by
/// this hook.
fn mask_consumed_win_combo() {
    WIN_COMBO_CONSUMED.with(|flag| flag.set(true));
    // SAFETY: `VK_WIN_COMBO_MASK` is an unassigned VK; injected events are
    // ignored by this hook.
    unsafe {
        keybd_event(VK_WIN_COMBO_MASK, 0, 0, 0);
        keybd_event(VK_WIN_COMBO_MASK, 0, KEYEVENTF_KEYUP_FLAG, 0);
    }
}

const SHOW_DESKTOP_KEY: u32 = b'D' as u32;

/// A software-generated release cannot end a physical shortcut press.
fn release_win_shortcut(vk_code: u32, injected: bool) {
    if injected {
        return;
    }
    if vk_code == SHOW_DESKTOP_KEY {
        SHOW_DESKTOP_KEY_LATCH.set(false);
        SHOW_DESKTOP_KEY_SEEN.set(false);
    } else {
        WIN_SLOT_KEY_LATCH
            .with(|latch| latch.set(latch.get() & !layout::win_slot_latch_bit(vk_code)));
    }
}

/// Detects standalone Windows-key taps (debounced), `Win+1..9` dock slot shortcuts,
/// and hardware volume keys (when Dynamic Island replaces Windows's volume OSD).
pub unsafe extern "system" fn win_key_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let latency = super::input_trace::hook_latency(super::input_trace::HookKind::Keyboard);
    let _slow = HookCallbackTimer::new("keyboard");
    let msg = wparam as u32;
    if code >= 0
        && lparam != 0
        && matches!(msg, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP)
    {
        let info = unsafe { &*(lparam as *const KbdLlHookStruct) };
        latency.note_event_time(info.time);
        let injected = is_injected_key_event(info.flags);
        let is_key_down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
        if !is_key_down {
            release_win_shortcut(info.vk_code, injected);
        }

        // Read the previous tap state, then clear it unconditionally BEFORE the
        // injected/modifier/gate checks: a rejected key must never leave a
        // stale "Win alone" flag behind (including while the gate is off).
        let was_alone = WIN_KEY_ALONE.with(std::cell::Cell::get);
        WIN_KEY_ALONE.with(|flag| flag.set(false));

        // SAFETY: GetAsyncKeyState takes a virtual-key code and is safe to call
        // from a low-level hook; the high bit marks a held modifier.
        let ctrl_down = unsafe { GetAsyncKeyState(VK_CONTROL as i32) };
        let shift_down = unsafe { GetAsyncKeyState(VK_SHIFT as i32) };
        let win_down =
            unsafe { GetAsyncKeyState(VK_LWIN as i32) < 0 || GetAsyncKeyState(VK_RWIN as i32) < 0 };
        let alt_down = (info.flags & LLKHF_ALTDOWN_FLAG) != 0;

        // Buffered-key pattern ([`layout::win_tap_decide`]): when an alone
        // Win tap will be answered by the dock toggle, swallow the keydown
        // too. Swallowing only the keyup (the previous behavior) left every
        // other consumer believing Win was still held, so all following keys
        // registered as Win chords. A buffered press is replayed as a
        // synthetic Win down when a chord follows, and its keyup passes to
        // pair with that replay.
        let mut buffered_state = if is_key_down && !injected {
            buffered_win_press(info.time, win_side_down)
        } else {
            BUFFERED_WIN_KEY.with(std::cell::Cell::get)
        };
        let buffered_at_entry = buffered_state;
        let is_win = info.vk_code == VK_LWIN as u32 || info.vk_code == VK_RWIN as u32;
        if is_win && is_key_down && !injected {
            // Auto-repeat of an already-buffered press: swallow without
            // repeating the canvas pre-position below.
            if buffered_state.is_some_and(|b| b.vk_code == info.vk_code) {
                let _ = win_tap_decide(
                    &mut buffered_state,
                    WinTapEvent {
                        vk_code: info.vk_code,
                        is_win: true,
                        is_key_down: true,
                        injected,
                        time: info.time,
                        context: WinTapContext {
                            swallow_eligible: false,
                            debounce_allowed: false,
                            monitor: 0,
                            system_down: false,
                        },
                    },
                );
                BUFFERED_WIN_KEY.with(|slot| slot.set(buffered_state));
                return 1;
            }
            // A real keyboard gesture must not inherit a previous mouse press.
            // Keep injected Win-key fallback events attributed to the dock.
            crate::platform::start_menu_state::clear_pressed_origin();
            // Pre-position the still-cloaked Start canvas NOW, at keydown:
            // Windows opens Start at keyup, and the UNCLOAKED callback alone
            // left the centered panel visible for a few frames first (the
            // dock Start button never flashed because its press path moves
            // the cloaked canvas before sending the open). This mirrors that
            // press path for the keyboard. Harmless when a combo follows:
            // the canvas only sits cloaked at its anchored spot, exactly as
            // after any open, and independent of the reveal gate below.
            // `apply_cached_start_canvas` honors the flyout master switch
            // and no-ops without a validated cached canvas.
            let replacement_enabled = crate::taskbar_consent::replacement_enabled();
            let mut monitor = 0usize;
            if replacement_enabled {
                monitor = foreground_monitor_or_cursor_fallback();
                let (left, top, right, bottom) = monitors::start_button_anchor_for_monitor(monitor);
                // The hook runs under LowLevelHooksTimeout: no per-key logging.
                // A valid cached canvas that cannot be moved is the only
                // actionable failure, and it is rare enough to log.
                if monitors::anchor_is_valid((left, top, right, bottom))
                    && !opentaskbar_shell::flyout_reposition::apply_cached_start_canvas(
                        opentaskbar_shell::flyout_reposition::Anchor {
                            left,
                            top,
                            right,
                            bottom,
                        },
                    )
                {
                    opentaskbar_core::log::warn(format!(
                        "WinKeyPreposition could not move the cached Start canvas (monitor={monitor:#x})"
                    ));
                }
            }
            // Same conditions under which the alone-tap keyup used to be
            // swallowed for the dock toggle (replacement + flyout + a dock
            // owning the snapshotted monitor), plus the reveal gate and
            // no-held-modifier requirements the toggle always had.
            let swallow_eligible = replacement_enabled
                && opentaskbar_shell::flyout_reposition::is_enabled()
                && WIN_KEY_REVEAL_GATE.load(Ordering::Relaxed)
                && !win_key_modifier_pressed(info.flags, ctrl_down, shift_down)
                && dock_owns_monitor(monitor);
            let action = win_tap_decide(
                &mut buffered_state,
                WinTapEvent {
                    vk_code: info.vk_code,
                    is_win: true,
                    is_key_down: true,
                    injected,
                    time: info.time,
                    context: WinTapContext {
                        swallow_eligible,
                        debounce_allowed: false,
                        monitor,
                        system_down: false,
                    },
                },
            );
            BUFFERED_WIN_KEY.with(|slot| slot.set(buffered_state));
            match action {
                WinTapAction::SwallowDown => return 1,
                WinTapAction::InjectWinDown => {
                    // Opposite Win side pressed while buffered: a chord.
                    if let Some(buffered) = buffered_state {
                        inject_win_key_down(buffered.vk_code as u16);
                    }
                }
                _ => {}
            }
        }
        if is_win
            && !is_key_down
            && !injected
            && let Some(buffered) = buffered_state
            && buffered.vk_code == info.vk_code
        {
            let now = Instant::now();
            let debounce_allowed = !buffered.combo_seen
                && LAST_WIN_TOGGLE_POST.with(|slot| {
                    slot.get().is_none_or(|previous| {
                        now.saturating_duration_since(previous)
                            >= crate::dock::monitors::START_TOGGLE_DEBOUNCE
                    })
                });
            let action = win_tap_decide(
                &mut buffered_state,
                WinTapEvent {
                    vk_code: info.vk_code,
                    is_win: true,
                    is_key_down: false,
                    injected,
                    time: info.time,
                    context: WinTapContext {
                        swallow_eligible: false,
                        debounce_allowed,
                        monitor: 0,
                        system_down: win_side_down(info.vk_code),
                    },
                },
            );
            BUFFERED_WIN_KEY.with(|slot| slot.set(buffered_state));
            match action {
                WinTapAction::SwallowUpToggle => {
                    // The original physical DOWN was swallowed. If the
                    // owning dock cannot accept the toggle, replay a complete
                    // native tap rather than silently swallowing the gesture.
                    let mut posted = false;
                    for hwnd in answering_dock_hwnds() {
                        if buffered.monitor == 0
                            || unsafe {
                                MonitorFromWindow(hwnd as HWND, MONITOR_DEFAULTTONEAREST) as usize
                            } == buffered.monitor
                        {
                            unsafe {
                                let _ = PostMessageW(
                                    hwnd as HWND,
                                    WM_APP_WINKEY_REVEAL,
                                    buffered.monitor,
                                    0,
                                );
                                if PostMessageW(
                                    hwnd as HWND,
                                    WM_APP_WINKEY_START_TOGGLE,
                                    buffered.monitor,
                                    0,
                                ) != 0
                                {
                                    posted = true;
                                }
                            }
                        }
                    }
                    if posted {
                        LAST_WIN_REVEAL_POST.with(|slot| slot.set(Some(now)));
                        LAST_WIN_TOGGLE_POST.with(|slot| slot.set(Some(now)));
                    } else {
                        inject_win_tap(buffered.vk_code as u16);
                        opentaskbar_core::log::warn(
                            "Win-key toggle could not be queued; replayed native tap.",
                        );
                    }
                    WIN_COMBO_CONSUMED.with(|flag| flag.set(false));
                    return 1;
                }
                WinTapAction::PassUpAfterInject => {
                    // A swallowed physical DOWN cannot be completed by
                    // forwarding a physical UP after a queued synthetic DOWN.
                    // Close the synthetic pair ourselves and consume this UP.
                    release_replayed_win_down(buffered.vk_code as u16);
                    WIN_COMBO_CONSUMED.with(|flag| flag.set(false));
                    return 1;
                }
                WinTapAction::InjectWinDownAndPassUp => {
                    // The buffered keydown was swallowed. Replaying only the
                    // down while passing the physical up would queue the down
                    // *after* the up (SendInput never intersperses pending
                    // input) and strand Win logically down. Replay a complete
                    // tap instead and own the physical up.
                    opentaskbar_core::log::debug(
                        "Win tap debounce rejected; replaying a complete synthetic tap.",
                    );
                    inject_win_tap(buffered.vk_code as u16);
                    WIN_COMBO_CONSUMED.with(|flag| flag.set(false));
                    return 1;
                }
                _ => {}
            }
        }
        if !is_win && is_key_down && !injected && buffered_state.is_some() {
            // First chord key while buffered: replay the Win down before the
            // volume/slot handling below sees this event.
            let action = win_tap_decide(
                &mut buffered_state,
                WinTapEvent {
                    vk_code: info.vk_code,
                    is_win: false,
                    is_key_down: true,
                    injected,
                    time: info.time,
                    context: WinTapContext {
                        swallow_eligible: false,
                        debounce_allowed: false,
                        monitor: 0,
                        system_down: false,
                    },
                },
            );
            BUFFERED_WIN_KEY.with(|slot| slot.set(buffered_state));
            if action == WinTapAction::InjectWinDown
                && let Some(buffered) = buffered_state
            {
                inject_win_key_down(buffered.vk_code as u16);
            }
        }

        // Win+D per-monitor Show Desktop. The native mode, injected events and
        // chords with another modifier all pass through, so Windows keeps its
        // global Show Desktop. One press is latched until the D key-up so
        // auto-repeat toggles exactly once.
        let phase = if !is_key_down {
            ShowDesktopKeyPhase::Up
        } else if SHOW_DESKTOP_KEY_LATCH.with(std::cell::Cell::get) {
            ShowDesktopKeyPhase::Repeat
        } else {
            ShowDesktopKeyPhase::Down
        };
        let action = show_desktop_shortcut_decide(ShowDesktopShortcutEvent {
            mode: show_desktop_intercept_mode(),
            vk: info.vk_code,
            d_vk: SHOW_DESKTOP_KEY,
            phase,
            injected,
            win_held: win_down || buffered_at_entry.is_some(),
            modifier: win_key_modifier_pressed(info.flags, ctrl_down, shift_down),
        });
        match action {
            ShowDesktopShortcutAction::SwallowRepeat => return 1,
            ShowDesktopShortcutAction::Dispatch => {
                let dispatched = show_desktop_shortcut_target(
                    show_desktop_intercept_mode(),
                    cursor_monitor_handle(),
                    active_window_monitor_handle(),
                )
                .is_some_and(post_show_desktop_shortcut);
                if dispatched {
                    SHOW_DESKTOP_KEY_LATCH.with(|latch| latch.set(true));
                    mask_consumed_win_combo();
                    return 1;
                }
                // The event is not swallowed: Windows still performs its
                // native Show Desktop. Log once per press, not per repeat.
                if !SHOW_DESKTOP_KEY_SEEN.with(|seen| seen.replace(true)) {
                    opentaskbar_core::log::warn(
                        "Win+D interception could not reach a dock; keeping native Show Desktop.",
                    );
                }
            }
            ShowDesktopShortcutAction::Pass => {}
        }

        // Volume keys -> Dynamic Island Volume HUD (suppresses Windows OSD). Injected keys are
        // included: keyboard volume knobs are often driven by vendor software that injects
        // them, and OpenTaskbar itself never injects volume keys, so this cannot loop.
        // Trade-off: a tool that changes the endpoint through Core Audio *and* injects the
        // key as a notification gets one extra step from us. Skipping injected keys instead
        // would drop the HUD for vendor knobs, which is the delay this hook exists to fix.
        if is_key_down
            && REPLACE_VOLUME_OSD.load(Ordering::Relaxed)
            && dispatch_volume_key(info.vk_code, |action| {
                answering_dock_hwnds().first().is_some_and(|&primary| {
                    // SAFETY: the dock publishes its HWND. A closed window or a full
                    // message queue makes the post fail, leaving the key to Windows.
                    unsafe { PostMessageW(primary as HWND, WM_APP_VOLUME_KEY, action, 0) != 0 }
                })
            })
        {
            return 1;
        }

        let replacement = crate::taskbar_consent::replacement_enabled();
        let shortcut = if replacement
            && TRAY_KEYBOARD_ENABLED.load(Ordering::Relaxed)
            && info.vk_code == layout::WIN_TRAY_FOCUS_KEY
            && ctrl_down >= 0
            && shift_down >= 0
            && !alt_down
        {
            Some(WIN_TRAY_FOCUS)
        } else {
            win_slot_shortcut_index(replacement, info.vk_code, ctrl_down, alt_down)
        };
        // `Win+1..9` (and `Win+Shift+1..9` for new instance): intercept and dispatch
        // to the primary dock's corresponding slot only while OpenTaskbar replaces
        // the native Windows taskbar; alongside it Explorer keeps handling them.
        // A buffered (swallowed) Win press is physically held even when the
        // async state has not caught up with the synthetic replay yet.
        if is_key_down
            && !injected
            && (win_down || buffered_at_entry.is_some())
            && let Some(slot_idx) = shortcut
        {
            let latch_bit = layout::win_slot_latch_bit(info.vk_code);
            if WIN_SLOT_KEY_LATCH
                .with(|latch| layout::win_slot_is_repeat(latch.get(), info.vk_code))
            {
                // Auto-repeat of a press this hook already dispatched: swallow
                // it so one held chord never launches or toggles twice.
                return 1;
            }
            let shift_held = isize::from(shift_down < 0);
            let primary = answering_dock_hwnds().first().copied().unwrap_or(0);
            if primary != 0
                && unsafe {
                    PostMessageW(primary as HWND, WM_APP_WIN_SLOT, slot_idx, shift_held) != 0
                }
            {
                WIN_SLOT_KEY_LATCH.with(|latch| latch.set(latch.get() | latch_bit));
                mask_consumed_win_combo();
                return 1;
            }
        }

        if !is_key_down && is_win && WIN_COMBO_CONSUMED.with(|flag| flag.replace(false)) {
            return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
        }

        if buffered_at_entry.is_some() {
            // A buffered press already had its event passed or consumed
            // above; never let the alone-tap reveal tracking see it, or a
            // chord could re-arm `WIN_KEY_ALONE` and double-post the toggle.
            return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
        }

        let modifier = win_key_modifier_pressed(info.flags, ctrl_down, shift_down);
        let gate = WIN_KEY_REVEAL_GATE.load(Ordering::Relaxed);
        if !win_key_reveal_allowed(gate, injected, modifier) {
            return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
        }
        // Alt is covered by LLKHF_ALTDOWN in `info.flags`.
        match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if is_win {
                    WIN_COMBO_CONSUMED.with(|flag| flag.set(false));
                    // Snapshot the active monitor *before* Windows routes the
                    // Win key and shifts foreground focus to Start/Shell.
                    WIN_KEY_DOWN_MONITOR
                        .with(|slot| slot.set(foreground_monitor_or_cursor_fallback()));
                } else {
                    WIN_KEY_DOWN_MONITOR.with(|slot| slot.set(0));
                }
                WIN_KEY_ALONE.with(|flag| flag.set(is_win));
            }
            _ => {
                if is_win && was_alone {
                    let target_monitor = WIN_KEY_DOWN_MONITOR.with(|slot| slot.replace(0));
                    let now = Instant::now();
                    let allowed = LAST_WIN_REVEAL_POST.with(|slot| {
                        if win_key_reveal_debounce_allowed(slot.get(), now) {
                            slot.set(Some(now));
                            true
                        } else {
                            false
                        }
                    });
                    if allowed && let Ok(list) = ACTIVE_DOCK_HWNDS.try_lock() {
                        for hwnd in list.iter() {
                            if *hwnd != 0 {
                                unsafe {
                                    let _ = PostMessageW(
                                        *hwnd as HWND,
                                        WM_APP_WINKEY_REVEAL,
                                        target_monitor,
                                        0,
                                    );
                                }
                            }
                        }
                        // No Start toggle here: alone taps that meet the
                        // toggle conditions were buffered at keydown and
                        // already answered (reveal + toggle, both swallowed)
                        // in the buffered branch above. This branch is the
                        // plain passthrough: the keyup reaches Windows and
                        // opens Start natively.
                    }
                }
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

pub type WinEventProc = unsafe extern "system" fn(HANDLE, u32, HWND, i32, i32, u32, u32);

pub static NOTIFICATION_ALERTS: Mutex<Vec<(String, usize)>> = Mutex::new(Vec::new());
pub static NOTIFICATION_COUNTS: Mutex<Vec<(String, u32)>> = Mutex::new(Vec::new());
/// `(executable path, alerting window)` for the Dynamic Island notification pills; filled
/// only while `ISLAND_ALERTS_ENABLED` and bounded by `MAX_ISLAND_ALERTS`.
pub static ISLAND_ALERTS: Mutex<Vec<(String, isize)>> = Mutex::new(Vec::new());
pub static ISLAND_ALERTS_ENABLED: AtomicBool = AtomicBool::new(false);
pub const MAX_ISLAND_ALERTS: usize = 16;
/// Hard caps for the hook-thread notification queues: the oldest entry is
/// dropped when a queue is full.
const MAX_NOTIFICATION_COUNTS: usize = 256;
const MAX_NOTIFICATION_ALERTS: usize = 64;

/// Tracks how many oldest entries were evicted across the hook-thread
/// notification queues so overflow stays observable without spamming logs.
static NOTIFICATION_QUEUE_DROPS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

fn record_notification_queue_drop(queue_name: &str) {
    let total = NOTIFICATION_QUEUE_DROPS.fetch_add(1, Ordering::Relaxed) + 1;
    if total == 1 || total.is_power_of_two() {
        opentaskbar_core::log::warn(format!(
            "Notification queue {queue_name} reached its cap; evicted oldest entry (total drops: {total})."
        ));
    }
}

/// Adds one badge count for `path`, matching an existing entry regardless of
/// case and capping the number of distinct executables.
fn push_notification_count(counts: &mut Vec<(String, u32)>, path: &str) {
    if let Some(entry) = counts
        .iter_mut()
        .find(|(exe, _)| exe.eq_ignore_ascii_case(path))
    {
        entry.1 = layout::notification_badge_count(entry.1, 1);
    } else {
        if counts.len() >= MAX_NOTIFICATION_COUNTS {
            counts.remove(0);
            record_notification_queue_drop("counts");
        }
        counts.push((path.to_owned(), 1));
    }
}

/// Appends an alert, dropping the oldest entry once the queue reached `cap`.
fn push_alert<T>(queue: &mut Vec<(String, T)>, cap: usize, path: &str, value: T) {
    if queue.len() >= cap {
        queue.remove(0);
        let name = if cap == MAX_ISLAND_ALERTS {
            "island_alerts"
        } else {
            "alerts"
        };
        record_notification_queue_drop(name);
    }
    queue.push((path.to_owned(), value));
}

/// Resolves the executable behind an alert window once, on the hook thread.
pub fn exe_path_from_hwnd(hwnd: HWND) -> String {
    let mut pid = 0u32;
    unsafe {
        if hwnd.is_null() || GetWindowThreadProcessId(hwnd, &mut pid) == 0 || pid == 0 {
            return String::new();
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 || len == 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..len as usize])
        }
    }
}

#[cfg(test)]
mod notification_queue_tests {
    use super::{
        MAX_ISLAND_ALERTS, MAX_NOTIFICATION_ALERTS, MAX_NOTIFICATION_COUNTS, push_alert,
        push_notification_count,
    };

    #[test]
    fn notification_alert_queues_stay_within_their_hard_caps() {
        let mut alerts: Vec<(String, usize)> = Vec::new();
        for index in 0..=MAX_NOTIFICATION_ALERTS + 10 {
            push_alert(
                &mut alerts,
                MAX_NOTIFICATION_ALERTS,
                &format!("app-{index}.exe"),
                index,
            );
        }
        assert_eq!(alerts.len(), MAX_NOTIFICATION_ALERTS);
        assert!(
            alerts.iter().all(|(_, hwnd)| *hwnd > 10),
            "the oldest alerts are evicted first"
        );
        assert_eq!(
            alerts.last().map(|(_, hwnd)| *hwnd),
            Some(MAX_NOTIFICATION_ALERTS + 10)
        );

        let mut island: Vec<(String, isize)> = Vec::new();
        for index in 0..=MAX_ISLAND_ALERTS + 4 {
            push_alert(
                &mut island,
                MAX_ISLAND_ALERTS,
                &format!("island-{index}.exe"),
                index as isize,
            );
        }
        assert_eq!(island.len(), MAX_ISLAND_ALERTS);
        assert_eq!(island.first().map(|(_, hwnd)| *hwnd), Some(5));
    }

    #[test]
    fn notification_counts_merge_per_executable_and_cap_distinct_entries() {
        let mut counts: Vec<(String, u32)> = Vec::new();
        push_notification_count(&mut counts, "C:\\Apps\\Mail.exe");
        push_notification_count(&mut counts, "c:\\apps\\mail.exe");
        assert_eq!(counts, vec![("C:\\Apps\\Mail.exe".to_owned(), 2)]);

        for index in 1..=MAX_NOTIFICATION_COUNTS + 8 {
            push_notification_count(&mut counts, &format!("app-{index}.exe"));
        }
        assert_eq!(counts.len(), MAX_NOTIFICATION_COUNTS);
        assert!(
            counts.iter().all(|(exe, _)| exe != "C:\\Apps\\Mail.exe"),
            "the oldest distinct executable is evicted"
        );
        let newest = format!("app-{}.exe", MAX_NOTIFICATION_COUNTS + 8);
        assert_eq!(
            counts.last().map(|(exe, _)| exe.as_str()),
            Some(newest.as_str())
        );
    }
}

pub unsafe extern "system" fn notification_alert_hook(
    _hook: HANDLE,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _id_event_thread: u32,
    _time_ms: u32,
) {
    if id_object != OBJID_WINDOW || hwnd.is_null() {
        return;
    }
    if unsafe { GetForegroundWindow() } == hwnd {
        return;
    }
    let path = exe_path_from_hwnd(hwnd);
    if path.is_empty() {
        return;
    }
    if let Ok(mut counts) = NOTIFICATION_COUNTS.lock() {
        push_notification_count(&mut counts, &path);
    }
    if ISLAND_ALERTS_ENABLED.load(Ordering::Relaxed)
        && let Ok(mut queue) = ISLAND_ALERTS.lock()
    {
        push_alert(&mut queue, MAX_ISLAND_ALERTS, &path, hwnd as isize);
    }
    if let Ok(mut queue) = NOTIFICATION_ALERTS.lock() {
        push_alert(&mut queue, MAX_NOTIFICATION_ALERTS, &path, hwnd as usize);
    }
    DOCK_HWNDS.with(|list| {
        for dock in list.borrow().iter() {
            unsafe {
                let _ = PostMessageW(*dock as HWND, WM_APP_NOTIFICATION_BADGE, 0, 0);
            }
        }
    });
}

/// Asks every dock to repaint its badges after an app overlay changed. Runs on the overlay
/// tap thread, so it reads the process-wide dock list and only posts.
fn post_overlay_icons_changed() {
    let hwnds = {
        let guard = ACTIVE_DOCK_HWNDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        collect_live_dock_hwnds(&guard)
    };
    for hwnd in hwnds {
        // SAFETY: posting to a dock window; a destroyed window only makes it fail.
        unsafe {
            let _ = PostMessageW(hwnd as HWND, WM_APP_OVERLAY_ICONS, 0, 0);
        }
    }
}

/// Tells every dock that a fullscreen app may have appeared or gone: the foreground
/// window changed (seen only by the main dock's shell hook) or a watched fullscreen
/// app resized its window. Each dock hides for a fullscreen app on its own monitor,
/// so each rechecks right away instead of on its next 1 s scan.
pub(crate) fn post_fullscreen_recheck() {
    let hwnds = {
        let guard = ACTIVE_DOCK_HWNDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        collect_live_dock_hwnds(&guard)
    };
    for hwnd in hwnds {
        // SAFETY: posting to a dock window; a destroyed window only makes it fail.
        unsafe {
            let _ = PostMessageW(hwnd as HWND, WM_APP_FULLSCREEN_RECHECK, 0, 0);
        }
    }
}

pub unsafe extern "system" fn external_minimize_hook(
    _hook: HANDLE,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _id_event_thread: u32,
    _time_ms: u32,
) {
    if id_object != OBJID_WINDOW || id_child != 0 || hwnd.is_null() {
        return;
    }
    // Fullscreen state also changes when a window is minimized or restored,
    // independently of whether Genie animations are enabled.
    post_fullscreen_recheck();
    let is_end = match event {
        EVENT_SYSTEM_MINIMIZESTART => {
            if !crate::dock::genie::is_genie_globally_enabled() {
                return;
            }
            0isize
        }
        EVENT_SYSTEM_MINIMIZEEND => 1isize,
        _ => return,
    };
    DOCK_HWNDS.with(|list| {
        if let Some(&dock_hwnd) = list.borrow().first()
            && dock_hwnd != 0
        {
            // SAFETY: posting a lightweight notification to the primary dock HWND.
            unsafe {
                let _ = PostMessageW(
                    dock_hwnd as HWND,
                    WM_APP_EXTERNAL_MINIMIZE,
                    hwnd as usize,
                    is_end,
                );
            }
        }
    });
}

pub fn install_minimize_watch_hook() -> HANDLE {
    // SAFETY: out-of-context WinEvent hook delivered on this UI thread; callback
    // only posts a private message to the primary dock HWND.
    unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_MINIMIZESTART,
            EVENT_SYSTEM_MINIMIZEEND,
            std::ptr::null_mut(),
            Some(external_minimize_hook),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    }
}

pub fn install_notification_alert_hook() -> HANDLE {
    unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_ALERT,
            EVENT_SYSTEM_ALERT,
            std::ptr::null_mut(),
            Some(notification_alert_hook),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    }
}

/// Routes `WM_MOUSEWHEEL` / `WM_MOUSEHWHEEL` to unfocused `WS_EX_NOACTIVATE` dock windows
/// when the pointer is directly over a dock pill, preventing wheel events from leaking to
/// background windows behind the dock.
pub unsafe extern "system" fn mouse_wheel_hook(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let latency = super::input_trace::hook_latency(super::input_trace::HookKind::MouseWheel);
    let _slow = HookCallbackTimer::new("mouse-wheel");
    let msg = wparam as u32;
    if code >= 0 && lparam != 0 {
        // SAFETY: WH_MOUSE_LL supplies an MSLLHOOKSTRUCT for this callback.
        let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        latency.note_event_time(info.time);
        if matches!(
            msg,
            windows_sys::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN
                | windows_sys::Win32::UI::WindowsAndMessaging::WM_LBUTTONUP
        ) {
            super::input_trace::hook_click(
                msg == windows_sys::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN,
                info.pt,
            );
        }
        super::drag_input::route_mouse(msg, info.pt);
    }
    if code >= 0 && (msg == WM_MOUSEWHEEL || msg == WM_MOUSEHWHEEL) && lparam != 0 {
        // Low-level hooks must not call WindowFromPoint (cross-thread / DPI
        // ambiguity). Post the raw coordinates + delta and let the UI thread
        // hit-test its own dock rects in the normal message pump.
        let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        let delta = ((info.mouseData >> 16) & 0xffff) as u16;
        let payload = ((delta as usize) << 1) | usize::from(msg == WM_MOUSEHWHEEL);
        let point = layout::pack_cursor_point(info.pt.x, info.pt.y);
        if let Ok(list) = ACTIVE_DOCK_HWNDS.try_lock() {
            for &hwnd in list.iter() {
                unsafe {
                    let _ =
                        PostMessageW(hwnd as HWND, WM_APP_WHEEL_ROUTE, payload, point as LPARAM);
                }
            }
        }
        if let Ok(list) = ACTIVE_ISLAND_WHEEL_HWNDS.try_lock() {
            for &hwnd in list.iter() {
                unsafe {
                    let _ = PostMessageW(
                        hwnd as HWND,
                        dynamic_island::WM_APP_ISLAND_WHEEL_ROUTE,
                        payload,
                        point as LPARAM,
                    );
                }
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

/// Private UI-thread reveal message posted by [`edge_reveal_hook`]. `WM_APP + 9`
/// is the window-picker's close message and `0x20/0x22` are taken by the island
/// and folder snapshots, so this uses the next free slot.
pub(crate) const WM_APP_EDGE_REVEAL: u32 = WM_APP + 0x21;

/// A hidden dock is `HTTRANSPARENT` (including the bottom edge strip), so it
/// never receives `WM_MOUSEMOVE` to reveal itself. This low-level hook watches
/// pointer motion, packs the screen point and posts it to every dock window;
/// the UI thread hit-tests the point against its own monitor/edge and reveals
/// only when the pointer is inside the trigger band. No cross-thread window
/// queries are made from the hook.
pub unsafe extern "system" fn edge_reveal_hook(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let latency = super::input_trace::hook_latency(super::input_trace::HookKind::EdgeReveal);
    let _slow = HookCallbackTimer::new("edge-reveal");
    let msg = wparam as u32;
    // No hidden dock => no reveal work, and a 1000 Hz mouse must not flood the UI
    // thread with messages while a hidden dock is waiting at the screen edge.
    if code >= 0 && msg == WM_MOUSEMOVE && lparam != 0 && super::autohide::hidden_dock_count() > 0 {
        thread_local! {
            static LAST_REVEAL_POST: std::cell::Cell<Option<Instant>> =
                const { std::cell::Cell::new(None) };
        }
        let now = Instant::now();
        let due = LAST_REVEAL_POST.with(|last| {
            let due = last.get().is_none_or(|previous| {
                now.duration_since(previous) >= std::time::Duration::from_millis(16)
            });
            if due {
                last.set(Some(now));
            }
            due
        });
        if due {
            let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
            latency.note_event_time(info.time);
            let point = layout::pack_cursor_point(info.pt.x, info.pt.y);
            if let Ok(list) = ACTIVE_DOCK_HWNDS.try_lock() {
                for &hwnd in list.iter() {
                    unsafe {
                        let _ = PostMessageW(hwnd as HWND, WM_APP_EDGE_REVEAL, 0, point as LPARAM);
                    }
                }
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

const HOOK_THREAD_STOP_WARN: Duration = Duration::from_millis(250);

struct DockHookThread {
    thread_id: u32,
    join: Option<std::thread::JoinHandle<()>>,
}

impl DockHookThread {
    fn start() -> Option<Self> {
        super::input_trace::initialize_hook_trace();
        let (tx, rx) = std::sync::mpsc::sync_channel::<Option<u32>>(1);
        let join = std::thread::Builder::new()
            .name("dock-input-hook".into())
            .spawn(move || {
                // SAFETY: installs low-level mouse and keyboard hooks on a dedicated
                // message-only thread so dock UI/GPU work never stalls Windows
                // LowLevelHooksTimeout or causes system-wide input micro-stutters.
                unsafe {
                    let hinstance = GetModuleHandleW(std::ptr::null());
                    let wheel_hook: HHOOK =
                        SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_wheel_hook), hinstance, 0);
                    if wheel_hook.is_null() {
                        let error = windows_sys::Win32::Foundation::GetLastError();
                        opentaskbar_core::log::warn(format!(
                            "Mouse wheel hook install failed (0x{error:08X}); wheel routing and drag mirroring keep native behavior."
                        ));
                    }
                    let edge_hook: HHOOK =
                        SetWindowsHookExW(WH_MOUSE_LL, Some(edge_reveal_hook), hinstance, 0);
                    if edge_hook.is_null() {
                        let error = windows_sys::Win32::Foundation::GetLastError();
                        opentaskbar_core::log::warn(format!(
                            "Edge reveal hook install failed (0x{error:08X}); auto-hide reveal keeps pointer-message behavior."
                        ));
                    }
                    let mut keyboard_hook: HHOOK = std::ptr::null_mut();
                    let mut escape_hook: HHOOK = std::ptr::null_mut();
                    let mut msg: MSG = std::mem::zeroed();
                    // Force message queue creation before publishing the thread ID.
                    windows_sys::Win32::UI::WindowsAndMessaging::PeekMessageW(
                        &mut msg,
                        std::ptr::null_mut(),
                        windows_sys::Win32::UI::WindowsAndMessaging::WM_USER,
                        windows_sys::Win32::UI::WindowsAndMessaging::WM_USER,
                        windows_sys::Win32::UI::WindowsAndMessaging::PM_NOREMOVE,
                    );
                    let tid = windows_sys::Win32::System::Threading::GetCurrentThreadId();
                    HOOK_THREAD_ID.store(tid, Ordering::Release);
                    let _ = tx.send(Some(tid));
                    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                        if msg.hwnd.is_null() && msg.message == WM_HOOK_RESET_INPUT {
                            reset_win_key_hook_state();
                            LAST_ESCAPE_KEYDOWN.with(|last| last.set(None));
                            continue;
                        }
                        if msg.hwnd.is_null() && msg.message == WM_HOOK_SYNC_KEYBOARD {
                            let enabled = msg.wParam != 0;
                            if enabled {
                                if keyboard_hook.is_null() {
                                    reset_win_key_hook_state();
                                    keyboard_hook = SetWindowsHookExW(
                                        WH_KEYBOARD_LL,
                                        Some(win_key_hook),
                                        hinstance,
                                        0,
                                    );
                                    if keyboard_hook.is_null() {
                                        let error =
                                            windows_sys::Win32::Foundation::GetLastError();
                                        opentaskbar_core::log::warn(format!(
                                            "Win-key keyboard hook install failed (0x{error:08X}); Win-key shortcuts, per-monitor Win+D, Win+digit slots and the volume HUD keep native behavior."
                                        ));
                                    }
                                }
                            } else if !keyboard_hook.is_null() {
                                reset_win_key_hook_state();
                                let _ = UnhookWindowsHookEx(keyboard_hook);
                                keyboard_hook = std::ptr::null_mut();
                            }
                            continue;
                        }
                        if msg.hwnd.is_null() && msg.message == WM_HOOK_SYNC_ESCAPE {
                            let enabled = msg.wParam != 0;
                            LAST_ESCAPE_KEYDOWN.with(|last| last.set(None));
                            if enabled {
                                if escape_hook.is_null() {
                                    escape_hook = SetWindowsHookExW(
                                        WH_KEYBOARD_LL,
                                        Some(escape_cancel_hook),
                                        hinstance,
                                        0,
                                    );
                                    if escape_hook.is_null() {
                                        let error =
                                            windows_sys::Win32::Foundation::GetLastError();
                                        opentaskbar_core::log::warn(format!(
                                            "Escape keyboard hook install failed (0x{error:08X}); Esc cannot cancel a dock drag."
                                        ));
                                    }
                                }
                            } else if !escape_hook.is_null() {
                                let _ = UnhookWindowsHookEx(escape_hook);
                                escape_hook = std::ptr::null_mut();
                            }
                            continue;
                        }
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    HOOK_THREAD_ID.store(0, Ordering::Release);
                    drain_replayed_win_down();
                    if !keyboard_hook.is_null() {
                        let _ = UnhookWindowsHookEx(keyboard_hook);
                    }
                    if !escape_hook.is_null() {
                        let _ = UnhookWindowsHookEx(escape_hook);
                    }
                    if !wheel_hook.is_null() {
                        let _ = UnhookWindowsHookEx(wheel_hook);
                    }
                    if !edge_hook.is_null() {
                        let _ = UnhookWindowsHookEx(edge_hook);
                    }
                    // One bounded summary per hook-thread lifetime; the
                    // histograms are per-process atomics and never log per key.
                    super::input_trace::flush_hook_latency();
                }
            })
            .ok()?;
        let Some(thread_id) = rx.recv().ok().flatten() else {
            let _ = join.join();
            return None;
        };
        Some(Self {
            thread_id,
            join: Some(join),
        })
    }
}

impl Drop for DockHookThread {
    fn drop(&mut self) {
        HOOK_THREAD_ID.store(0, Ordering::Release);
        let stop_started = Instant::now();
        // SAFETY: `thread_id` is a live Win32 thread with a message queue.
        unsafe {
            let _ = windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                self.thread_id,
                windows_sys::Win32::UI::WindowsAndMessaging::WM_QUIT,
                0,
                0,
            );
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        // A hook callback that blocks (cross-process call, disk I/O, injected
        // input) delays every keystroke in the session until this thread
        // returns. Log a slow stop once so the shutdown log distinguishes it
        // from ordinary teardown; the exit deadline still bounds the wait.
        if stop_started.elapsed() >= HOOK_THREAD_STOP_WARN {
            opentaskbar_core::log::warn(format!(
                "Dock input hook thread took {} ms to stop; a blocked hook callback delays system-wide input.",
                stop_started.elapsed().as_millis()
            ));
        }
    }
}

pub fn external_file_drag_active() -> bool {
    unsafe { IsClipboardFormatAvailable(CF_HDROP) != 0 }
}

pub const FO_DELETE: u32 = 3;
pub const FOF_SILENT: u16 = 0x0004;
pub const FOF_NOCONFIRMATION: u16 = 0x0010;
pub const FOF_ALLOWUNDO: u16 = 0x0040;
pub const FOF_WANTNUKEWARNING: u16 = 0x4000;
/// Files that cannot be recycled (network or removable drives, or larger than the
/// bin's quota) are destroyed for good, so the shell must ask first. Error UI stays
/// enabled so nothing suppresses that question.
pub const RECYCLE_DROP_FLAGS: u16 =
    FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_WANTNUKEWARNING;

#[repr(C)]
pub struct ShFileOpStructW {
    pub(crate) hwnd: HWND,
    pub(crate) w_func: u32,
    pub(crate) p_from: *const u16,
    pub(crate) p_to: *const u16,
    pub(crate) f_flags: u16,
    pub(crate) f_any_operations_aborted: i32,
    pub(crate) h_name_mappings: *mut std::ffi::c_void,
    pub(crate) lpsz_progress_title: *const u16,
}

pub fn delete_files_to_recycle_bin(owner_hwnd: usize, paths: &[String]) -> bool {
    let mut from: Vec<u16> = Vec::new();
    for path in paths {
        from.extend(path.encode_utf16());
        from.push(0);
    }
    from.push(0); // SHFileOperationW requires a second NUL terminator.
    let mut op = ShFileOpStructW {
        hwnd: owner_hwnd as HWND,
        w_func: FO_DELETE,
        p_from: from.as_ptr(),
        p_to: std::ptr::null(),
        f_flags: RECYCLE_DROP_FLAGS,
        f_any_operations_aborted: 0,
        h_name_mappings: std::ptr::null_mut(),
        lpsz_progress_title: std::ptr::null(),
    };
    unsafe { SHFileOperationW(&mut op) == 0 && op.f_any_operations_aborted == 0 }
}

/// RAII guard for the dock UI thread's COM STA apartment and thread-local
/// COM/WinRT/D2D/WARP caches.
///
/// Releasing these caches *before* `OleUninitialize()` and *before* `main()` calls
/// `std::process::exit()` guarantees no `ID2D1DCRenderTarget` (WARP/D3D11),
/// `DispatcherQueueController`, `IVirtualDesktopManager`, or `IAudioMeterInformation`
/// is dropped inside `LdrShutdownProcess`'s TLS teardown (where `d3d10warp.dll`
/// faults in `ntdll!TpReleaseTimer` with `0xC000000D` / `STATUS_INVALID_PARAMETER`).
struct DockUiComGuard {
    com_initialized: bool,
}

impl DockUiComGuard {
    fn init() -> Self {
        // SAFETY: initializes OLE/COM STA on the dock UI thread (required by
        // `RegisterDragDrop`); `Drop` balances `OleUninitialize` only when this
        // call succeeded (not `RPC_E_CHANGED_MODE`).
        let com_initialized = unsafe { OleInitialize(None) }.is_ok();
        Self { com_initialized }
    }
}

impl Drop for DockUiComGuard {
    fn drop(&mut self) {
        crate::ui::menu::finish_closing_menu();
        crate::design::d2d::release_thread_resources();
        crate::dock::dcomp::release_thread_resources();
        crate::widgets::media_ext::release_audio_meter_cache();
        opentaskbar_shell::tracker::release_thread_resources();
        crate::design::spatial_glass::release_thread_resources();
        crate::design::spatial_glass::release_shared_resources();
        if self.com_initialized {
            // SAFETY: balances the successful `OleInitialize` in `init`, after
            // all UI-thread COM/WinRT/D2D objects have been released.
            unsafe {
                OleUninitialize();
            }
        }
    }
}

/// Resolves whether the shared D3D11 device should use the WARP software rasterizer.
fn should_prefer_warp(safe_mode: bool, software_requested: bool, needs_hw: bool) -> bool {
    safe_mode || software_requested || !needs_hw
}

#[cfg(test)]
#[test]
fn software_render_flag_forces_warp_even_with_glass_and_genie() {
    assert!(should_prefer_warp(false, true, true));
    assert!(should_prefer_warp(true, false, true));
    assert!(should_prefer_warp(false, false, false));
    assert!(!should_prefer_warp(false, false, true));
}

pub fn run(
    mut settings: DockSettings,
    startup: settings::LoadedSettings,
    runtime: crate::startup_options::DockRuntimeOptions,
) {
    // Display enumeration (GDI + CCD + WinRT) touches no UI-thread state, so it
    // runs on a worker while the UI thread initializes OLE and registers its
    // window class and messages; the result is joined before migrations need it.
    let monitors_worker = std::thread::Builder::new()
        .name("otb-monitors".to_owned())
        .spawn(win32::enumerate_display_monitors)
        .ok();
    // Start pin directory + shortcut resolution in parallel with monitor
    // enumeration and Direct3D/Direct2D warmup: `load_base_pins` initializes its
    // own STA apartment and reads no window or monitor state.
    let mut initial_pins_worker = std::thread::Builder::new()
        .name("otb-pins".to_owned())
        .spawn(load_base_pins)
        .ok();
    // Initialize the glass crash-loop guard before picking WARP vs hardware or
    // attaching any live composition tree. Safe Mode always stays plain.
    design::glass_guard::init(design::glass_guard::look_hash(&settings), runtime.safe_mode);
    // Prefer WARP (software AVX2 rasterizer) when live glass/backdrop or genie
    // shaders are inactive: avoids loading ~200 MiB of GPU driver/compiler DLLs,
    // dozens of driver worker threads, ~50 MiB private commit, and ~160 ms of startup.
    let glass_needs_hw = settings.dock_background == SurfaceBackground::Glass
        && design::windows_palette::live_backdrop_available();
    let prefer_warp = should_prefer_warp(
        runtime.safe_mode,
        crate::platform::render_mode::software_requested(),
        glass_needs_hw || settings.genie_effect,
    );
    design::spatial_glass::set_prefer_warp(prefer_warp);
    // Warm the process-wide Direct3D/Direct2D device in parallel with monitor
    // enumeration and the rest of startup: its first creation is the single
    // most expensive step of the first frame. Both paths meet at the same
    // mutex-guarded OnceLock, so exactly one device generation is published.
    let _graphics_warm = std::thread::Builder::new()
        .name("otb-graphics-warm".to_owned())
        .spawn(|| {
            let _ = design::spatial_glass::shared_d3d11_device();
            let _ = design::spatial_glass::shared_d2d_resources();
        });
    let _com_guard = DockUiComGuard::init();
    // Overlapped enumeration result; a failed worker falls back to enumerating
    // here so startup still gets the same monitor snapshot.
    let mut all_monitors = monitors_worker
        .and_then(|worker| worker.join().ok())
        .unwrap_or_else(win32::enumerate_display_monitors);
    // Migrate the in-memory snapshot first: only a snapshot that actually holds
    // legacy bindings takes the write lock and re-reads the file.
    monitors::migrate_reloaded_monitor_bindings(
        &settings::settings_path(),
        &mut settings,
        &all_monitors,
    );

    let class_name = wide("OpenTaskBarDock");
    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_DBLCLKS,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance,
        hCursor: unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) },
        lpszClassName: class_name.as_ptr(),
        ..unsafe { std::mem::zeroed() }
    };
    unsafe {
        RegisterClassExW(&wc);
    }

    let reload_msg = unsafe { RegisterWindowMessageW(wide(settings_ui::RELOAD_MSG_NAME).as_ptr()) };
    RELOAD_MSG.store(reload_msg, Ordering::Relaxed);
    let update_shutdown_msg =
        unsafe { RegisterWindowMessageW(wide("OpenTaskbar.UpdateShutdown.v1").as_ptr()) };
    UPDATE_SHUTDOWN_MSG.store(update_shutdown_msg, Ordering::Release);
    let hotkey_capture_msg = unsafe {
        RegisterWindowMessageW(wide(crate::ui::hotkey_capture::HOTKEY_CAPTURE_MSG_NAME).as_ptr())
    };
    HOTKEY_CAPTURE_MSG.store(hotkey_capture_msg, Ordering::Relaxed);
    let shellhook_msg = unsafe { RegisterWindowMessageW(wide("SHELLHOOK").as_ptr()) };
    SHELLHOOK_MSG.store(shellhook_msg, Ordering::Relaxed);

    // The startup snapshot is the dock's merge baseline until the first write. It came
    // from `settings.json` moments ago, so re-reading the file here would only repeat
    // the same parse; the save path still re-reads under the lock before merging.
    // A rejected file keeps the dock on its defaults and flags writes as blocked, so the
    // recoverable original is never replaced; a later readable reload clears the flag.
    let mut settings_unreadable = startup.unreadable;
    let mut settings_baseline = startup.settings;
    // Omit WS_EX_NOACTIVATE so WM_MOUSEACTIVATE can selectively return
    // MA_ACTIVATE when clicking an app icon over an open Windows Start/Search
    // flyout (natively light-dismissing it and granting SetForegroundWindow
    // permission), while returning MA_NOACTIVATE for all ordinary clicks.
    let ex_style = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP;
    // Outlives dock rebuilds so app overlays set earlier survive a display change; dropped
    // when `run` returns, before `end_replacement` brings the native taskbar back.
    // Safe Mode installs no shell event hooks. Coexistence mode
    // (`replace_windows_taskbar = false` / `--no-hide-taskbar`) keeps
    // Explorer's native taskbar visible, so skip `TaskbandHWND` redirection and
    // the `Shell_TrayWnd` spy (#683); the dock falls back to `explorer_tray`.
    let shell_interception = should_start_shell_interception(
        runtime.shell_event_hooks_enabled(),
        crate::taskbar_consent::replacement_enabled(),
    );
    let _overlay_tap = if !shell_interception {
        opentaskbar_core::log::info(
            "Shell interception skipped: native taskbar kept visible or Safe Mode active.",
        );
        None
    } else {
        crate::platform::taskbar_overlay::OverlayIconTap::start(post_overlay_icons_changed)
            .inspect_err(|err| {
                opentaskbar_core::log::warn(format!("App overlay badges unavailable: {err}"));
            })
            .ok()
    };

    // The graphics warm thread was already started at the top of `run`; the
    // device creation there overlaps with everything above.

    loop {
        super::widget_overflow::clear();
        UPDATE_DOCK_READY.set(false);
        let startup_t0 = Instant::now();
        // Queue the initial window enumeration on the persistent snapshot
        // worker before the rest of startup: the result is plain data and is
        // awaited only when slots are built, so the pass overlaps the settings
        // loads, class setup and monitor migrations below instead of blocking
        // the UI thread after them.
        let (initial_snapshot_tx, initial_snapshot_rx) = std::sync::mpsc::channel();
        tracker::enumerate_windows_async(initial_snapshot_tx);
        super::autohide::reset_hidden_dock_count();
        crate::platform::launcher_compat::set_enabled(settings.command_palette_compat_enabled);
        set_win_key_reveal_gate(&settings);
        sync_replace_volume_osd(&settings);
        if tray::import_promoted_tray_icons(&mut settings) {
            if runtime.safe_mode {
                // Safe Mode is read-only: the imported pins stay in memory.
                opentaskbar_core::log::info(
                    "Safe Mode: imported tray pins were not saved to settings.",
                );
            } else {
                // Merge the import onto the current file instead of writing the whole
                // startup snapshot, which could revert a Settings edit made since load.
                // A rejected file must not be replaced by the session's defaults.
                match (
                    settings_unreadable,
                    settings::try_load_from(&settings::settings_path()),
                ) {
                    (Some(_), _) => opentaskbar_core::log::warn(
                        "Imported tray pins not saved: settings file was rejected at load",
                    ),
                    (None, Ok(latest)) => {
                        if let Ok(next) =
                            settings::merge_edited_settings(&settings_baseline, &settings, latest)
                            && let Err(error) = settings::save_to(&settings::settings_path(), &next)
                        {
                            opentaskbar_core::log::error(format!(
                                "Could not save imported tray pins: {error}"
                            ));
                        }
                    }
                    (None, Err(error)) => opentaskbar_core::log::warn(format!(
                        "Could not merge imported tray pins: {error}"
                    )),
                }
            }
        }
        // Start the event-driven live system tray observer so active tray icons
        // report their exact owner HWND, uID, GUID, callback message, and version.
        // Community builds only: Store builds compile the `Shell_TrayWnd` observer
        // out and resolve tray menus through `explorer_tray` (UI Automation).
        // Also skipped in Safe Mode and when keeping the native taskbar visible
        // (`replace_windows_taskbar = false` / `--no-hide-taskbar`).
        #[cfg(not(feature = "store"))]
        if should_start_shell_interception(
            runtime.shell_event_hooks_enabled(),
            crate::taskbar_consent::replacement_enabled(),
        ) {
            crate::platform::live_tray::start();
        }

        // One pin-directory load per startup: every monitor derives its own
        // effective pins from this base instead of re-resolving all shortcuts.
        let base_pins = initial_pins_worker
            .take()
            .and_then(|worker| worker.join().ok())
            .unwrap_or_else(load_base_pins);
        let initial_pins = effective_pins(&base_pins, &settings);
        // Awaited here: everything before this point ran while the worker was
        // enumerating. A dead worker (sender dropped) falls back to the
        // synchronous pass so startup still sees the live window set.
        let initial_inventory: WindowSnapshot = initial_snapshot_rx
            .recv()
            .unwrap_or_else(|_| tracker::enumerate_windows().into());
        let mut initial_running = initial_inventory.to_vec();
        if settings.current_desktop_only {
            initial_running.retain(|window| tracker::is_on_current_desktop(window.hwnd));
        }
        let initial_slots = build_slot_list(&initial_pins, &initial_running, None, &settings);
        let t_pins_ms = startup_t0.elapsed().as_millis();

        let target_monitors = resolve_dock_monitors(&all_monitors, &settings);

        let mut created: Vec<(HWND, *mut DockState)> = Vec::new();
        let mut main_created = false;
        // Taskbar replacement inputs captured from the main monitor's dock and
        // started once the whole monitor loop has finished painting.
        let mut main_replacement: Option<(usize, bool, i32, *mut DockState)> = None;

        for (mut monitor, is_main) in target_monitors {
            if shutdown_requested() {
                break;
            }
            let settings = scoped_dock_settings(settings.clone(), &monitor, !is_main);
            let auto_hide = settings.auto_hide != AutoHideMode::Disabled;
            let initial_pins = if !settings.mirror_main_dock
                && settings
                    .monitor_dock_pins
                    .contains_key(monitor.settings_id())
            {
                effective_pins(&base_pins, &settings)
            } else {
                initial_pins.clone()
            };
            // Scale dock-local DIPs while retaining the monitor's physical screen bounds.
            monitor.dpi_scale = monitors::display_dock_dpi_scale(&monitor, &settings);
            let mon_handle = monitor.handle;
            let monitor_is_primary = monitor.is_primary;
            let dock_layout = layout::secondary_dock_layout(&settings, is_main);
            let light_strip = dock_layout == layout::SecondaryLayout::LightStrip;
            let (dock_running, dock_slots) = if light_strip
                || !settings.mirror_main_dock
                || layout::monitor_local_apps(&settings, all_monitors.len())
            {
                let running = sync::dock_windows_for_monitor(
                    &initial_running,
                    &settings,
                    mon_handle,
                    all_monitors.len(),
                );
                let slots = build_dock_slots(
                    &initial_pins,
                    &running,
                    None,
                    &settings,
                    light_strip_running_only(&settings, monitor.stable_id.as_deref(), light_strip),
                    monitor_widgets_only(&settings, monitor.stable_id.as_deref(), !is_main),
                );
                (running, slots)
            } else {
                (initial_running.clone(), initial_slots.clone())
            };
            let initial_count = dock_slots.len();
            let monitor_effective = EffectiveMetrics::beside_native_bar(
                &settings,
                &monitor,
                measure_native_bar(monitor.handle, None),
            );
            let rect =
                compute_window_rect_with(&settings, initial_count, &monitor, &monitor_effective);
            let create_param: *const std::ffi::c_void = if is_main {
                std::ptr::dangling::<std::ffi::c_void>()
            } else {
                std::ptr::null()
            };
            let window_title = if is_main {
                wide("OpenTaskBar")
            } else {
                wide("OpenTaskBar (Secondary)")
            };
            let hwnd = unsafe {
                CreateWindowExW(
                    ex_style,
                    class_name.as_ptr(),
                    window_title.as_ptr(),
                    WS_POPUP,
                    rect.0,
                    rect.1,
                    rect.2,
                    rect.3,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinstance,
                    create_param,
                )
            };
            if hwnd.is_null() {
                continue;
            }
            let hwnd_val = hwnd as usize;
            win32::configure_native_dock_hwnd(hwnd_val);
            // Own touch input: WM_TOUCH replaces the OS touch->mouse emulation
            // for this window, and TWF_FINETOUCH enables multi-contact gestures.
            // Failure is non-fatal: the window keeps the OS emulation fallback.
            // SAFETY: hwnd belongs to this thread.
            unsafe {
                windows_sys::Win32::UI::Input::Touch::RegisterTouchWindow(
                    hwnd,
                    windows_sys::Win32::UI::Input::Touch::TWF_FINETOUCH,
                );
            }
            // Show without activating so startup never steals focus from the
            // user's active window now that activation is gated in WM_MOUSEACTIVATE.
            // The window stays hidden until `DockState::new` committed the first
            // DirectComposition frame (see the success arm below), so startup
            // never displays an empty redirection-bitmap-less window.
            let session_notifications_registered =
                unsafe { WTSRegisterSessionNotification(hwnd, 0) != 0 };
            if !session_notifications_registered {
                let error = std::io::Error::last_os_error();
                opentaskbar_core::log::warn(format!(
                    "Could not register dock session notifications: {error}"
                ));
            }
            let power_notify = unsafe {
                DragAcceptFiles(hwnd, 1);
                if reload_msg != 0 {
                    ChangeWindowMessageFilterEx(
                        hwnd,
                        reload_msg,
                        MSGFLT_ALLOW,
                        std::ptr::null_mut(),
                    );
                }
                if update_shutdown_msg != 0 {
                    ChangeWindowMessageFilterEx(
                        hwnd,
                        update_shutdown_msg,
                        MSGFLT_ALLOW,
                        std::ptr::null_mut(),
                    );
                }
                RegisterPowerSettingNotification(
                    hwnd as HANDLE,
                    &GUID_SESSION_DISPLAY_STATUS,
                    DEVICE_NOTIFY_WINDOW_HANDLE,
                )
            };

            // Paint and commit the first DirectComposition frame immediately BEFORE synchronous
            // Explorer AppBar RPCs so the dock appears on screen without waiting on shell IPC.
            match DockState::new(
                hwnd_val,
                monitor,
                all_monitors.clone(),
                reload_msg,
                settings.clone(),
                initial_pins.clone(),
                dock_slots,
                dock_running,
                initial_inventory.clone(),
                rect,
                !is_main,
                light_strip,
                monitor_effective,
            ) {
                Ok(mut state) => {
                    main_created |= is_main;
                    // `DockState::new` committed the first frame: reveal the
                    // window now (never before) so no empty frame is shown.
                    // SW_SHOWNOACTIVATE keeps focus on the user's active window.
                    // Re-seed the native-visibility cache from the now-visible
                    // HWND and reconcile, so a dock that must start hidden
                    // (auto-hide, fullscreen) hides again immediately.
                    // Evaluate fullscreen suppression before revealing the new
                    // topmost HWND so a display-mode switch rebuild or startup
                    // never flashes the dock over an active fullscreen game.
                    state.refresh_fullscreen_state_now(Instant::now());
                    state.evaluate_auto_hide();
                    state.invalidate_native_visibility();
                    if state.desired_native_visibility()
                        != super::autohide::NativeDockVisibility::Hidden
                    {
                        unsafe {
                            windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(
                                hwnd,
                                windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNOACTIVATE,
                            );
                        }
                        state.invalidate_native_visibility();
                    }
                    state.sync_window_input_and_visibility();
                    // Modern Explorer desktop drags use OLE IDataObject instead of
                    // WM_DROPFILES. Keep legacy DragAcceptFiles only as fallback.
                    if external_drop::register(hwnd_val) {
                        unsafe { DragAcceptFiles(hwnd, 0) };
                    }
                    state.settings_baseline.clone_from(&settings_baseline);
                    state.settings_unreadable = settings_unreadable;
                    state.sync_clipboard_history_listener();
                    state.sync_screen_time_tracking();
                    let strip_px = state.effective.reserved_strip_px(&settings, state.dpi);
                    let main_desired_total_px = if is_main { strip_px } else { 0 };
                    if light_strip && !auto_hide {
                        // The painted pill determines the reservation, including at startup.
                        let edge_kind = layout::effective_edge(&settings);
                        let needs_reservation =
                            state.light_strip_requested_rect().is_none_or(|rc| {
                                let existing = if monitor_is_primary
                                    && matches!(edge_kind, DockEdge::Bottom | DockEdge::Unknown)
                                {
                                    opentaskbar_shell::taskbar::native_bottom_taskbar_height_px()
                                } else {
                                    0
                                };
                                rc.bottom - rc.top > existing
                            });
                        if needs_reservation {
                            let reason = SECONDARY_LIGHT_STRIP_APPBAR;
                            let registered =
                                opentaskbar_shell::appbar::register(hwnd_val, 0, reason);
                            state.appbar_reason = reason;
                            state.appbar_recovery_pending = registered == 0;
                            if registered != 0 {
                                state.appbar_registered = true;
                                state.sync_monitor_appbar(strip_px);
                            }
                        }
                    } else if !is_main && !light_strip && !auto_hide {
                        // Every full secondary dock owns a work-area reservation,
                        // including docks with independently filtered windows.
                        let reason = SECONDARY_DOCK_APPBAR;
                        let registered = opentaskbar_shell::appbar::register(hwnd_val, 0, reason);
                        state.appbar_reason = reason;
                        state.appbar_recovery_pending = registered == 0;
                        if registered != 0 {
                            let edge_kind = layout::effective_edge(&settings);
                            let edge = layout::appbar_position_flags(edge_kind);
                            let requested = state.effective.appbar_rect(
                                &settings,
                                &state.monitor,
                                rect.2,
                                strip_px,
                            );
                            let committed = if edge_kind == DockEdge::Bottom {
                                opentaskbar_shell::appbar::set_position_bottom_exact(
                                    hwnd_val, requested, reason,
                                )
                            } else {
                                opentaskbar_shell::appbar::set_position_pinned(
                                    hwnd_val, edge, requested, reason,
                                )
                            };
                            state.appbar_registered = true;
                            state.appbar_reason = reason;
                            if committed.is_some() {
                                state.last_monitor_appbar = Some((edge, requested));
                            }
                        }
                    } else if is_main && !monitor_is_primary && !auto_hide {
                        // Main dock placed on a non-primary target display: reserve a
                        // per-monitor AppBar on that display's edge instead of Monitor 1.
                        let reason = MAIN_TARGET_APPBAR;
                        let registered = opentaskbar_shell::appbar::register(hwnd_val, 0, reason);
                        state.appbar_reason = reason;
                        state.appbar_recovery_pending = registered == 0;
                        if registered != 0 {
                            let edge_kind = layout::effective_edge(&settings);
                            let edge = layout::appbar_position_flags(edge_kind);
                            let requested = state.effective.appbar_rect(
                                &settings,
                                &state.monitor,
                                rect.2,
                                main_desired_total_px,
                            );
                            let committed = if edge_kind == DockEdge::Bottom {
                                opentaskbar_shell::appbar::set_position_bottom_exact(
                                    hwnd_val, requested, reason,
                                )
                            } else {
                                opentaskbar_shell::appbar::set_position_pinned(
                                    hwnd_val, edge, requested, reason,
                                )
                            };
                            state.appbar_registered = true;
                            state.appbar_reason = reason;
                            if committed.is_some() {
                                state.last_monitor_appbar = Some((edge, requested));
                            }
                        }
                    }
                    state.power_notify = power_notify;
                    state.session_notifications_registered = session_notifications_registered;
                    state.log_monitor_geometry("startup");
                    state.shell_hook_registered = is_main;
                    if is_main {
                        state.volume_watcher = crate::platform::volume_watch::VolumeWatcher::start(
                            hwnd_val as isize,
                            WM_APP_VOLUME_CHANGED,
                            WM_APP_AUDIO_ENDPOINT_CHANGED,
                        )
                        .inspect_err(|err| {
                            opentaskbar_core::log::warn(format!(
                                "Volume change notifications unavailable: {err}"
                            ));
                        })
                        .ok();
                        state.sync_standalone_appbar(main_desired_total_px);
                        if settings.is_widget_enabled("stats") {
                            state.widget_runtime.ensure_system_info_async();
                        }
                    }
                    state.sync_power_mode_watcher();
                    state.sync_window_close_timer();
                    super::widget_transfer::register_surface(
                        super::widget_transfer::WidgetTransferSurface::Dock,
                        hwnd_val,
                        state.monitor.settings_id(),
                    );
                    super::widget_transfer::set_surface_bounds(
                        hwnd_val,
                        state.visible_pill_screen_rect(),
                    );
                    if !is_main {
                        super::widget_overflow::register_target(&state.monitor);
                    }
                    state.wakes.set_at(
                        super::wake_scheduler::WakeSource::Poll,
                        std::time::Instant::now() + super::poll_interval(state.target_hidden),
                    );
                    state.arm_wake_timer();
                    let ptr = Box::into_raw(Box::new(state));
                    // Retain the original allocation pointer for panic recovery.
                    // DockState::drop unregisters it before the box is released.
                    super::genie::register_live_show_desktop_state(ptr);
                    unsafe {
                        set_window_long_ptr(hwnd, GWLP_USERDATA, ptr as isize);
                        // Kick off the initial widget poll immediately instead of
                        // waiting 2 s for the first periodic timer tick.
                        let _ = PostMessageW(hwnd, WM_TIMER, TIMER_WIDGETS, 0);
                        // Create the Dynamic Island windows only after the dock's
                        // first frame is on screen.
                        let _ = PostMessageW(hwnd, WM_APP_STARTUP_DEFERRED, 0, 0);
                    }
                    created.push((hwnd, ptr));
                    if is_main && crate::taskbar_consent::replacement_enabled() {
                        let replacement_appbar_px = if monitor_is_primary {
                            main_desired_total_px
                        } else {
                            // Main dock lives on a non-primary monitor; its own per-monitor
                            // AppBar was registered above (when !auto_hide), so pass 0 to
                            // avoid reserving a bottom AppBar on Monitor 1.
                            0
                        };
                        // Deferred until every dock has painted: replacement starts in a
                        // fixed order inside `begin_replacement` (journal -> watchdog ->
                        // hide) and only the moment it starts moves, never the fail-closed
                        // contract. Running it here would make the second monitor's window
                        // creation and first paint wait on the watchdog and AppBar RPCs.
                        main_replacement = Some((hwnd_val, auto_hide, replacement_appbar_px, ptr));
                    }
                }
                Err(err) => {
                    opentaskbar_core::log::error(format!(
                        "Failed to initialize DirectComposition on monitor {mon_handle}: {err}",
                    ));
                    unsafe {
                        if session_notifications_registered {
                            let _ = WTSUnRegisterSessionNotification(hwnd);
                        }
                        if power_notify != 0 {
                            let _ = UnregisterPowerSettingNotification(power_notify);
                        }
                        if is_main {
                            let _ = DeregisterShellHookWindow(hwnd);
                        }
                        DestroyWindow(hwnd);
                    }
                }
            }
        }

        // Taskbar replacement starts only once every dock has painted. The order
        // inside `begin_replacement` (journal -> watchdog -> hide) is unchanged;
        // moving the whole call out of the monitor loop just stops it from
        // delaying the remaining monitors' window creation and first paint.
        if main_created && let Some((hwnd, auto_hide, appbar_px, ptr)) = main_replacement {
            let start = opentaskbar_shell::taskbar::begin_replacement(hwnd, auto_hide, appbar_px);
            opentaskbar_core::log::startup_mark(
                "ReplacementBegin",
                &[("result", format!("{start:?}"))],
            );
            *ACTIVE_DOCK_HWNDS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                created.iter().map(|(hwnd, _)| *hwnd as usize).collect();
            let retries = taskbar_started(start, TASKBAR_START_RETRY_ATTEMPTS);
            // SAFETY: The newly created dock owns this allocation on the UI
            // thread, and no state borrow remains after startup.
            unsafe {
                (*ptr).taskbar_start_retries = retries;
            };
        }

        opentaskbar_core::log::info(format!(
            "Dock ready in {} ms (pins+windows: {} ms, monitors: {}).",
            startup_t0.elapsed().as_millis(),
            t_pins_ms,
            created.len()
        ));

        if created.is_empty() {
            prepare_shutdown(ShutdownReason::DockInitializationFailed);
            opentaskbar_core::log::error("No dock windows could be created.");
            opentaskbar_shell::taskbar::release_held_keys_for_shutdown();
            end_replacement_for_shutdown();
            settings_ui::close_spawned_settings_windows();
            stop_shutdown_monitors();
            DOCK_HWNDS.with(|list| list.borrow_mut().clear());
            ACTIVE_DOCK_HWNDS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clear();
            if let Ok(mut anchors) = SHELL_BUTTON_ANCHORS.lock() {
                anchors.clear();
            }
            super::genie::restore_show_desktop_on_exit();
            LIFECYCLE.terminate();
            break;
        }
        if !main_created {
            prepare_shutdown(ShutdownReason::DockInitializationFailed);
            opentaskbar_core::log::error(
                "The main dock could not be created; closing secondary docks.",
            );
        }

        // Post-startup housekeeping (working-set trim, tray snapshot warm) runs
        // on the first poll tick so it never delays the first interactive turn
        // of the message loop.

        DOCK_HWNDS.with(|list| {
            let mut guard = list.borrow_mut();
            guard.clear();
            guard.extend(created.iter().map(|(hwnd, _)| *hwnd as usize));
        });
        // Mirror the thread-local list for Start-menu wake notifications
        // (`notify_start_menu_state_changed`).
        {
            let mut active = ACTIVE_DOCK_HWNDS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            active.clear();
            active.extend(created.iter().map(|(hwnd, _)| *hwnd as usize));
        }
        if runtime.hooks
            && main_created
            && let Some((main_hwnd, _)) = created.first()
        {
            register_global_hotkeys(*main_hwnd as HWND, &settings);
        }
        DOCK_UI_THREAD_ID.store(
            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
            Ordering::Relaxed,
        );
        // Safe Mode / `--disable-hooks` starts no low-level hook thread at all:
        // no WH_MOUSE_LL, WH_KEYBOARD_LL, wheel or edge-reveal hook exists.
        let hook_thread = if runtime.hooks {
            DockHookThread::start()
        } else {
            None
        };
        // The Escape hook is installed on demand when a dock item drag starts.
        set_tray_keyboard_gate(&settings);
        sync_show_desktop_shortcut(&settings);
        sync_keyboard_hook(runtime.hooks && keyboard_hook_required_for(&settings));
        let _alt_tab = alt_tab_3d::sync_enabled(&settings);
        let alert_hook = install_notification_alert_hook();
        let minimize_hook = install_minimize_watch_hook();
        let move_hook = install_window_move_hook();

        LIFECYCLE.running();
        UPDATE_DOCK_READY.set(main_created);
        acknowledge_update_startup();
        super::ui_font::restore_missing(&settings);
        if rebuild_pending() || shutdown_requested() {
            // A synchronous creation callback can request a transition before
            // the message loop starts receiving messages.
            unsafe { PostQuitMessage(0) };
        }
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        let (loop_end_reason, allows_rebuild) = loop {
            let ret = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
            if ret == 0 {
                opentaskbar_core::log::info(format!(
                    "Dock message loop received WM_QUIT (exit code {}).",
                    msg.wParam
                ));
                break (ShutdownReason::UnexpectedMessageLoopExit, true);
            }
            if ret == -1 {
                // Attribute an unexpected loop end instead of treating it as a
                // requested shutdown: GetMessageW only fails on an invalid call.
                opentaskbar_core::log::error(
                    "Dock message loop GetMessageW failed; ending the loop.",
                );
                break (ShutdownReason::MessageLoopFailure, false);
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        };

        // A sticky shutdown wins over any rebuild request that was queued
        // after it; otherwise a late display/settings message could turn the
        // pending exit into a rebuild after the taskbar was already restored.
        let rebuild_reason = if allows_rebuild {
            LIFECYCLE.take_rebuild()
        } else {
            None
        };
        let rebuilding = rebuild_reason.is_some();
        let teardown_t0 = Instant::now();
        if !rebuilding {
            // Arm the deadline before the key drain below: the drain waits on
            // an in-flight chord and `SendInput`, which the backstop must still
            // bound.
            if !shutdown_requested() {
                opentaskbar_core::log::error(format!(
                    "Unexpected dock loop termination: {loop_end_reason}; no shutdown request recorded."
                ));
            }
            prepare_shutdown(loop_end_reason);
            // Final owner of synthetic modifier keydowns: stop new shell
            // chords, wait for an in-flight one and release whatever it still
            // holds before the process can exit with Win/Ctrl/Alt down.
            opentaskbar_shell::taskbar::release_held_keys_for_shutdown();
            // Restore Explorer before the remaining dock teardown (window
            // destruction, GPU/DComp release, worker joins). Those steps are
            // bounded by the shutdown deadline; the user's taskbar must not
            // depend on them finishing first. Idempotent with the wndproc path.
            end_replacement_for_shutdown();
            // The Settings UI is a separate `--settings` process; quitting the dock from the Exit
            // menu must close it as reference MainWindow.Window_Closed does with
            // SettingsWindow.CloseForShutdown(), otherwise its window stays on screen.
            opentaskbar_core::log::info("Dock shutdown: closing settings windows.");
            settings_ui::close_spawned_settings_windows();
        }

        sync_keyboard_hook(false);
        clear_escape_hook_drags();
        if !rebuilding {
            opentaskbar_core::log::info("Dock shutdown: releasing input hook thread.");
        }
        drop(hook_thread);
        if !alert_hook.is_null() {
            unsafe {
                let _ = UnhookWinEvent(alert_hook);
            }
        }
        if !minimize_hook.is_null() {
            // SAFETY: `minimize_hook` came from `install_minimize_watch_hook`.
            unsafe {
                let _ = UnhookWinEvent(minimize_hook);
            }
        }
        if !move_hook.is_null() {
            // SAFETY: the hook was installed on this message-loop thread.
            unsafe { UnhookWinEvent(move_hook) };
        }
        HOTKEYS_SUSPENDED.set(false);
        let owner = HOTKEY_OWNER.take();
        if owner != 0 {
            unregister_global_hotkeys(owner as HWND);
        }
        if !rebuilding {
            opentaskbar_core::log::info("Dock shutdown: stopping tray and radio monitors.");
            stop_shutdown_monitors();
        }
        DOCK_HWNDS.with(|list| list.borrow_mut().clear());
        PENDING_GENIE_ACTIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        ACTIVE_DOCK_HWNDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        if let Ok(mut anchors) = SHELL_BUTTON_ANCHORS.lock() {
            anchors.clear();
        }
        // On shutdown the restore above normally removed it already. A removal
        // that did not land gets this last chance while the window exists.
        opentaskbar_shell::taskbar::clear_appbar_registration();
        // Tear down WinRT SMTC event subscriptions and reset the cached session
        // manager before destroying dock windows on both rebuild and shutdown.
        crate::widgets::telemetry::unsubscribe_smtc_events();

        if !rebuilding {
            opentaskbar_core::log::info("Dock shutdown: destroying dock windows.");
        }
        for (hwnd, ptr) in created {
            unsafe {
                if !rebuilding || shutdown_requested() {
                    (*ptr).finish_show_desktop_for_shutdown();
                }
                if (*ptr).appbar_registered
                    && !opentaskbar_shell::appbar::remove_before_destroy(|| {
                        opentaskbar_shell::appbar::unregister(hwnd as usize, (*ptr).appbar_reason)
                    })
                {
                    opentaskbar_core::log::warn(format!(
                        "The {} work-area reservation could not be removed.",
                        (*ptr).appbar_reason
                    ));
                }
                if (*ptr).shell_hook_registered {
                    let _ = DeregisterShellHookWindow(hwnd);
                    (*ptr).shell_hook_registered = false;
                }
                if (*ptr).session_notifications_registered {
                    let _ = WTSUnRegisterSessionNotification(hwnd);
                    (*ptr).session_notifications_registered = false;
                }
                // User data is cleared before DestroyWindow, so WM_DESTROY can
                // no longer reach DockState: release the accessible children
                // while the dock and its state still exist.
                cancel_capture_for_dock(hwnd);
                drag_input::cancel(hwnd as usize);
                (*ptr).accessible.borrow_mut().clear(hwnd);
                set_window_long_ptr(hwnd, GWLP_USERDATA, 0);
                // Release the DockState (its DirectComposition target and glass
                // host) before the HWND they are bound to: USERDATA is already
                // cleared, so nothing can reach the state from WM_DESTROY, and
                // DWM cannot keep a stale target on a recycled handle.
                drop(Box::from_raw(ptr));
                DestroyWindow(hwnd);
            }
        }
        let restored_desktop = !rebuilding || shutdown_requested();
        if restored_desktop {
            super::genie::restore_show_desktop_on_exit();
        }

        if !rebuilding {
            opentaskbar_core::log::info(format!(
                "Dock shutdown: teardown complete in {} ms.",
                teardown_t0.elapsed().as_millis()
            ));
            LIFECYCLE.terminate();
            break;
        }
        if shutdown_requested() {
            // Shutdown can arrive after take_rebuild and during teardown.
            // Complete the shutdown-only work that the rebuild path skipped.
            opentaskbar_shell::taskbar::release_held_keys_for_shutdown();
            end_replacement_for_shutdown();
            settings_ui::close_spawned_settings_windows();
            stop_shutdown_monitors();
            if !restored_desktop {
                super::genie::restore_show_desktop_on_exit();
            }
            LIFECYCLE.terminate();
            break;
        }
        if let Some(reason) = rebuild_reason {
            opentaskbar_core::log::info(format!(
                "Rebuilding dock windows after {} change.",
                reason.as_str()
            ));
        }
        if let Some(current) = monitors::refresh_monitors() {
            all_monitors = current;
        } else {
            opentaskbar_core::log::warn(
                "Display enumeration incomplete during rebuild; keeping the last monitor snapshot.",
            );
        }
        // Refresh the rejection flag with the rebuild's reload: re-applying the
        // startup value would mark a file repaired since then unreadable again.
        let mut reloaded = settings::load_with_recovery(&settings::settings_path());
        if monitors::migrate_reloaded_monitor_bindings(
            &settings::settings_path(),
            &mut reloaded.settings,
            &all_monitors,
        ) {
            // Migration rewrote the file under the lock; use the persisted snapshot.
            reloaded = settings::load_with_recovery(&settings::settings_path());
        }
        settings = reloaded.settings;
        settings_unreadable = reloaded.unreadable;
        settings_baseline = settings.clone();
        loc::set_language(&settings.language);
        design::fonts::apply_settings(&settings);
    }
}

#[cfg(test)]
mod run_fix_tests {
    use super::{
        BUFFERED_WIN_KEY, BufferedWinKey, HOOK_CALLBACK_WARN, REPLAYED_WIN_DOWN, VK_LWIN, VK_RWIN,
        answering_docks, buffered_win_press, group_editor_dock_reserve, hotkey_signature,
        inject_win_key_down_with, replace_volume_osd_enabled, replayed_win_bit, slow_hook_warning,
        win_key_reveal_debounce_allowed,
    };
    use opentaskbar_core::hotkey::HotkeyChoice;
    use opentaskbar_core::settings::DockSettings;
    use std::time::{Duration, Instant};

    #[test]
    fn a_hung_dock_never_owns_a_key() {
        // Windows would accept a post to 0x202, but nobody reads it.
        assert_eq!(answering_docks(&[0, 0x101, 0x202], |h| h == 0x202), [0x101]);
        assert_eq!(answering_docks(&[0x101, 0x202], |_| true), [0_usize; 0]);
        assert_eq!(answering_docks(&[0x202, 0x101], |_| false), [0x202, 0x101]);
    }

    #[test]
    fn volume_keys_require_a_successful_post() {
        for (key, action) in [
            (super::VK_VOLUME_MUTE_CODE, super::VOLUME_KEY_MUTE),
            (super::VK_VOLUME_UP_CODE, super::VOLUME_KEY_UP),
            (super::VK_VOLUME_DOWN_CODE, super::VOLUME_KEY_DOWN),
        ] {
            for posted in [false, true] {
                let mut sent = None;
                let consumed = super::dispatch_volume_key(key, |request| {
                    sent = Some(request);
                    posted
                });
                assert_eq!(sent, Some(action));
                assert_eq!(consumed, posted);
            }
        }
        assert!(!super::dispatch_volume_key(u32::from(b'A'), |_| {
            panic!("unrelated key reached the volume handler")
        }));
    }

    #[test]
    fn a_lost_win_keyup_releases_the_keyboard_and_the_next_replay() {
        let press = |combo_seen| BufferedWinKey {
            vk_code: u32::from(VK_LWIN),
            monitor: 7,
            combo_seen,
            last_seen: 10_000,
        };
        let (left, right) = (replayed_win_bit(VK_LWIN), replayed_win_bit(VK_RWIN));

        // A chord whose keyup went to an elevated window: the system released
        // Win, so the hook must neither keep reading chords nor keep the
        // replay marked as held, which would block the replay of the next one.
        BUFFERED_WIN_KEY.set(Some(press(true)));
        REPLAYED_WIN_DOWN.set(left | right);
        assert_eq!(buffered_win_press(12_000, |_| false), None);
        assert_eq!(BUFFERED_WIN_KEY.get(), None);
        assert_eq!(REPLAYED_WIN_DOWN.get(), right);

        // A chord that is still held survives any pause.
        BUFFERED_WIN_KEY.set(Some(press(true)));
        REPLAYED_WIN_DOWN.set(left);
        assert_eq!(buffered_win_press(90_000, |_| true), Some(press(true)));
        assert_eq!(REPLAYED_WIN_DOWN.get(), left);

        // A plain press without repeats for that long is not held any more.
        BUFFERED_WIN_KEY.set(Some(press(false)));
        assert_eq!(buffered_win_press(12_000, |_| false), Some(press(false)));
        assert_eq!(buffered_win_press(14_000, |_| false), None);
        assert_eq!(BUFFERED_WIN_KEY.get(), None);
        REPLAYED_WIN_DOWN.set(0);
    }

    #[test]
    fn stale_replayed_win_down_recovers_on_next_shortcut_when_os_key_is_up() {
        let (left, right) = (replayed_win_bit(VK_LWIN), replayed_win_bit(VK_RWIN));
        REPLAYED_WIN_DOWN.set(left | right);

        let mut injected = Vec::new();
        assert!(inject_win_key_down_with(
            VK_LWIN,
            |_| false,
            |vk| {
                injected.push(vk);
                true
            }
        ));
        assert_eq!(injected, vec![VK_LWIN]);
        assert_eq!(REPLAYED_WIN_DOWN.get(), left | right);

        // If re-injection fails after dropping the stale bit, keep the bit cleared.
        REPLAYED_WIN_DOWN.set(left);
        assert!(!inject_win_key_down_with(VK_LWIN, |_| false, |_| false));
        assert_eq!(REPLAYED_WIN_DOWN.get(), 0);

        // Non-Win virtual keys are ignored without invoking send_down.
        assert!(!inject_win_key_down_with(
            0,
            |_| false,
            |_| { panic!("non-Win vk must not emit input") }
        ));
        REPLAYED_WIN_DOWN.set(0);
    }

    #[test]
    fn replayed_win_down_is_not_duplicated_while_os_reports_key_down() {
        let left = replayed_win_bit(VK_LWIN);
        REPLAYED_WIN_DOWN.set(left);

        let mut downs = 0usize;
        assert!(!inject_win_key_down_with(
            VK_LWIN,
            |_| true,
            |_| {
                downs += 1;
                true
            }
        ));
        assert_eq!(downs, 0);
        assert_eq!(REPLAYED_WIN_DOWN.get(), left);
        REPLAYED_WIN_DOWN.set(0);
    }

    #[test]
    fn hotkey_signature_tracks_changes_only_when_bindings_or_hwnd_change() {
        let mut settings = DockSettings::default();
        let sig1 = hotkey_signature(100, &settings);
        let sig2 = hotkey_signature(100, &settings);
        assert_eq!(sig1, sig2);

        settings.launcher_hotkey = HotkeyChoice::CtrlSpace;
        let sig3 = hotkey_signature(100, &settings);
        assert_ne!(sig1, sig3);
        assert_ne!(
            hotkey_signature(100, &settings),
            hotkey_signature(200, &settings)
        );
    }

    #[test]
    fn slow_hook_warning_is_thresholded_and_one_shot() {
        let warned = std::sync::atomic::AtomicBool::new(false);
        assert!(slow_hook_warning("keyboard", Duration::from_millis(199), &warned).is_none());
        let message = slow_hook_warning("keyboard", HOOK_CALLBACK_WARN, &warned)
            .expect("the first slow callback warns");
        assert!(message.contains("200 ms"));
        assert!(slow_hook_warning("keyboard", Duration::from_secs(5), &warned).is_none());
    }

    #[test]
    fn group_editor_reserve_measures_the_dock_only_on_the_bottom_edge() {
        // Dock window top at 1000, work-area bottom at 1080, 8 px gap.
        assert_eq!(group_editor_dock_reserve(true, 1000, 1080, 8), Some(88));
        // The reserve never goes negative when the work area already excludes
        // the dock (rcWork bottom above the dock top).
        assert_eq!(group_editor_dock_reserve(true, 1080, 1000, 8), Some(0));
        assert_eq!(group_editor_dock_reserve(false, 1000, 1080, 8), None);
    }

    #[test]
    fn win_key_reveal_debounce_blocks_rapid_spam_and_allows_after_window() {
        let t0 = Instant::now();
        assert!(win_key_reveal_debounce_allowed(None, t0));
        assert!(!win_key_reveal_debounce_allowed(
            Some(t0),
            t0 + Duration::from_millis(60)
        ));
        assert!(win_key_reveal_debounce_allowed(
            Some(t0),
            t0 + Duration::from_millis(120)
        ));
    }

    #[test]
    fn replace_volume_osd_defaults_true_when_island_volume_hud_is_enabled() {
        let mut settings = DockSettings {
            dynamic_island_enable: true,
            ..DockSettings::default()
        };
        settings
            .extra
            .insert("HudVolumeEnabled".to_owned(), serde_json::json!(true));
        assert!(replace_volume_osd_enabled(&settings));

        settings.extra.insert(
            "DynamicIslandReplaceVolumeOsd".to_owned(),
            serde_json::json!(false),
        );
        assert!(!replace_volume_osd_enabled(&settings));

        settings.extra.insert(
            "DynamicIslandReplaceVolumeOsd".to_owned(),
            serde_json::json!("true"),
        );
        settings.dynamic_island_enable = false;
        assert!(!replace_volume_osd_enabled(&settings));
    }

    #[test]
    fn keyboard_hook_is_installed_only_for_an_enabled_consumer() {
        use super::keyboard_hook_required;
        assert!(!keyboard_hook_required(false, false, false, false));
        assert!(keyboard_hook_required(true, false, false, false));
        assert!(keyboard_hook_required(false, true, false, false));
        assert!(keyboard_hook_required(false, false, true, false));
        assert!(keyboard_hook_required(false, false, false, true));
    }

    #[test]
    fn only_a_physical_release_clears_the_matching_win_shortcut() {
        use super::{
            SHOW_DESKTOP_KEY, SHOW_DESKTOP_KEY_LATCH, SHOW_DESKTOP_KEY_SEEN, WIN_SLOT_KEY_LATCH,
            release_win_shortcut,
        };

        SHOW_DESKTOP_KEY_LATCH.set(true);
        SHOW_DESKTOP_KEY_SEEN.set(true);
        let digit = u32::from(b'1');
        let bit = super::layout::win_slot_latch_bit(digit);
        WIN_SLOT_KEY_LATCH.set(bit);
        release_win_shortcut(SHOW_DESKTOP_KEY, true);
        release_win_shortcut(digit, true);
        assert_eq!(WIN_SLOT_KEY_LATCH.get(), bit);
        release_win_shortcut(digit, false);
        assert_eq!(WIN_SLOT_KEY_LATCH.get(), 0);
        assert!(SHOW_DESKTOP_KEY_LATCH.get());
        assert!(SHOW_DESKTOP_KEY_SEEN.get());

        release_win_shortcut(SHOW_DESKTOP_KEY, false);
        assert!(!SHOW_DESKTOP_KEY_LATCH.get());
        assert!(!SHOW_DESKTOP_KEY_SEEN.get());
    }

    #[test]
    fn win_slot_shortcuts_require_taskbar_replacement_and_valid_digits() {
        use super::win_slot_shortcut_index;
        assert_eq!(win_slot_shortcut_index(false, 0x31, 0, false), None);
        assert_eq!(win_slot_shortcut_index(false, 0x39, 0, false), None);
        assert_eq!(win_slot_shortcut_index(true, 0x31, 0, false), Some(0));
        assert_eq!(win_slot_shortcut_index(true, 0x39, 0, false), Some(8));
        // Win+0 is the tenth dock slot, matching the native taskbar.
        assert_eq!(win_slot_shortcut_index(true, 0x30, 0, false), Some(9));
        assert_eq!(win_slot_shortcut_index(false, 0x30, 0, false), None);
        assert_eq!(win_slot_shortcut_index(true, 0x3A, 0, false), None);
        assert_eq!(win_slot_shortcut_index(true, 0x31, -32768, false), None);
        assert_eq!(win_slot_shortcut_index(true, 0x31, 0, true), None);
    }

    #[test]
    fn escape_hook_tracks_drags_across_docks() {
        use super::update_drag_active_docks;
        let mut docks = Vec::new();
        assert!(!update_drag_active_docks(&mut docks, 1, false));
        assert!(update_drag_active_docks(&mut docks, 1, true));
        assert!(update_drag_active_docks(&mut docks, 1, true));
        assert_eq!(docks, vec![1]);
        assert!(update_drag_active_docks(&mut docks, 2, true));
        assert!(update_drag_active_docks(&mut docks, 1, false));
        assert!(!update_drag_active_docks(&mut docks, 2, false));
        assert_eq!(docks, Vec::<usize>::new());
    }

    #[test]
    fn shell_interception_requires_hooks_and_taskbar_replacement() {
        use super::should_start_shell_interception;
        assert!(!should_start_shell_interception(false, false));
        assert!(!should_start_shell_interception(false, true));
        assert!(!should_start_shell_interception(true, false));
        assert!(should_start_shell_interception(true, true));
    }

    #[test]
    fn shell_interception_stops_before_dock_refresh_only_on_permanent_fallback() {
        use crate::taskbar_consent::{TaskbarPhase, after_start};
        use opentaskbar_shell::taskbar::ReplacementStart::{ShellPending, Started, Unavailable};
        use std::cell::Cell;

        for (phase, should_stop) in [
            (after_start(Started, true, 0).0, false),
            (after_start(ShellPending, false, 1).0, false),
            (after_start(Unavailable, true, 0).0, false),
            (after_start(ShellPending, false, 0).0, true),
            (after_start(Unavailable, false, 1).0, true),
            (TaskbarPhase::Kept, true), // Lost recovery while running.
        ] {
            let stopped = Cell::new(false);
            let mut refreshed = false;
            super::dispatch_native_bar_change(
                phase,
                || stopped.set(true),
                || {
                    assert_eq!(stopped.get(), should_stop, "{phase:?}");
                    refreshed = true;
                },
            );
            assert!(refreshed);
        }
    }

    #[test]
    fn startup_never_installs_a_permanent_escape_hook() {
        // Production part only: the full source contains this test's own
        // needle literals, which would seal the assertions.
        let (source, _) = include_str!("run.rs")
            .split_once("mod run_fix_tests {")
            .expect("test module must remain present");
        assert!(!source.contains("sync_escape_hook(true);"));
        assert!(source.contains(
            "sync_keyboard_hook(runtime.hooks && keyboard_hook_required_for(&settings));"
        ));
    }
}
