//! Opt-in Alt+Tab. The hook thread owns the keyboard input window. The dock UI
//! thread owns the overlay, and only a visible session owns GPU resources.
mod accessible;
mod cache;
mod capture;
mod layout;
mod scene;
pub(crate) mod trace;

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use opentaskbar_core::{
    i18n, log,
    settings::{AltTabStyle, AltTabWindowScope, DockSettings},
    wide,
};
use opentaskbar_platform::mouse_hook::MouseHook;
use opentaskbar_shell::tracker::{self, RunningWindow};
use windows::core::{Error, Result};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::{GetMonitorInfoW, MONITORINFO},
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

use cache::{
    CachedPreview, PRE_SHOW_TIMER_SLACK, PRE_SHOW_WAIT, PreviewCache, PreviewKey, RevealDecision,
    evaluate_reveal,
};
use capture::CapturedSnapshot;
use layout::{Move, Spring, select_for_style};
use scene::Scene;

const CLASS: &str = "OpenTaskbarAltTab3D";
const INPUT_CLASS: &str = "OpenTaskbarAltTabInput";
const NAVIGATE: u32 = WM_APP + 1;
const FINISH: u32 = WM_APP + 2;
const FINISH_CANCEL: usize = 0;
const FINISH_SELECT: usize = 1;
const FINISH_ALT_RELEASE: usize = 2;
const ALT_RELEASE_LIMIT: Duration = Duration::from_millis(250);
const RELAY_ALT_UP_TAG: usize = 0x4F54_4152;
const CLOSE_SELECTED: u32 = WM_APP + 3;
const FRAME_READY: u32 = WM_APP + 4;
const RELEASE_INPUT: u32 = WM_APP + 5;
const FRAME: usize = 1;
/// 10ms (`USER_TIMER_MINIMUM`) avoids 15.625ms tick rounding 16ms up to 31.25ms (~32 FPS).
const FRAME_MS: u32 = 10;
const LIVE_CAPTURE_MS: u64 = 40;
const FADE_IN_MS: f32 = 90.0;
/// Liveness re-check cadence while the switcher is open. Enumeration already
/// paid for the initial snapshot; a dead window only has to disappear from the
/// list within a few frames.
const LIVENESS_MS: u64 = 200;

/// Shared across the dedicated keyboard hook thread, WGC callbacks, and the dock UI thread.
static TARGET_HWND: AtomicUsize = AtomicUsize::new(0);
// Releasing Alt can queue FINISH and a new NAVIGATE before the UI thread
// drops the old scene. Only the matching gesture may retire the hook owner.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static NEXT_GESTURE: AtomicUsize = AtomicUsize::new(1);
// The hook tracks physical modifiers; the input window or relay confirms release.
static PHYSICAL_ALT: AtomicU8 = AtomicU8::new(0);
static DELIVERED_ALT_UP: AtomicUsize = AtomicUsize::new(0);
static RELAYED_ALT_UP: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy)]
struct KeyboardClaim {
    gesture: usize,
    hwnd: usize,
    previous: (usize, u32),
    monitor: usize,
    monitor_source: &'static str,
}

// Only scalar HWND/PID/monitor identities cross the hook and UI threads.
// The mutex is never held during a Win32 call or scene operation.
static KEYBOARD_CLAIM: Mutex<Option<KeyboardClaim>> = Mutex::new(None);

#[derive(Clone, Copy)]
struct AltRelease {
    gesture: usize,
    event_time: u32,
    side: u8,
}

impl AltRelease {
    fn matches_message(self, message_time: u32, side: u8, alt_held: u8) -> bool {
        self.gesture != 0 && self.event_time == message_time && self.side == side && alt_held == 0
    }
}

fn alt_release_ready(gesture: usize, delivered: usize, alt_down: bool) -> bool {
    gesture != 0 && delivered == gesture && !alt_down
}
// The hook never waits for the UI thread. A busy foreground handoff can
// prevent focus acquisition, but the hook still owns the new gesture.
static FOREGROUND_TRANSITION: Mutex<()> = Mutex::new(());

fn keyboard_claim(gesture: usize) -> Option<KeyboardClaim> {
    KEYBOARD_CLAIM
        .lock()
        .ok()?
        .filter(|claim| claim.gesture == gesture)
}

fn previous_is_foreground(claim: KeyboardClaim, foreground: usize) -> bool {
    if foreground == 0 || foreground != claim.previous.0 {
        return false;
    }
    let mut pid = 0;
    // SAFETY: a read-only identity query against the observed foreground HWND.
    unsafe {
        GetWindowThreadProcessId(foreground as HWND, &raw mut pid);
    }
    pid != 0 && pid == claim.previous.1
}

fn release_keyboard(gesture: usize) {
    if let Some(claim) = keyboard_claim(gesture) {
        // SAFETY: an asynchronous scalar command to the input window's thread.
        if unsafe { PostMessageW(claim.hwnd as HWND, RELEASE_INPUT, gesture, 0) } == 0 {
            log::warn("Alt+Tab could not queue input window cleanup.");
        }
    }
}

fn retire(gesture: usize) {
    if ACTIVE
        .compare_exchange(gesture, 0, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        trace::end_gesture();
    }
}
static FRAME_NOTIFY_PENDING: AtomicBool = AtomicBool::new(false);

struct HookThread {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

impl HookThread {
    fn start() -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<Result<u32>>(1);
        let join = thread::Builder::new()
            .name("alt-tab-hook".into())
            .spawn(move || {
                // SAFETY: installs a low-level keyboard hook on this dedicated
                // message-only thread so dock UI/GPU work can never cause a
                // Windows LowLevelHooksTimeout that drops Alt+Tab to Explorer.
                unsafe {
                    let instance = GetModuleHandleW(null());
                    crate::ui::register_popup_class(INPUT_CLASS, input_wndproc, instance, 0);
                    let input = CreateWindowExW(
                        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                        wide(INPUT_CLASS).as_ptr(),
                        null(),
                        WS_POPUP,
                        0,
                        0,
                        1,
                        1,
                        null_mut(),
                        null_mut(),
                        instance,
                        null(),
                    );
                    if input.is_null() {
                        let _ = tx.send(Err(Error::from_thread()));
                        return;
                    }
                    INPUT_WINDOW.set(input);
                    let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), instance, 0);
                    if hook.is_null() {
                        let error = Error::from_thread();
                        trace::event(
                            0,
                            "hook-install",
                            &[("ok", "false".to_owned()), ("err", format!("{error}"))],
                        );
                        let _ = tx.send(Err(error));
                        DestroyWindow(input);
                        return;
                    }
                    let mut msg = std::mem::zeroed::<MSG>();
                    // Force message queue creation before publishing the thread ID.
                    PeekMessageW(&raw mut msg, null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
                    // The low-level hook alone owns Alt+Tab. RegisterHotKey is
                    // deliberately not attempted: the shell normally owns the
                    // combination (ERROR_HOTKEY_ALREADY_REGISTERED), and owning
                    // it would prevent the native switcher from handling chords
                    // the input window cannot claim.
                    trace::event(0, "hotkey-register", &[("attempted", "false".to_owned())]);
                    let _ = tx.send(Ok(GetCurrentThreadId()));
                    while GetMessageW(&raw mut msg, null_mut(), 0, 0) > 0 {
                        TranslateMessage(&raw const msg);
                        DispatchMessageW(&raw const msg);
                    }
                    unhook(hook);
                    DestroyWindow(input);
                    if let Ok(mut claim) = KEYBOARD_CLAIM.lock() {
                        *claim = None;
                    }
                }
            })
            .map_err(|_| Error::from_thread())?;
        let thread_id = rx.recv().map_err(|_| Error::from_thread())??;
        Ok(Self {
            thread_id,
            join: Some(join),
        })
    }
}

impl Drop for HookThread {
    fn drop(&mut self) {
        // SAFETY: thread_id is a live Win32 thread with a message queue.
        unsafe {
            PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

thread_local! {
    static TARGET: Cell<HWND> = const { Cell::new(null_mut()) };
    static HOOK_THREAD: RefCell<Option<HookThread>> = const { RefCell::new(None) };
    static MOTION: Cell<bool> = const { Cell::new(false) };
    static STYLE: Cell<AltTabStyle> = const { Cell::new(AltTabStyle::CoverFlow) };
    static WINDOW_SCOPE: Cell<AltTabWindowScope> =
        const { Cell::new(AltTabWindowScope::AllMonitors) };
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    static PENDING: Cell<Option<super::genie::ActivationVisual>> = const { Cell::new(None) };
    /// Track swallowed Tab DOWN by physical/injected source so only its
    /// matching UP is swallowed. Alt DOWN/UP are always passed to Windows.
    static CONSUMED_TAB_DOWN: Cell<u8> = const { Cell::new(0) };
    static INPUT_WINDOW: Cell<HWND> = const { Cell::new(null_mut()) };
    static NATIVE_GESTURE: Cell<usize> = const { Cell::new(0) };
    static RELEASED_GESTURE: Cell<Option<AltRelease>> = const { Cell::new(None) };
    static RELAYED_RELEASE: Cell<Option<AltRelease>> = const { Cell::new(None) };
    static DEFERRED_SELECTION: Cell<usize> = const { Cell::new(0) };
    static DISPATCHING: Cell<bool> = const { Cell::new(false) };
    static DEFERRED: RefCell<VecDeque<(HWND, u32, WPARAM, LPARAM)>> = const { RefCell::new(VecDeque::new()) };
    static PREVIEW_CACHE: RefCell<PreviewCache> = RefCell::new(PreviewCache::new());
    static LOW_MEMORY: Cell<bool> = const { Cell::new(false) };
}

fn notify_frame_ready() {
    if ACTIVE.load(Ordering::Acquire) != 0
        && !FRAME_NOTIFY_PENDING.swap(true, Ordering::AcqRel)
        && !post(FRAME_READY, 0)
    {
        FRAME_NOTIFY_PENDING.store(false, Ordering::Release);
    }
}

fn cache_allowed() -> bool {
    !LOW_MEMORY.get()
}

fn lookup_cached_preview(
    key: PreviewKey,
    current_size: Option<(u32, u32)>,
) -> Option<CachedPreview> {
    if !cache_allowed() {
        return None;
    }
    PREVIEW_CACHE.with(|cell| {
        let Ok(mut cache) = cell.try_borrow_mut() else {
            return None;
        };
        cache.get(key, current_size, Instant::now())
    })
}

fn store_cached_preview(key: PreviewKey, snapshot: CapturedSnapshot) {
    if !cache_allowed() {
        return;
    }
    PREVIEW_CACHE.with(|cell| {
        if let Ok(mut cache) = cell.try_borrow_mut() {
            let _: bool = cache.insert(
                key,
                snapshot.width,
                snapshot.height,
                snapshot.bgra,
                snapshot.source_size,
                Instant::now(),
            );
        }
    });
}

fn evict_cached_preview(key: PreviewKey) {
    PREVIEW_CACHE.with(|cell| {
        if let Ok(mut cache) = cell.try_borrow_mut() {
            cache.remove(key);
        }
    });
}

fn clear_preview_cache() {
    PREVIEW_CACHE.with(|cell| {
        if let Ok(mut cache) = cell.try_borrow_mut() {
            cache.clear();
        }
    });
}

fn clear_pending_activation() {
    PENDING.set(None);
}

fn current_activation_gesture(gesture: usize) -> bool {
    activation_gesture_current(
        gesture,
        ACTIVE.load(Ordering::Acquire),
        NEXT_GESTURE.load(Ordering::Acquire),
    )
}

fn activation_gesture_current(gesture: usize, active: usize, next: usize) -> bool {
    gesture != 0 && active == 0 && next == gesture.wrapping_add(1)
}

fn prepare_preview_cache_for_session(windows: &[RunningWindow]) {
    let mem = capture::system_memory_status();
    let live_keys: HashSet<PreviewKey> = windows
        .iter()
        .filter(|w| w.hwnd != 0)
        .map(|w| PreviewKey::new(w.hwnd, w.pid))
        .collect();
    PREVIEW_CACHE.with(|cell| {
        let Ok(mut cache) = cell.try_borrow_mut() else {
            return;
        };
        if let Some((load_pct, avail_phys)) = mem {
            let under_pressure = cache.handle_memory_pressure(load_pct, avail_phys);
            LOW_MEMORY.set(under_pressure);
            if under_pressure {
                return;
            }
        } else {
            LOW_MEMORY.set(false);
        }
        cache.prune_to_live(&live_keys, Instant::now());
    });
}

pub(super) struct Lifetime;

impl Drop for Lifetime {
    fn drop(&mut self) {
        disable();
    }
}

pub(super) fn sync_enabled(settings: &DockSettings) -> Lifetime {
    apply_settings(settings);
    Lifetime
}

pub(super) fn apply_settings(settings: &DockSettings) {
    if !crate::runtime_mode::hooks_enabled() {
        disable();
        return;
    }
    STYLE.set(settings.alt_tab_style);
    WINDOW_SCOPE.set(settings.alt_tab_window_scope);
    if !settings.enable_3d_alt_tab {
        disable();
        return;
    }
    MOTION.set(super::layout::effective_decorative_motion_enabled(
        settings.animations_enabled,
        settings.focus_mode,
    ));
    if !TARGET.get().is_null() {
        return;
    }
    // SAFETY: the registered class and callback live for the process. The
    // hidden popup and hook are created and destroyed on this message loop.
    unsafe {
        let instance = GetModuleHandleW(null());
        crate::ui::register_popup_class(CLASS, wndproc, instance, 0);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            wide(CLASS).as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            log::warn(format!("Alt+Tab window: {}", Error::from_thread()));
            return;
        }
        TARGET_HWND.store(hwnd as usize, Ordering::Release);
        match HookThread::start() {
            Ok(thread) => {
                TARGET.set(hwnd);
                HOOK_THREAD.with(|slot| *slot.borrow_mut() = Some(thread));
            }
            Err(err) => {
                TARGET_HWND.store(0, Ordering::Release);
                log::warn(format!("Alt+Tab keyboard hook: {err}"));
                DestroyWindow(hwnd);
            }
        }
    }
}

fn unhook(handle: HHOOK) {
    // SAFETY: callers remove each owned hook from storage before releasing it.
    if !handle.is_null() && unsafe { UnhookWindowsHookEx(handle) } == 0 {
        log::warn(format!("Alt+Tab unhook: {}", Error::from_thread()));
    }
}

/// Drops the switcher session, hook and overlay. Also used by the dock on
/// session lock, where the Alt key-up is lost across the secure desktop.
pub(super) fn disable() {
    TARGET_HWND.store(0, Ordering::Release);
    ACTIVE.store(0, Ordering::Release);
    trace::end_gesture();
    clear_pending_activation();
    FRAME_NOTIFY_PENDING.store(false, Ordering::Release);
    clear_preview_cache();
    HOOK_THREAD.with(|slot| drop(slot.borrow_mut().take()));
    PHYSICAL_ALT.store(0, Ordering::Release);
    DELIVERED_ALT_UP.store(0, Ordering::Release);
    RELAYED_ALT_UP.store(0, Ordering::Release);
    let hwnd = TARGET.replace(null_mut());
    if !hwnd.is_null() {
        // COM may pump a settings reload during a draw. In that case the
        // outer dispatch drops the session and destroys the old target.
        if !SESSION.with(|state| {
            let Ok(mut slot) = state.try_borrow_mut() else {
                return false;
            };
            drop(slot.take());
            true
        }) {
            return;
        }
        // SAFETY: the owner thread just removed this HWND from dispatch.
        scene::forget_overlay_engine(hwnd as usize);
        unsafe {
            DestroyWindow(hwnd);
        }
    }
}

fn down(key: u16) -> bool {
    // SAFETY: read-only asynchronous virtual-key query.
    unsafe { GetAsyncKeyState(i32::from(key)) < 0 }
}

fn post(message: u32, value: usize) -> bool {
    post_owned(message, value, ACTIVE.load(Ordering::Acquire))
}

fn post_owned(message: u32, value: usize, gesture: usize) -> bool {
    let hwnd = TARGET_HWND.load(Ordering::Acquire) as HWND;
    // SAFETY: only scalar commands go to our own UI thread.
    gesture != 0
        && ACTIVE.load(Ordering::Acquire) == gesture
        && !hwnd.is_null()
        && unsafe { PostMessageW(hwnd, message, value, gesture as LPARAM) } != 0
}

fn navigation(key: u16, active: bool, flags: u32, shift: bool, blocked: bool) -> Option<u16> {
    if blocked || flags & LLKHF_ALTDOWN == 0 {
        return None;
    }
    match key {
        VK_TAB => Some(if shift { VK_LEFT } else { VK_RIGHT }),
        VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_ESCAPE | VK_RETURN
        | VK_SPACE | VK_DELETE
            if active =>
        {
            Some(key)
        }
        _ => None,
    }
}

fn alt_side(key: u16, flags: u32) -> u8 {
    match key {
        VK_MENU if flags & LLKHF_EXTENDED != 0 => 2,
        VK_LMENU | VK_MENU => 1,
        VK_RMENU => 2,
        _ => 0,
    }
}

fn update_physical_alt(held: u8, key: u16, flags: u32, up: bool) -> (u8, bool) {
    let side = alt_side(key, flags);
    let next = if up { held & !side } else { held | side };
    (next, up && next == 0 && side != 0)
}

fn begin_gesture() -> usize {
    let id = NEXT_GESTURE.fetch_add(1, Ordering::Relaxed).max(1);
    trace::begin_gesture(id);
    id
}

// Focus is useful for delivery of ordinary keyboard messages but the hook
// can own the Alt+Tab chord even when the input window cannot get foreground.
fn claim_keyboard(gesture: usize) -> bool {
    let transition = FOREGROUND_TRANSITION.try_lock().ok();
    if transition.is_none() {
        trace::event(gesture, "keyboard-claim-busy", &[]);
    }
    let input = INPUT_WINDOW.get();
    let previous_claim = KEYBOARD_CLAIM.lock().ok().and_then(|claim| *claim);
    // SAFETY: this thread owns the input popup and queries only Win32 identities.
    let claim = unsafe {
        let foreground = GetForegroundWindow();
        let (previous, monitor, monitor_source) = if foreground == input {
            let Some(old) = previous_claim else {
                return false;
            };
            (old.previous, old.monitor, old.monitor_source)
        } else {
            let mut pid = 0;
            GetWindowThreadProcessId(foreground, &raw mut pid);
            let (monitor, source) = super::switcher_monitor_or_cursor();
            ((foreground as usize, pid), monitor, source)
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let prepared = transition.is_some()
            && GetMonitorInfoW(monitor as _, &raw mut info) != 0
            && SetWindowPos(
                input,
                HWND_TOPMOST,
                info.rcMonitor.left,
                info.rcMonitor.top,
                1,
                1,
                SWP_NOACTIVATE,
            ) != 0;
        if prepared {
            ShowWindow(input, SW_SHOWNOACTIVATE);
        }
        let accepted = prepared && SetForegroundWindow(input) != 0;
        let verified = prepared && GetForegroundWindow() == input;
        if verified && GetFocus() != input {
            SetFocus(input);
        }
        let focused = verified && GetFocus() == input;
        if trace::enabled() {
            let mut fields = trace::foreground_fields();
            fields.extend(trace::input_fields());
            fields.push(("input_hwnd", trace::hex(input as usize)));
            fields.push(("prepared", prepared.to_string()));
            fields.push(("accepted", accepted.to_string()));
            fields.push(("verified", verified.to_string()));
            fields.push(("focused", focused.to_string()));
            trace::event(gesture, "keyboard-claim", &fields);
        }
        if !focused && transition.is_some() {
            ShowWindow(input, SW_HIDE);
        }
        KeyboardClaim {
            gesture,
            hwnd: input as usize,
            previous,
            monitor,
            monitor_source,
        }
    };
    if let Ok(mut slot) = KEYBOARD_CLAIM.lock() {
        *slot = Some(claim);
        return true;
    }
    // SAFETY: the window belongs to this thread.
    if transition.is_some() {
        unsafe {
            ShowWindow(input, SW_HIDE);
        }
    }
    drop(transition);
    false
}

// Relay the user's actual final Alt release through our process when the
// input HWND could not acquire focus. Only consume the physical event if
// Windows accepts its replacement. Never synthesize an additional Alt press.
fn alt_release_input(event: &KBDLLHOOKSTRUCT) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: event.vkCode as u16,
                wScan: event.scanCode as u16,
                dwFlags: KEYEVENTF_KEYUP
                    | if event.flags & LLKHF_EXTENDED != 0 {
                        KEYEVENTF_EXTENDEDKEY
                    } else {
                        0
                    },
                time: event.time,
                dwExtraInfo: RELAY_ALT_UP_TAG,
            },
        },
    }
}

fn relay_alt_release(event: &KBDLLHOOKSTRUCT, release: AltRelease) -> bool {
    RELAYED_RELEASE.set(Some(release));
    let input = alt_release_input(event);
    // SAFETY: the initialized INPUT replaces precisely the key-up that the
    // hook is processing. SendInput copies the record before returning.
    let accepted = unsafe { SendInput(1, &raw const input, size_of::<INPUT>() as i32) } == 1;
    // Our hook observes the injected event reentrantly. If another hook
    // rejects it or delivery is unconfirmed, do not swallow the real key-up.
    let confirmed = accepted && RELAYED_ALT_UP.load(Ordering::Acquire) == release.gesture;
    if !confirmed {
        RELAYED_RELEASE.set(None);
        log::warn(
            "Alt+Tab could not confirm the relayed Alt release; forwarding the original input.",
        );
    }
    trace::event(
        release.gesture,
        "alt-up-relay",
        &[
            ("accepted", accepted.to_string()),
            ("confirmed", confirmed.to_string()),
        ],
    );
    confirmed
}

unsafe extern "system" fn input_wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == RELEASE_INPUT {
        clear_keyboard(hwnd, w);
        return 0;
    }
    if matches!(msg, WM_KEYUP | WM_SYSKEYUP) && matches!(w as u16, VK_MENU | VK_LMENU | VK_RMENU) {
        // SAFETY: the keyboard message was retrieved by this thread. Win32
        // defines KBDLLHOOKSTRUCT.time as the corresponding message time.
        let message_time = unsafe { GetMessageTime() } as u32;
        // Bit 24 of the keyboard message lParam is the extended-key flag.
        let side = alt_side(
            w as u16,
            if l & (1 << 24) != 0 {
                LLKHF_EXTENDED
            } else {
                0
            },
        );
        if let Some(release) = RELEASED_GESTURE.get()
            && release.matches_message(message_time, side, PHYSICAL_ALT.load(Ordering::Acquire))
        {
            RELEASED_GESTURE.set(None);
            DELIVERED_ALT_UP.store(release.gesture, Ordering::Release);
            if trace::enabled() {
                let mut fields = trace::input_fields();
                fields.push(("message_time", message_time.to_string()));
                trace::event(release.gesture, "alt-up-delivered", &fields);
            }
        }
        return 0;
    }
    if msg == WM_SYSCOMMAND && w & 0xfff0 == SC_KEYMENU as usize {
        return 0;
    }
    // SAFETY: delegate unhandled input window messages to the native procedure.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

fn clear_keyboard(hwnd: HWND, gesture: usize) {
    let clear = if let Ok(mut slot) = KEYBOARD_CLAIM.lock() {
        if slot.is_some_and(|claim| claim.gesture == gesture) {
            *slot = None;
            true
        } else {
            false
        }
    } else {
        false
    };
    if clear {
        // SAFETY: the matching input window still belongs to this thread.
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

unsafe extern "system" fn keyboard(code: i32, msg: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && data != 0 {
        // SAFETY: WH_KEYBOARD_LL supplies this struct for HC_ACTION only.
        let event = unsafe { &*(data as *const KBDLLHOOKSTRUCT) };
        let key = event.vkCode as u16;
        let gesture = ACTIVE.load(Ordering::Acquire);
        let active = gesture != 0;
        let trace_gesture = if active {
            gesture
        } else {
            NATIVE_GESTURE.get()
        };
        let alt = event.flags & LLKHF_ALTDOWN != 0;
        let up = event.flags & LLKHF_UP != 0;
        let is_menu = matches!(key, VK_LMENU | VK_RMENU | VK_MENU);
        if is_menu
            && up
            && event.flags & LLKHF_INJECTED != 0
            && event.dwExtraInfo == RELAY_ALT_UP_TAG
            && let Some(release) = RELAYED_RELEASE.get()
            && release.matches_message(
                event.time,
                alt_side(key, event.flags),
                PHYSICAL_ALT.load(Ordering::Acquire),
            )
        {
            RELAYED_RELEASE.set(None);
            // SAFETY: this is the replacement for the user's original release.
            let next = unsafe { CallNextHookEx(null_mut(), code, msg, data) };
            if next == 0 {
                RELAYED_ALT_UP.store(release.gesture, Ordering::Release);
                DELIVERED_ALT_UP.store(release.gesture, Ordering::Release);
                trace::event(
                    release.gesture,
                    "alt-up-relayed",
                    &[("event_time", event.time.to_string())],
                );
            }
            return next;
        }
        let alt_released = if is_menu && event.flags & LLKHF_INJECTED == 0 {
            let (next, released) =
                update_physical_alt(PHYSICAL_ALT.load(Ordering::Acquire), key, event.flags, up);
            PHYSICAL_ALT.store(next, Ordering::Release);
            released
        } else {
            false
        };
        let tab_source = if event.flags & LLKHF_INJECTED != 0 {
            2
        } else {
            1
        };
        let tab_count = if trace::enabled() && !up && key == VK_TAB {
            trace::tab_event()
        } else {
            0
        };
        if !up && is_menu && trace::enabled() {
            let mut fields = trace::input_fields();
            fields.push(("owner", gesture.to_string()));
            trace::event(gesture, "alt-down", &fields);
        }
        if tab_count != 0 && tab_count <= trace::MAX_LOGGED_TABS {
            let mut fields = trace::input_fields();
            fields.push(("owner", gesture.to_string()));
            fields.push(("count", tab_count.to_string()));
            fields.push(("shift", down(VK_SHIFT).to_string()));
            fields.push((
                "blocked",
                (down(VK_CONTROL) || down(VK_LWIN) || down(VK_RWIN)).to_string(),
            ));
            fields.push((
                "injected",
                u8::from(event.flags & LLKHF_INJECTED != 0).to_string(),
            ));
            trace::event(trace_gesture, "tab", &fields);
        }
        if up {
            if key == VK_TAB && CONSUMED_TAB_DOWN.with(|slot| slot.get() & tab_source != 0) {
                CONSUMED_TAB_DOWN.with(|slot| slot.set(slot.get() & !tab_source));
                // Our switcher consumed this source's Tab DOWN; Windows must
                // not see an unmatched Tab UP after the gesture finishes.
                return 1;
            }
            if alt_released {
                let native_gesture = NATIVE_GESTURE.replace(0);
                DEFERRED_SELECTION.set(0);
                let relayed = if active {
                    let release = AltRelease {
                        gesture,
                        event_time: event.time,
                        side: alt_side(key, event.flags),
                    };
                    // SAFETY: query the current foreground without changing it.
                    let foreground = unsafe { GetForegroundWindow() } as usize;
                    if let Some(claim) = keyboard_claim(gesture) {
                        if foreground == claim.hwnd {
                            RELEASED_GESTURE.set(Some(release));
                            false
                        } else {
                            previous_is_foreground(claim, foreground)
                                && relay_alt_release(event, release)
                        }
                    } else {
                        false
                    }
                } else {
                    false
                };
                // The original is forwarded if no replacement was accepted.
                // The input state is separately checked before committing.
                let next = if relayed {
                    1
                } else {
                    unsafe { CallNextHookEx(null_mut(), code, msg, data) }
                };
                let finished = active && post_owned(FINISH, FINISH_ALT_RELEASE, gesture);
                if trace::enabled() {
                    let mut fields = trace::input_fields();
                    fields.push(("owner", gesture.to_string()));
                    fields.push(("tabs", trace::tab_events().to_string()));
                    fields.push(("finish_posted", finished.to_string()));
                    fields.push(("relayed", relayed.to_string()));
                    fields.push((
                        "physical_alt",
                        PHYSICAL_ALT.load(Ordering::Acquire).to_string(),
                    ));
                    fields.push(("hook_next", next.to_string()));
                    fields.push(("flags", format!("{:#x}", event.flags)));
                    fields.push(("vk", key.to_string()));
                    fields.push(("event_time", event.time.to_string()));
                    trace::event(trace_gesture, "alt-up", &fields);
                }
                if native_gesture != 0 {
                    trace::end_gesture();
                }
                if active {
                    retire(gesture);
                    if !finished {
                        log::warn("Alt+Tab could not queue the release command.");
                        release_keyboard(gesture);
                    }
                }
                return next;
            }
        } else if active && alt && key == VK_TAB {
            // Ownership starts at the first accepted Tab, before scene creation.
            // Never let a modified repeat open the native switcher on top.
            let direction = if down(VK_SHIFT) { VK_LEFT } else { VK_RIGHT };
            if DEFERRED_SELECTION.get() == gesture {
                CONSUMED_TAB_DOWN.with(|slot| slot.set(slot.get() | tab_source));
                return 1;
            }
            let posted = post(NAVIGATE, usize::from(direction));
            if tab_count != 0 && tab_count <= trace::MAX_LOGGED_TABS {
                trace::event(
                    gesture,
                    "tab-consume",
                    &[
                        ("posted", posted.to_string()),
                        ("dir", direction.to_string()),
                    ],
                );
            }
            if !posted {
                // Nothing was queued: do not consume the press (and its
                // key-up). Let the native switcher handle this Tab instead of
                // silently losing it.
                log::warn("Alt+Tab navigation could not be queued; passing Tab to Windows.");
                return unsafe { CallNextHookEx(null_mut(), code, msg, data) };
            }
            CONSUMED_TAB_DOWN.with(|slot| slot.set(slot.get() | tab_source));
            return 1;
        } else if event.flags & LLKHF_INJECTED == 0
            && alt
            && (active || key == VK_TAB)
            && NATIVE_GESTURE.get() == 0
        {
            let blocked = down(VK_CONTROL) || down(VK_LWIN) || down(VK_RWIN);
            let action = if active && key == VK_F4 && !blocked {
                Some(VK_F4)
            } else {
                navigation(key, active, event.flags, down(VK_SHIFT), blocked)
            };
            if let Some(action) = action {
                let (cmd, param) = match action {
                    VK_ESCAPE => (FINISH, FINISH_CANCEL),
                    VK_RETURN | VK_SPACE => (FINISH, FINISH_SELECT),
                    VK_DELETE | VK_F4 => (CLOSE_SELECTED, 0),
                    _ => (NAVIGATE, usize::from(action)),
                };
                let owner = if active { gesture } else { begin_gesture() };
                if active
                    && cmd == FINISH
                    && param == FINISH_SELECT
                    && keyboard_claim(owner).is_some_and(
                        |claim| unsafe { GetForegroundWindow() } as usize != claim.hwnd,
                    )
                {
                    DEFERRED_SELECTION.set(owner);
                    trace::event(owner, "keyboard-selection-awaits-alt-up", &[]);
                    return 1;
                }
                if active && DEFERRED_SELECTION.get() == owner && cmd != FINISH {
                    return 1;
                }
                if !active && trace::enabled() {
                    let mut fields = trace::foreground_fields();
                    fields.push(("via", "hook".to_owned()));
                    fields.push(("key", action.to_string()));
                    trace::event(owner, "gesture-begin", &fields);
                }
                if !active {
                    // A hung dock UI cannot show the switcher. The native one
                    // must get the chord before the input window takes focus.
                    if super::run::window_hangs(TARGET_HWND.load(Ordering::Acquire))
                        || !claim_keyboard(owner)
                        || NEXT_GESTURE.load(Ordering::Acquire) != owner.wrapping_add(1)
                    {
                        clear_keyboard(INPUT_WINDOW.get(), owner);
                        log::warn("Alt+Tab could not initialize the keyboard gesture.");
                        trace::event(owner, "native-gesture", &[]);
                        NATIVE_GESTURE.set(owner);
                        CONSUMED_TAB_DOWN.with(|slot| slot.set(slot.get() & !tab_source));
                        trace::end_gesture();
                        // SAFETY: the original Tab and its release go to Windows.
                        return unsafe { CallNextHookEx(null_mut(), code, msg, data) };
                    }
                    // Publish the gesture only after its input snapshot is available.
                    ACTIVE.store(owner, Ordering::Release);
                }
                if post(cmd, param) {
                    if key == VK_TAB {
                        CONSUMED_TAB_DOWN.with(|slot| slot.set(slot.get() | tab_source));
                    }
                    if cmd == FINISH {
                        trace::event(
                            owner,
                            "finish-posted",
                            &[("commit", u8::from(param == FINISH_SELECT).to_string())],
                        );
                        retire(owner);
                    }
                    return 1;
                }
                if !active {
                    retire(owner);
                    clear_keyboard(INPUT_WINDOW.get(), owner);
                    NATIVE_GESTURE.set(owner);
                    trace::event(
                        owner,
                        "native-gesture",
                        &[("reason", "post-failed".to_owned())],
                    );
                }
            } else if active
                && !matches!(
                    key,
                    VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_MENU | VK_LMENU | VK_RMENU
                )
                && post(FINISH, FINISH_CANCEL)
            {
                trace::event(gesture, "finish-posted", &[("commit", "0".to_owned())]);
                retire(gesture);
            }
        }
    }
    // A new Tab DOWN passed through is not owned by us; an earlier lost UP
    // must not cause this new gesture's release to be swallowed.
    if code == HC_ACTION as i32 && data != 0 {
        let event = unsafe { &*(data as *const KBDLLHOOKSTRUCT) };
        if event.vkCode as u16 == VK_TAB && event.flags & LLKHF_UP == 0 {
            let bit = if event.flags & LLKHF_INJECTED != 0 {
                2
            } else {
                1
            };
            CONSUMED_TAB_DOWN.with(|slot| slot.set(slot.get() & !bit));
        }
    }
    // SAFETY: Alt (including its release) and unrelated shortcuts always pass through.
    unsafe { CallNextHookEx(null_mut(), code, msg, data) }
}

unsafe extern "system" fn wheel(code: i32, msg: WPARAM, data: LPARAM) -> LRESULT {
    // Wheel routing must also work before the popup acquires foreground.
    if code == HC_ACTION as i32
        && msg as u32 == WM_MOUSEWHEEL
        && data != 0
        && ACTIVE.load(Ordering::Acquire) != 0
    {
        // SAFETY: WH_MOUSE_LL provides MSLLHOOKSTRUCT for the callback duration.
        let delta = unsafe { (*(data as *const MSLLHOOKSTRUCT)).mouseData >> 16 } as i16;
        if delta != 0
            && post(
                NAVIGATE,
                usize::from(if delta > 0 { VK_LEFT } else { VK_RIGHT }),
            )
        {
            return 1;
        }
    }
    // SAFETY: chain all other mouse events without modifying them.
    unsafe { CallNextHookEx(null_mut(), code, msg, data) }
}

struct Session {
    gesture: usize,
    trace_id: u64,
    hwnd: HWND,
    keyboard: KeyboardClaim,
    alt_release: Option<Instant>,
    monitor: usize,
    style: AltTabStyle,
    is_dark: bool,
    windows: Vec<RunningWindow>,
    selected: usize,
    pressed_close: Option<(usize, u32)>,
    last_mouse_pos: Option<(i16, i16)>,
    pending_closes: Vec<((usize, u32), Instant)>,
    scene: Option<Scene>,
    revealed: bool,
    reveal_started: Option<Instant>,
    spring: Spring,
    last: Instant,
    next_capture: Instant,
    next_liveness: Instant,
    shown_at: Option<Instant>,
    fade_done: bool,
    wheel: Option<MouseHook>,
    accessible: accessible::Selection,
}

impl Drop for Session {
    fn drop(&mut self) {
        retire(self.gesture);
        release_keyboard(self.gesture);
        FRAME_NOTIFY_PENDING.store(false, Ordering::Release);
        self.wheel = None;
        // SAFETY: the owning popup is destroyed only after the session ends.
        unsafe {
            KillTimer(self.hwnd, FRAME);
        }
        if trace::enabled() {
            let mut fields = trace::foreground_fields();
            fields.push(("phase", "before".to_owned()));
            fields.push(("revealed", self.revealed.to_string()));
            trace::event(self.gesture, "overlay-hide", &fields);
        }
        // SAFETY: same owning thread as the popup above.
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
        }
        if trace::enabled() {
            let mut fields = trace::foreground_fields();
            fields.push(("phase", "after".to_owned()));
            trace::event(self.gesture, "overlay-hide", &fields);
        }
        if self.trace_id != 0 {
            trace::end_session(self.trace_id);
        }
    }
}

impl Session {
    fn start(hwnd: HWND, step: Move, gesture: usize) -> Option<Self> {
        let keyboard = keyboard_claim(gesture)?;
        let style = STYLE.get();
        let monitor = keyboard.monitor;
        let monitor_source = keyboard.monitor_source;
        let mut windows = tracker::enumerate_windows();
        if WINDOW_SCOPE.get() == AltTabWindowScope::CurrentMonitorOnly && monitor != 0 {
            // Keep the same MonitorFromWindow policy used by dock ownership so
            // Alt+Tab, running indicators, previews, and app slots agree about
            // a window that straddles two displays.
            windows.retain(|window| {
                crate::platform::win32::is_window_on_monitor(window.hwnd, monitor)
            });
        }
        // The desktop entry remains available when this display has no
        // application windows, so the intercepted Alt+Tab still has a scene.
        if style.uses_live_capture() && !windows.is_empty() {
            prepare_preview_cache_for_session(&windows);
        }
        windows.push(RunningWindow {
            hwnd: 0,
            pid: 0,
            title: i18n::t(i18n::Key::Desktop).into(),
            exe_path: "".into(),
            aumid: "".into(),
            is_foreground: false,
        });
        let current = windows
            .iter()
            .position(|w| (w.hwnd, w.pid) == keyboard.previous)
            .or_else(|| {
                // A modal popup can be foreground while only its owner is listed.
                // SAFETY: read-only HWND queries, no input queue attachment.
                let owner =
                    unsafe { GetAncestor(keyboard.previous.0 as HWND, GA_ROOTOWNER) } as usize;
                windows.iter().position(|w| owner != 0 && w.hwnd == owner)
            });
        let Some(selected) = select_for_style(style, windows.len(), current, step, 1) else {
            trace::event(gesture, "session-none", &[]);
            return None;
        };
        let now = Instant::now();
        let is_dark = opentaskbar_design::theme::ThemeManager::effective_theme()
            == opentaskbar_core::settings::AppTheme::Dark;
        let trace_id = if trace::enabled() {
            trace::next_session()
        } else {
            0
        };
        if trace::enabled() {
            let mut fields = trace::foreground_fields();
            fields.extend(trace::input_fields());
            fields.push(("overlay", trace::hex(hwnd as usize)));
            fields.push(("mon", trace::hex(monitor)));
            fields.push((
                "mon_primary",
                u8::from(monitor == trace::primary_monitor()).to_string(),
            ));
            fields.push(("mon_source", monitor_source.to_owned()));
            fields.push(("docks", trace::dock_topology()));
            fields.push(("dock_on_mon", trace::hex(trace::dock_on_monitor(monitor))));
            fields.push(("windows", windows.len().to_string()));
            fields.push(("selected", selected.to_string()));
            fields.push(("style", format!("{style:?}")));
            trace::event(gesture, "session-start", &fields);
        }
        let session = Self {
            gesture,
            trace_id,
            hwnd,
            keyboard,
            alt_release: None,
            monitor,
            style,
            is_dark,
            windows,
            selected,
            pressed_close: None,
            last_mouse_pos: None,
            pending_closes: Vec::new(),
            scene: None,
            revealed: false,
            reveal_started: None,
            spring: Spring::default(),
            last: now,
            next_capture: now,
            next_liveness: now,
            shown_at: None,
            fade_done: false,
            wheel: None,
            accessible: accessible::Selection::default(),
        };
        // A fast tap can commit straight from the snapshot, before allocating surfaces.
        if let Err(error) = session.timer(10) {
            // Alt-up can still commit the selection without an overlay.
            log::warn(format!(
                "Alt+Tab could not schedule its first frame: {error}"
            ));
        }
        Some(session)
    }

    fn timer(&self, ms: u32) -> Result<()> {
        // SAFETY: the zero-callback timer posts WM_TIMER to our popup only.
        if unsafe { SetTimer(self.hwnd, FRAME, ms, None) } == 0 {
            return Err(Error::from_thread());
        }
        Ok(())
    }

    fn prepare_scene(&mut self) -> Result<()> {
        let monitor = self.monitor;
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: initialized output and a live, hidden, non-activating popup.
        unsafe {
            if GetMonitorInfoW(monitor as _, &raw mut info) == 0 {
                return Err(Error::from_thread());
            }
            let r = info.rcMonitor;
            let (width, height) = (r.right - r.left, r.bottom - r.top);
            if SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                r.left,
                r.top,
                width,
                height,
                SWP_NOACTIVATE,
            ) == 0
            {
                return Err(Error::from_thread());
            }
            let mut scene = Scene::new(
                self.hwnd as usize,
                width as f32,
                height as f32,
                &self.windows,
                self.style,
                self.is_dark,
            )?;
            scene.focus(self.selected, &self.windows[self.selected])?;
            scene.arrange(self.selected, 0.0)?;
            // Start live capture for the focused window and visible side cards while hidden.
            if self.style.uses_live_capture() {
                drop(scene.refresh(&self.windows, self.selected, false, false, cache_allowed()));
            }
            self.scene = Some(scene);
        }
        self.reveal_started = Some(Instant::now());
        let _: bool = self.try_reveal(Duration::ZERO)?;
        Ok(())
    }

    fn try_reveal(&mut self, elapsed: Duration) -> Result<bool> {
        if self.revealed {
            return Ok(true);
        }
        let Some(scene) = &self.scene else {
            return Ok(false);
        };
        let decision = evaluate_reveal(scene.readiness(self.selected), elapsed, PRE_SHOW_WAIT);
        if matches!(
            decision,
            RevealDecision::RevealReady | RevealDecision::RevealTimeout
        ) {
            self.reveal_now()?;
            return Ok(true);
        }
        Ok(false)
    }

    fn reveal_now(&mut self) -> Result<()> {
        if self.revealed {
            return Ok(());
        }
        self.revealed = true;
        self.reveal_started = None;
        let now = Instant::now();
        self.last = now;
        self.next_capture = now + Duration::from_millis(LIVE_CAPTURE_MS);
        if let Some(scene) = &self.scene {
            if MOTION.get() {
                scene.set_root_opacity(0.0)?;
                self.shown_at = Some(now);
                self.fade_done = false;
            } else {
                scene.set_root_opacity(1.0)?;
                self.fade_done = true;
            }
        }
        if trace::enabled() {
            let mut fields = trace::foreground_fields();
            fields.extend(trace::input_fields());
            fields.extend(trace::overlay_fields());
            trace::event(self.gesture, "overlay-reveal", &fields);
        }
        self.wheel = MouseHook::start("alt-tab-wheel-hook", wheel)
            .inspect_err(|error| log::warn(format!("Alt+Tab wheel hook: {error}")))
            .ok();
        // SAFETY: reveals the prepared popup without activating it.
        unsafe {
            ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        self.sync_accessible();
        if trace::enabled() {
            let mut fields = trace::foreground_fields();
            fields.extend(trace::overlay_fields());
            trace::event(self.gesture, "overlay-shown", &fields);
        }
        Ok(())
    }

    fn on_frame_ready(&mut self) -> Result<()> {
        if !self.style.uses_live_capture() {
            return Ok(());
        }
        let animating = self.revealed && self.spring.offset.abs() > 0.05;
        let crossfade = self.revealed && MOTION.get();
        let Some(scene) = &mut self.scene else {
            return Ok(());
        };
        scene.refresh(
            &self.windows,
            self.selected,
            animating,
            crossfade,
            cache_allowed(),
        )?;
        if !self.revealed {
            let elapsed = self
                .reveal_started
                .map_or(PRE_SHOW_WAIT, |started| started.elapsed());
            if self.try_reveal(elapsed)? {
                self.timer(FRAME_MS)?;
            }
        }
        Ok(())
    }

    fn navigate(&mut self, step: Move) -> Result<()> {
        let grid_cols = self.scene.as_ref().map_or(1, |s| s.layout.grid_cols);
        let Some(next) = select_for_style(
            self.style,
            self.windows.len(),
            Some(self.selected),
            step,
            grid_cols,
        ) else {
            return Ok(());
        };
        if next == self.selected {
            return Ok(());
        }
        self.selected = next;
        if trace::enabled() {
            let window = &self.windows[next];
            let mut fields = trace::window_fields(window.hwnd);
            fields.push(("selected", next.to_string()));
            fields.push(("hwnd", trace::hex(window.hwnd)));
            fields.push(("pid", window.pid.to_string()));
            trace::event(self.gesture, "navigate", &fields);
        }
        let revealed = self.revealed;
        if let Some(scene) = &mut self.scene {
            if revealed && MOTION.get() {
                self.spring.shift(step);
            }
            self.last = Instant::now();
            self.next_capture = self.last;
            scene.focus(next, &self.windows[next])?;
            scene.arrange(next, self.spring.offset)?;
            if !revealed && self.style.uses_live_capture() {
                drop(scene.refresh(&self.windows, self.selected, false, false, cache_allowed()));
            }
        }
        if !self.revealed && self.scene.is_some() {
            let elapsed = self
                .reveal_started
                .map_or(PRE_SHOW_WAIT, |started| started.elapsed());
            let _: bool = self.try_reveal(elapsed)?;
        }
        if self.scene.is_some() {
            self.timer(FRAME_MS)?;
        }
        self.sync_accessible();
        Ok(())
    }

    fn sync_accessible(&mut self) {
        let caption = self.scene.as_ref().and_then(Scene::caption_bounds);
        if self.revealed
            && let Some(rect) = caption
            && let Some(window) = self.windows.get(self.selected)
        {
            self.accessible
                .sync(self.hwnd, (window.hwnd, window.pid), &window.title, rect);
        } else {
            self.accessible.clear();
        }
    }

    /// The HWND/PID pair of the selected entry, used to keep the same window
    /// selected when the list is rebuilt.
    fn selected_key(&self) -> Option<(usize, u32)> {
        self.windows
            .get(self.selected)
            .map(|window| (window.hwnd, window.pid))
    }

    /// Drops entries whose HWND was destroyed or recycled by another process,
    /// keeping the session, the selected window and the overlay alive.
    /// Returns true when no entries remain and the session must end.
    fn prune_closed(&mut self) -> Result<bool> {
        let now = Instant::now();
        if now < self.next_liveness {
            return Ok(false);
        }
        self.next_liveness = now + Duration::from_millis(LIVENESS_MS);
        let selected = self.selected_key();
        let previous_index = self.selected;
        let mut next_index = 0;
        let mut index = 0;
        let mut removed = Vec::new();
        self.windows.retain(|window| {
            let alive = window.hwnd == 0 || capture::live(window);
            if alive && index < previous_index {
                next_index += 1;
            }
            index += 1;
            if !alive {
                removed.push(PreviewKey::new(window.hwnd, window.pid));
            }
            alive
        });
        let mut close_unconfirmed = false;
        self.pending_closes.retain(|&((hwnd, pid), deadline)| {
            if !self
                .windows
                .iter()
                .any(|window| window.hwnd == hwnd && window.pid == pid)
            {
                return false;
            }
            if now < deadline {
                return true;
            }
            // A disabled owner commonly has a save or confirmation dialog.
            // Leave that decision to the user and never issue a second close.
            close_unconfirmed |= unsafe { IsWindowEnabled(hwnd as HWND) } != 0;
            false
        });
        if close_unconfirmed {
            super::tray::show_action_error(0, i18n::t(i18n::Key::WindowCloseStillOpen));
        }
        if removed.is_empty() {
            return Ok(false);
        }
        for key in removed {
            evict_cached_preview(key);
        }
        if !self.windows.is_empty() {
            self.selected = (0..self.windows.len())
                .map(|offset| (next_index + offset) % self.windows.len())
                .find(|&index| self.windows[index].hwnd != 0)
                .unwrap_or(0);
        }
        self.after_windows_removed(selected)
    }

    /// Restores the selection after entries were removed and rebuilds the scene.
    /// End the session once no application windows remain.
    fn after_windows_removed(&mut self, selected: Option<(usize, u32)>) -> Result<bool> {
        if !self.windows.iter().any(|window| window.hwnd != 0) {
            return Ok(true);
        }
        self.selected = selected
            .and_then(|(hwnd, pid)| {
                self.windows
                    .iter()
                    .position(|window| window.hwnd == hwnd && window.pid == pid)
            })
            .unwrap_or_else(|| self.selected.min(self.windows.len() - 1));
        self.spring = Spring::default();
        if let Err(error) = self.rebuild_scene() {
            // A closing capture can invalidate DComp resources. The next
            // session tick recreates the scene without ending the switcher.
            log::warn(format!("Alt+Tab scene refresh: {error}"));
            self.scene = None;
        }
        self.sync_accessible();
        Ok(false)
    }

    /// Recreates the DComp scene for the current window list. A no-op before
    /// the scene exists: the next tick builds it from the updated list.
    fn rebuild_scene(&mut self) -> Result<()> {
        if self.scene.is_none() {
            return Ok(());
        }
        // DirectComposition permits one target per HWND and layer. Release
        // the old target before creating the replacement for this HWND.
        drop(self.scene.take());
        let monitor = self.monitor;
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: initialized output buffer for monitor query.
        unsafe {
            if GetMonitorInfoW(monitor as _, &raw mut info) == 0 {
                return Err(Error::from_thread());
            }
            let r = info.rcMonitor;
            let (width, height) = (r.right - r.left, r.bottom - r.top);
            let mut scene = Scene::new(
                self.hwnd as usize,
                width as f32,
                height as f32,
                &self.windows,
                self.style,
                self.is_dark,
            )?;
            scene.focus(self.selected, &self.windows[self.selected])?;
            scene.arrange(self.selected, 0.0)?;
            if self.style.uses_live_capture() {
                drop(scene.refresh(&self.windows, self.selected, false, false, cache_allowed()));
            }
            self.scene = Some(scene);
        }
        Ok(())
    }

    /// Request a graceful close. Applications may refuse or show a save
    /// dialog, so remove the card only after its HWND actually disappears.
    fn close_window(&mut self, index: usize) -> Result<bool> {
        let Some(window) = self.windows.get(index) else {
            return Ok(false);
        };
        if window.hwnd == 0 {
            // The Desktop entry cannot be closed.
            return Ok(false);
        }
        let key = (window.hwnd, window.pid);
        if self
            .pending_closes
            .iter()
            .any(|(pending, _)| *pending == key)
        {
            return Ok(false);
        }
        if capture::live(window) {
            // Verified HWND/PID close: a recycled handle never receives WM_CLOSE.
            match tracker::request_window_close(window.hwnd, window.pid) {
                Ok(()) => self
                    .pending_closes
                    .push((key, Instant::now() + Duration::from_secs(3))),
                Err(tracker::WindowCloseRequestError::StaleWindow) => {}
                Err(tracker::WindowCloseRequestError::MessageRejected(error)) => {
                    log::warn(format!("Alt+Tab close message rejected (Win32 {error})."));
                    let (hwnd, pid) = (window.hwnd, window.pid);
                    let message = i18n::t(i18n::Key::WindowCloseStillOpen);
                    let worker_message = message;
                    // UI Automation can block on an external provider. Keep the switcher
                    // responsive and leave the card in place until liveness confirms closure.
                    if let Err(error) = thread::Builder::new()
                        .name("alt-tab-window-close".into())
                        .spawn(move || {
                            if !crate::platform::win32_helpers::close_window_via_uia(hwnd, pid)
                                && tracker::window_identity_matches(hwnd, pid)
                            {
                                super::tray::show_action_error(0, worker_message);
                            }
                        })
                    {
                        log::warn(format!("Could not start Alt+Tab close worker: {error}"));
                        super::tray::show_action_error(0, message);
                    }
                }
            }
        }
        self.next_liveness = Instant::now();
        self.prune_closed()
    }

    fn tick(&mut self) -> Result<()> {
        if self.scene.is_none() {
            self.prepare_scene()?;
            return self.timer(FRAME_MS);
        }
        if !self.revealed {
            if let Some(scene) = &mut self.scene
                && self.style.uses_live_capture()
            {
                scene.refresh(&self.windows, self.selected, false, false, cache_allowed())?;
            }
            let elapsed = self
                .reveal_started
                .map_or(PRE_SHOW_WAIT, |started| started.elapsed())
                .saturating_add(PRE_SHOW_TIMER_SLACK);
            let _: bool = self.try_reveal(elapsed)?;
            return self.timer(FRAME_MS);
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32();
        self.last = now;
        let mut has_pending = false;
        if let Some(scene) = &mut self.scene {
            if !self.fade_done
                && let Some(shown_at) = self.shown_at
            {
                let t = (shown_at.elapsed().as_secs_f32() * 1000.0 / FADE_IN_MS).clamp(0.0, 1.0);
                let eased = 1.0 - (1.0 - t).powi(3);
                scene.set_root_opacity(eased)?;
                if t >= 1.0 {
                    self.fade_done = true;
                }
            }
            if self.spring.offset != 0.0 {
                self.spring.tick(dt);
                scene.arrange(self.selected, self.spring.offset)?;
            }
            let animating = self.spring.offset.abs() > 0.05;
            has_pending = scene.has_pending_previews();
            if self.style.uses_live_capture() && (has_pending || now >= self.next_capture) {
                scene.refresh(
                    &self.windows,
                    self.selected,
                    animating,
                    MOTION.get(),
                    cache_allowed(),
                )?;
                self.next_capture = now + Duration::from_millis(LIVE_CAPTURE_MS);
                has_pending = scene.has_pending_previews();
            }
        }
        let idle_ms = if self.style.uses_live_capture() {
            LIVE_CAPTURE_MS as u32
        } else {
            100
        };
        let needs_fast_tick = self.spring.offset != 0.0 || !self.fade_done || has_pending;
        self.timer(if needs_fast_tick { FRAME_MS } else { idle_ms })
    }

    fn hit(&self, x: f32, y: f32) -> Option<usize> {
        let scene = self.scene.as_ref()?;
        scene.hit(self.windows.len(), self.selected, x, y)
    }

    fn hit_close(&self, x: f32, y: f32) -> Option<usize> {
        let scene = self.scene.as_ref()?;
        scene.hit_close(self.selected, x, y)
    }
}

enum SessionAction {
    Cancel,
    Activate {
        hwnd: usize,
        pid: u32,
        keyboard: bool,
    },
    ShowDesktop {
        monitor: usize,
        keyboard: bool,
    },
}

fn handle(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    slot: &mut Option<Session>,
) -> Result<Option<SessionAction>> {
    if matches!(msg, NAVIGATE | FINISH | CLOSE_SELECTED)
        && slot
            .as_ref()
            .is_some_and(|session| session.gesture != l as usize)
    {
        // A nested COM pump may defer an old command until after a new session.
        if msg != NAVIGATE
            || (l as usize != ACTIVE.load(Ordering::Acquire)
                && !current_activation_gesture(l as usize))
        {
            trace::event(l as usize, "command-stale", &[("msg", msg.to_string())]);
            return Ok(None);
        }
        if let Some(old) = slot.as_ref() {
            trace::event(
                old.gesture,
                "session-superseded",
                &[("by", (l as usize).to_string())],
            );
        }
        drop(slot.take());
    }
    if matches!(msg, WM_DISPLAYCHANGE | WM_DPICHANGED) {
        clear_preview_cache();
        capture::clear_wallpaper_cache();
        drop(slot.take());
        return Ok(None);
    }
    if msg == FRAME_READY {
        FRAME_NOTIFY_PENDING.store(false, Ordering::Release);
        if let Some(session) = slot
            && ACTIVE.load(Ordering::Acquire) == session.gesture
        {
            if session.prune_closed()? {
                drop(slot.take());
            } else {
                session.on_frame_ready()?;
            }
        }
        return Ok(None);
    }
    if msg == NAVIGATE {
        if ACTIVE.load(Ordering::Acquire) != l as usize && !current_activation_gesture(l as usize) {
            return Ok(None);
        }
        let rtl = opentaskbar_ui::direction::direction().is_rtl();
        let step = match w as u16 {
            VK_LEFT if rtl => Move::Next,
            VK_LEFT => Move::Previous,
            VK_RIGHT if rtl => Move::Previous,
            VK_UP => Move::Up,
            VK_DOWN => Move::Down,
            VK_HOME => Move::Home,
            VK_END => Move::End,
            _ => Move::Next,
        };
        if let Some(session) = slot {
            session.navigate(step)?;
        } else {
            let pending_trace = PENDING.with(|pending| {
                pending
                    .get()
                    .map_or(0, super::genie::ActivationVisual::trace)
            });
            if pending_trace != 0 {
                trace::event(
                    pending_trace,
                    "pending-cancelled",
                    &[("reason", "new-session".to_owned())],
                );
            }
            clear_pending_activation();
            crate::dock::run::dismiss_active_popups();
            *slot = Session::start(hwnd, step, l as usize);
            if slot.is_none() {
                retire(l as usize);
                release_keyboard(l as usize);
            }
        }
        return Ok(None);
    }
    let Some(session) = slot else { return Ok(None) };
    if msg == WM_TIMER
        && (keyboard_claim(session.gesture).is_none()
            || NEXT_GESTURE.load(Ordering::Acquire) != session.gesture.wrapping_add(1))
    {
        drop(slot.take());
        return Ok(None);
    }
    if session.alt_release.is_some() && msg != WM_TIMER {
        return Ok(None);
    }
    if matches!(msg, FINISH | WM_LBUTTONUP) && trace::enabled() {
        let mut fields = trace::foreground_fields();
        fields.extend(trace::input_fields());
        fields.push((
            "source",
            if msg == FINISH { "keyboard" } else { "pointer" }.to_owned(),
        ));
        fields.push((
            "message_gesture",
            if msg == FINISH {
                (l as usize).to_string()
            } else {
                session.gesture.to_string()
            },
        ));
        fields.push(("active", ACTIVE.load(Ordering::Acquire).to_string()));
        fields.push(("next", NEXT_GESTURE.load(Ordering::Acquire).to_string()));
        fields.push((
            "physical_alt",
            PHYSICAL_ALT.load(Ordering::Acquire).to_string(),
        ));
        fields.push((
            "commit",
            u8::from(msg == WM_LBUTTONUP || w != FINISH_CANCEL).to_string(),
        ));
        let selected = if msg == WM_LBUTTONUP {
            session.hit(f32::from(l as i16), f32::from((l >> 16) as i16))
        } else {
            Some(session.selected)
        };
        fields.push((
            "selected",
            selected.map_or_else(|| "-".to_owned(), |index| index.to_string()),
        ));
        if let Some(window) = selected.and_then(|index| session.windows.get(index)) {
            fields.push(("target", trace::hex(window.hwnd)));
            fields.push(("target_pid", window.pid.to_string()));
            fields.extend(trace::window_fields(window.hwnd));
        }
        trace::event(session.gesture, "finish-received", &fields);
    }
    if msg == CLOSE_SELECTED {
        if session.close_window(session.selected)? {
            drop(slot.take());
        }
        return Ok(None);
    }
    if msg == WM_MBUTTONUP {
        if let Some(idx) = session.hit(f32::from(l as i16), f32::from((l >> 16) as i16))
            && session.close_window(idx)?
        {
            drop(slot.take());
        }
        return Ok(None);
    }
    if msg == WM_MOUSEMOVE {
        let (ix, iy) = (l as i16, (l >> 16) as i16);
        // Ignore the synthetic WM_MOUSEMOVE Windows emits when the overlay first
        // appears under a stationary cursor; only follow genuine pointer motion.
        match session.last_mouse_pos {
            None => {
                session.last_mouse_pos = Some((ix, iy));
                return Ok(None);
            }
            Some((lx, ly)) if (ix - lx).abs() < 3 && (iy - ly).abs() < 3 => {
                return Ok(None);
            }
            Some(_) => {
                session.last_mouse_pos = Some((ix, iy));
            }
        }
        let (x, y) = (f32::from(ix), f32::from(iy));
        if let Some(idx) = session.hit(x, y)
            && idx != session.selected
            && idx < session.windows.len()
        {
            session.selected = idx;
            session.spring = Spring::default();
            if let Some(scene) = session.scene.as_mut() {
                scene.focus(idx, &session.windows[idx])?;
                scene.arrange(idx, 0.0)?;
            }
            session.sync_accessible();
        }
        return Ok(None);
    }
    if msg == WM_LBUTTONDOWN {
        let (x, y) = (f32::from(l as i16), f32::from((l >> 16) as i16));
        session.pressed_close = session
            .hit_close(x, y)
            .and_then(|idx| session.windows.get(idx))
            .map(|window| (window.hwnd, window.pid));
        return Ok(None);
    }
    if msg == WM_LBUTTONUP {
        let (x, y) = (f32::from(l as i16), f32::from((l >> 16) as i16));
        if let Some(key) = session.pressed_close.take() {
            let hit = session.hit_close(x, y);
            if let Some(idx) = hit
                && session
                    .windows
                    .get(idx)
                    .is_some_and(|window| (window.hwnd, window.pid) == key)
                && session.close_window(idx)?
            {
                drop(slot.take());
            }
            return Ok(None);
        }
        if let Some(idx) = session.hit_close(x, y) {
            if session.close_window(idx)? {
                drop(slot.take());
            }
            return Ok(None);
        }
    }
    // The hook runs before Windows updates asynchronous key state. Commit
    // only after the matching release is delivered or its relay is confirmed
    // and asynchronous state also reports Alt released.
    if msg == FINISH && w == FINISH_ALT_RELEASE {
        session.alt_release = Some(Instant::now());
        if !alt_release_ready(
            session.gesture,
            DELIVERED_ALT_UP.load(Ordering::Acquire),
            down(VK_MENU),
        ) {
            if let Err(error) = session.timer(FRAME_MS) {
                log::warn(format!("Alt+Tab could not wait for Alt release: {error}"));
                drop(slot.take());
            }
            return Ok(None);
        }
    }
    let release_ready = if let Some(started) = session.alt_release {
        if !current_activation_gesture(session.gesture)
            && ACTIVE.load(Ordering::Acquire) != session.gesture
        {
            drop(slot.take());
            return Ok(None);
        }
        if !alt_release_ready(
            session.gesture,
            DELIVERED_ALT_UP.load(Ordering::Acquire),
            down(VK_MENU),
        ) {
            if started.elapsed() >= ALT_RELEASE_LIMIT {
                trace::event(session.gesture, "alt-release-timeout", &[]);
                log::warn("Alt+Tab did not observe the Alt release before its deadline.");
                drop(slot.take());
            }
            return Ok(None);
        }
        session.alt_release = None;
        trace::event(
            session.gesture,
            "alt-release-observed",
            &trace::input_fields(),
        );
        true
    } else {
        false
    };
    if msg == accessible::INVOKE && (!session.revealed || !session.accessible.matches(w)) {
        return Ok(None);
    }
    let target = match msg {
        _ if release_ready => Some(session.selected),
        FINISH => (w == FINISH_SELECT).then_some(session.selected),
        accessible::INVOKE => Some(session.selected),
        WM_LBUTTONUP => session.hit(f32::from(l as i16), f32::from((l >> 16) as i16)),
        // A release may arrive between PeekMessage and dispatch. Let the
        // queued FINISH choose commit vs. cancel before tearing down the session.
        WM_TIMER if ACTIVE.load(Ordering::Acquire) != session.gesture => return Ok(None),
        WM_TIMER if down(VK_MENU) => {
            // An app may close while the switcher is open: drop only its entry
            // and end the session safely once nothing real is left.
            if session.prune_closed()? {
                drop(slot.take());
                return Ok(None);
            }
            session.tick()?;
            return Ok(None);
        }
        // Only the hook can commit a keyboard selection. A timer observing
        // Alt up may run before the matching FINISH command arrives.
        WM_TIMER => return Ok(None),
        _ => None,
    };
    let action = if msg == FINISH && w == FINISH_CANCEL {
        Some(SessionAction::Cancel)
    } else {
        target
            .and_then(|i| session.windows.get(i))
            .and_then(|window| {
                if window.hwnd == 0 {
                    Some(SessionAction::ShowDesktop {
                        monitor: session.monitor,
                        keyboard: msg != WM_LBUTTONUP,
                    })
                } else if capture::live(window) {
                    // HWND/PID identity is verified again at commit time so a
                    // recycled handle never activates an unrelated window.
                    Some(SessionAction::Activate {
                        hwnd: window.hwnd,
                        pid: window.pid,
                        keyboard: msg != WM_LBUTTONUP,
                    })
                } else {
                    None
                }
            })
    };
    if trace::enabled() {
        let mut fields = Vec::new();
        match &action {
            Some(SessionAction::Cancel) => fields.push(("kind", "cancel".to_owned())),
            Some(SessionAction::Activate { hwnd, pid, .. }) => {
                fields.push(("kind", "activate".to_owned()));
                fields.push(("target", trace::hex(*hwnd)));
                fields.push(("target_pid", pid.to_string()));
                fields.extend(trace::window_fields(*hwnd));
            }
            Some(SessionAction::ShowDesktop { monitor, .. }) => {
                fields.push(("kind", "desktop".to_owned()));
                fields.push(("mon", trace::hex(*monitor)));
            }
            None => fields.push(("kind", "none".to_owned())),
        }
        trace::event(session.gesture, "finish-action", &fields);
    }
    // Explicit cancellation and selection are handled by dispatch_command.
    // Destruction itself does not issue any foreground activation request.
    if action.is_none() {
        drop(slot.take());
    }
    Ok(action)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if hwnd == TARGET.get() && msg == WM_SYSCOMMAND && w & 0xfff0 == SC_KEYMENU as usize {
        // Alt-up completes the switch, it must not enter the popup's menu loop.
        return 0;
    }
    if hwnd == TARGET.get() && msg == WM_MOUSEACTIVATE {
        // A pointer click must not change keyboard ownership.
        return MA_NOACTIVATE as LRESULT;
    }
    if hwnd == TARGET.get()
        && matches!(msg, WM_ACTIVATE | WM_SETFOCUS | WM_KILLFOCUS)
        && trace::enabled()
    {
        let mut fields = trace::foreground_fields();
        fields.push(("msg", msg.to_string()));
        fields.push(("wparam", format!("{w:#x}")));
        trace::event(trace::correlation(), "overlay-window", &fields);
    }
    if hwnd == TARGET.get()
        && matches!(
            msg,
            NAVIGATE
                | FINISH
                | CLOSE_SELECTED
                | accessible::INVOKE
                | FRAME_READY
                | WM_TIMER
                | WM_CLOSE
                | WM_DISPLAYCHANGE
                | WM_DPICHANGED
                | WM_MOUSEMOVE
                | WM_LBUTTONDOWN
                | WM_LBUTTONUP
                | WM_MBUTTONUP
        )
    {
        if msg == FRAME_READY {
            FRAME_NOTIFY_PENDING.store(false, Ordering::Release);
        }
        // COM can pump our queue during capture and teardown. Reposting one
        // command lets Alt-up overtake Tab or endlessly feeds the nested pump.
        if DISPATCHING.replace(true) {
            if !matches!(msg, WM_TIMER | FRAME_READY) {
                trace::event(l as usize, "command-deferred", &[("msg", msg.to_string())]);
                DEFERRED.with_borrow_mut(|queue| queue.push_back((hwnd, msg, w, l)));
            }
            return 0;
        }
        dispatch_command(hwnd, msg, w, l);
        while let Some((owner, msg, w, l)) = DEFERRED.with_borrow_mut(VecDeque::pop_front) {
            if owner == TARGET.get() {
                dispatch_command(owner, msg, w, l);
            }
        }
        DISPATCHING.set(false);
        return 0;
    }
    // SAFETY: unhandled messages use the default procedure for this HWND.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

// A successful request is not a completed switch. Both Genie modes use
// the dock's existing foreground WinEvent, without polling or reactivation.
pub(super) fn on_foreground(dock: usize) {
    let Some(visual) = PENDING.take() else {
        if trace::relevant() {
            let mut fields = trace::foreground_fields();
            fields.push(("dock", trace::hex(dock)));
            fields.push(("pending", "none".to_owned()));
            trace::event(trace::correlation(), "foreground-consumer", &fields);
        }
        return;
    };
    if !current_activation_gesture(visual.trace()) {
        clear_pending_activation();
        return;
    }
    let status = visual.foreground_status();
    if trace::enabled() {
        let mut fields = trace::foreground_fields();
        fields.extend(trace::input_fields());
        fields.push(("dock", trace::hex(dock)));
        fields.push(("target", trace::hex(visual.hwnd())));
        fields.push(("status", trace::activation_name(status).to_owned()));
        fields.push((
            "pending",
            match status {
                tracker::Activation::Requested => "kept",
                tracker::Activation::Foreground => "completed",
                tracker::Activation::Stale | tracker::Activation::Denied => "cancelled",
            }
            .to_owned(),
        ));
        trace::event(visual.trace(), "pending-status", &fields);
    }
    match status {
        tracker::Activation::Requested => PENDING.set(Some(visual)),
        tracker::Activation::Foreground => {
            clear_pending_activation();
            show_visual(visual);
        }
        tracker::Activation::Stale | tracker::Activation::Denied => {
            clear_pending_activation();
        }
    }
}

/// A newer explicit dock action supersedes a pending switcher visual.
/// This never cancels or retries a native foreground request.
pub(super) fn cancel_pending_visual() {
    clear_pending_activation();
}

pub(crate) fn pending_activation() -> bool {
    PENDING.with(|pending| pending.get().is_some())
}

fn show_visual(visual: super::genie::ActivationVisual) {
    let gesture = visual.trace();
    let enabled = super::genie::is_genie_globally_enabled();
    // Animate only from the Dock that owns the target window's monitor; a
    // fallback Dock on another display would animate from the wrong place.
    let dock = super::run::dock_on_monitor_of_window(visual.hwnd());
    let queued = enabled
        && dock != 0
        && super::run::queue_genie_action(
            Some(dock),
            visual.hwnd(),
            super::run::QueuedGenieAction::Visual(visual),
        );
    if enabled && !queued {
        log::warn("Alt+Tab visual has no available dock.");
    }
    trace::gesture_event(gesture, "genie-queue", &[("queued", queued.to_string())]);
}

fn dispatch_command(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) {
    let result = SESSION.with(|state| {
        let mut slot = state.borrow_mut();
        let result = handle(hwnd, msg, w, l, &mut slot);
        if TARGET.get() != hwnd {
            drop(slot.take());
            // Drop the composition target before the HWND it belongs to.
            scene::forget_overlay_engine(hwnd as usize);
            // SAFETY: disable deferred destruction while the session was borrowed.
            unsafe {
                DestroyWindow(hwnd);
            }
            return Ok(None);
        }
        if result.is_err() {
            if let Some(session) = slot.as_mut()
                && matches!(msg, WM_TIMER | FRAME_READY | NAVIGATE)
            {
                // A DComp failure must not consume the user's selection.
                // Keep the keyboard session until its matching FINISH. The
                // cached engine (and its HWND target) stays alive: releasing
                // the target while its window lives would let the next session
                // race a second CreateTargetForHwnd against it. The next
                // session rebinds to the same target.
                session.scene = None;
                session.revealed = false;
                session.wheel = None;
                // SAFETY: this popup belongs to the current UI thread.
                unsafe {
                    KillTimer(hwnd, FRAME);
                    ShowWindow(hwnd, SW_HIDE);
                }
            } else {
                if msg == NAVIGATE {
                    retire(l as usize);
                }
                drop(slot.take());
            }
        }
        result
    });
    let action = match result {
        Ok(Some(action)) => action,
        Err(error) => {
            log::warn(format!("Alt+Tab overlay: {error}"));
            return;
        }
        Ok(None) => return,
    };
    let Some(session) = SESSION.with_borrow_mut(Option::take) else {
        return;
    };
    let gesture = session.gesture;
    retire(gesture);
    // The hook can start a new generation while the UI is processing an old
    // command. Serialize the actual foreground transition with the input
    // claim and revalidate the generation inside that reservation.
    let Ok(_transition) = FOREGROUND_TRANSITION.try_lock() else {
        trace::gesture_event(gesture, "activation-transition-busy", &[]);
        return;
    };
    if !current_activation_gesture(gesture) {
        trace::gesture_event(gesture, "activation-stale-gesture", &[]);
        return;
    }
    match action {
        SessionAction::Cancel => {
            // SAFETY: querying foreground ownership on the overlay thread.
            if unsafe { GetForegroundWindow() } as usize == session.keyboard.hwnd {
                let (previous, pid) = session.keyboard.previous;
                let result = tracker::activate_window_verified(previous, pid);
                trace::event(
                    gesture,
                    "overlay-restore",
                    &[("result", trace::activation_name(result).to_owned())],
                );
            }
        }
        SessionAction::Activate {
            hwnd,
            pid,
            keyboard,
        } => {
            // SAFETY: query the live foreground immediately before the handoff.
            let foreground = unsafe { GetForegroundWindow() } as usize;
            let owned = foreground == session.keyboard.hwnd;
            let relayed = RELAYED_ALT_UP.load(Ordering::Acquire) == gesture
                && previous_is_foreground(session.keyboard, foreground)
                && !down(VK_MENU);
            if keyboard && !owned && !relayed {
                trace::gesture_event(gesture, "activation-ownership-lost", &[]);
                log::warn("Alt+Tab keyboard ownership was lost before activation.");
                return;
            }
            if trace::enabled() {
                let mut fields = trace::foreground_fields();
                fields.extend(trace::input_fields());
                fields.push((
                    "physical_alt",
                    PHYSICAL_ALT.load(Ordering::Acquire).to_string(),
                ));
                fields.push(("active", ACTIVE.load(Ordering::Acquire).to_string()));
                fields.push(("next", NEXT_GESTURE.load(Ordering::Acquire).to_string()));
                fields.push(("keyboard_owned", owned.to_string()));
                fields.push(("release_relayed", relayed.to_string()));
                fields.push((
                    "source",
                    if keyboard { "keyboard" } else { "pointer" }.to_owned(),
                ));
                trace::event(gesture, "activation-handoff", &fields);
            }
            let (visual, result) =
                super::genie::ActivationVisual::submit_switcher(hwnd, pid, gesture);
            drop(session);
            trace::gesture_event(
                gesture,
                "activation-outcome",
                &[("result", trace::activation_name(result).to_owned())],
            );
            if matches!(
                result,
                tracker::Activation::Foreground | tracker::Activation::Requested
            ) {
                PENDING.set(Some(visual));
                on_foreground(0);
            }
        }
        SessionAction::ShowDesktop { monitor, keyboard } => {
            // SAFETY: read-only foreground ownership check.
            let foreground = unsafe { GetForegroundWindow() } as usize;
            if keyboard
                && foreground != session.keyboard.hwnd
                && !(previous_is_foreground(session.keyboard, foreground)
                    && RELAYED_ALT_UP.load(Ordering::Acquire) == gesture
                    && !down(VK_MENU))
            {
                trace::gesture_event(gesture, "activation-ownership-lost", &[]);
                return;
            }
            drop(session);
            if !current_activation_gesture(gesture) {
                return;
            }
            if !crate::dock::run::post_show_desktop_to_monitor(monitor) {
                log::warn("Show Desktop has no live dock on the selected display.");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switcher_activation_belongs_to_the_latest_finished_gesture() {
        assert!(activation_gesture_current(4, 0, 5));
        assert!(!activation_gesture_current(4, 5, 6));
        assert!(!activation_gesture_current(4, 0, 6));
        assert!(!activation_gesture_current(0, 0, 1));
    }

    #[test]
    fn relayed_input_preserves_the_original_alt_release_without_a_press() {
        for (vk, extended) in [(VK_LMENU, 0), (VK_RMENU, LLKHF_EXTENDED)] {
            let original = KBDLLHOOKSTRUCT {
                vkCode: u32::from(vk),
                scanCode: 0x38,
                flags: LLKHF_UP | extended,
                time: 123,
                dwExtraInfo: 0,
            };
            let input = alt_release_input(&original);
            assert_eq!(input.r#type, INPUT_KEYBOARD);
            // SAFETY: alt_release_input always initializes the keyboard arm.
            let keyboard = unsafe { input.Anonymous.ki };
            assert_eq!(keyboard.wVk, vk);
            assert_eq!(keyboard.wScan, 0x38);
            assert_eq!(
                keyboard.dwFlags,
                KEYEVENTF_KEYUP
                    | if extended != 0 {
                        KEYEVENTF_EXTENDEDKEY
                    } else {
                        0
                    }
            );
            assert_eq!(keyboard.time, original.time);
            assert_eq!(keyboard.dwExtraInfo, RELAY_ALT_UP_TAG);
        }
    }

    #[test]
    fn alt_release_requires_the_matching_windows_message_and_released_key_state() {
        let release = AltRelease {
            gesture: 7,
            event_time: 123,
            side: 2,
        };
        assert!(release.matches_message(123, 2, 0));
        assert!(!release.matches_message(122, 2, 0));
        assert!(!release.matches_message(123, 1, 0));
        assert!(!release.matches_message(123, 2, 1));
        assert!(!alt_release_ready(7, 6, false));
        assert!(!alt_release_ready(7, 7, true));
        assert!(alt_release_ready(7, 7, false));
        assert!(!alt_release_ready(0, 0, false));
    }

    #[test]
    fn releasing_one_alt_keeps_the_other_physical_key_owned() {
        let (left, _) = update_physical_alt(0, VK_LMENU, 0, false);
        let (both, _) = update_physical_alt(left, VK_MENU, LLKHF_EXTENDED, false);
        let (right, finished) = update_physical_alt(both, VK_LMENU, 0, true);
        assert!(!finished);
        assert!(update_physical_alt(right, VK_RMENU, 0, true).1);
        assert!(!update_physical_alt(0, VK_TAB, 0, true).1);
    }

    #[test]
    fn switcher_only_claims_its_own_shortcuts() {
        assert_eq!(
            navigation(VK_TAB, false, LLKHF_ALTDOWN, false, false),
            Some(VK_RIGHT)
        );
        assert_eq!(
            navigation(VK_TAB, false, LLKHF_ALTDOWN, true, false),
            Some(VK_LEFT)
        );
        for key in [
            VK_ESCAPE, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_HOME, VK_END, VK_RETURN, VK_SPACE,
            VK_DELETE,
        ] {
            assert_eq!(navigation(key, false, LLKHF_ALTDOWN, false, false), None);
            assert_eq!(
                navigation(key, true, LLKHF_ALTDOWN, false, false),
                Some(key)
            );
        }
        for key in [VK_TAB, VK_F4, VK_DELETE, VK_MENU, VK_ESCAPE, VK_RETURN] {
            assert_eq!(navigation(key, true, LLKHF_ALTDOWN, false, true), None);
            assert_eq!(navigation(key, true, 0, false, false), None);
        }
        assert_eq!(navigation(VK_F4, true, LLKHF_ALTDOWN, false, false), None);
    }
}
