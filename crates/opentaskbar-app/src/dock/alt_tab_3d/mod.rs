//! Opt-in Alt+Tab. The hook only posts commands. The dock UI thread owns
//! the hidden message target, and only a visible session owns GPU resources.
mod cache;
mod capture;
mod layout;
mod scene;
pub(crate) mod trace;

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use opentaskbar_core::{
    i18n, log,
    settings::{AltTabStyle, AltTabWindowScope, DockSettings},
    wide,
};
use opentaskbar_shell::tracker::{self, RunningWindow};
use windows::core::{Error, Result};
use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, LPARAM, LRESULT, WPARAM},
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
const NAVIGATE: u32 = WM_APP + 1;
const FINISH: u32 = WM_APP + 2;
const CLOSE_SELECTED: u32 = WM_APP + 3;
const FRAME_READY: u32 = WM_APP + 4;
const FRAME: usize = 1;
const FORWARD: i32 = 1;
const REVERSE: i32 = 2;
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
                    let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), instance, 0);
                    if hook.is_null() {
                        let error = Error::from_thread();
                        trace::event(
                            0,
                            "hook-install",
                            &[("ok", "false".to_owned()), ("err", format!("{error}"))],
                        );
                        let _ = tx.send(Err(error));
                        return;
                    }
                    let mut msg = std::mem::zeroed::<MSG>();
                    // Force message queue creation before publishing the thread ID.
                    PeekMessageW(&raw mut msg, null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
                    // A swallowed LL event isn't keyboard input delivered to us.
                    // Prefer a real WM_HOTKEY on desktops that grant the binding.
                    // Explorer or another switcher can own either direction.
                    // A failed registration is meaningful: read GetLastError
                    // immediately after each failing call.
                    let forward = RegisterHotKey(null_mut(), FORWARD, MOD_ALT, VK_TAB.into()) != 0;
                    let forward_error = if forward { 0 } else { GetLastError() };
                    FORWARD_REGISTERED.set(forward);
                    let reverse =
                        RegisterHotKey(null_mut(), REVERSE, MOD_ALT | MOD_SHIFT, VK_TAB.into())
                            != 0;
                    let reverse_error = if reverse { 0 } else { GetLastError() };
                    REVERSE_REGISTERED.set(reverse);
                    trace::event(
                        0,
                        "hotkey-register",
                        &[
                            ("fwd", forward.to_string()),
                            ("fwd_err", forward_error.to_string()),
                            ("rev", reverse.to_string()),
                            ("rev_err", reverse_error.to_string()),
                        ],
                    );
                    let _ = tx.send(Ok(GetCurrentThreadId()));
                    while GetMessageW(&raw mut msg, null_mut(), 0, 0) > 0 {
                        if msg.message == WM_HOTKEY && msg.hwnd.is_null() {
                            start_hotkey(msg.wParam as i32);
                            continue;
                        }
                        TranslateMessage(&raw const msg);
                        DispatchMessageW(&raw const msg);
                    }
                    for (id, registered) in [
                        (FORWARD, FORWARD_REGISTERED.get()),
                        (REVERSE, REVERSE_REGISTERED.get()),
                    ] {
                        if registered && UnregisterHotKey(null_mut(), id) == 0 {
                            log::warn(format!("Alt+Tab unregister: {}", Error::from_thread()));
                        }
                    }
                    unhook(hook);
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
    static FORWARD_REGISTERED: Cell<bool> = const { Cell::new(false) };
    static REVERSE_REGISTERED: Cell<bool> = const { Cell::new(false) };
    static TARGET: Cell<HWND> = const { Cell::new(null_mut()) };
    static HOOK_THREAD: RefCell<Option<HookThread>> = const { RefCell::new(None) };
    static MOTION: Cell<bool> = const { Cell::new(false) };
    static STYLE: Cell<AltTabStyle> = const { Cell::new(AltTabStyle::CoverFlow) };
    static WINDOW_SCOPE: Cell<AltTabWindowScope> =
        const { Cell::new(AltTabWindowScope::AllMonitors) };
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    static PENDING: Cell<Option<super::genie::ActivationVisual>> = const { Cell::new(None) };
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

fn disable() {
    TARGET_HWND.store(0, Ordering::Release);
    ACTIVE.store(0, Ordering::Release);
    trace::end_gesture();
    PENDING.set(None);
    FRAME_NOTIFY_PENDING.store(false, Ordering::Release);
    clear_preview_cache();
    HOOK_THREAD.with(|slot| drop(slot.borrow_mut().take()));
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
    let hwnd = TARGET_HWND.load(Ordering::Acquire) as HWND;
    let gesture = ACTIVE.load(Ordering::Acquire);
    // SAFETY: only scalar commands go to our own UI thread.
    gesture != 0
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

fn begin_gesture() -> usize {
    let id = NEXT_GESTURE.fetch_add(1, Ordering::Relaxed).max(1);
    trace::begin_gesture(id);
    ACTIVE.store(id, Ordering::Release);
    id
}

fn start_hotkey(id: i32) {
    let direction = match id {
        FORWARD => VK_RIGHT,
        REVERSE => VK_LEFT,
        _ => return,
    };
    if TARGET_HWND.load(Ordering::Acquire) == 0 {
        return;
    }
    let active = ACTIVE.load(Ordering::Acquire);
    if active != 0 {
        let posted = post(NAVIGATE, usize::from(direction));
        if trace::enabled() {
            let mut fields = trace::input_fields();
            fields.push(("posted", posted.to_string()));
            fields.push(("hotkey", id.to_string()));
            trace::event(active, "hotkey-navigate", &fields);
        }
        if !posted {
            log::warn("Alt+Tab navigation could not be queued.");
        }
        return;
    }
    let gesture = begin_gesture();
    if trace::enabled() {
        let mut fields = trace::foreground_fields();
        fields.extend(trace::input_fields());
        fields.push(("via", "hotkey".to_owned()));
        fields.push(("hotkey", id.to_string()));
        trace::event(gesture, "gesture-begin", &fields);
    }
    if !post(NAVIGATE, usize::from(direction)) {
        trace::event(gesture, "navigate-post-failed", &[]);
        retire(gesture);
    } else if !down(VK_MENU) {
        // Alt-up can reach the hook before GetMessage returns WM_HOTKEY.
        let finished = post(FINISH, 1);
        trace::event(
            gesture,
            "hotkey-alt-already-up",
            &[("finish_posted", finished.to_string())],
        );
        if finished {
            retire(gesture);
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
        let alt = event.flags & LLKHF_ALTDOWN != 0;
        let up = event.flags & LLKHF_UP != 0;
        let is_menu = matches!(key, VK_LMENU | VK_RMENU | VK_MENU);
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
            fields.push(("registered_fwd", FORWARD_REGISTERED.get().to_string()));
            fields.push(("registered_rev", REVERSE_REGISTERED.get().to_string()));
            fields.push(("shift", down(VK_SHIFT).to_string()));
            fields.push((
                "blocked",
                (down(VK_CONTROL) || down(VK_LWIN) || down(VK_RWIN)).to_string(),
            ));
            fields.push((
                "injected",
                u8::from(event.flags & LLKHF_INJECTED != 0).to_string(),
            ));
            trace::event(gesture, "tab", &fields);
        }
        if up {
            if is_menu {
                let finished = active && post(FINISH, 1);
                if trace::enabled() {
                    let mut fields = trace::input_fields();
                    fields.push(("owner", gesture.to_string()));
                    fields.push(("tabs", trace::tab_events().to_string()));
                    fields.push(("finish_posted", finished.to_string()));
                    trace::event(gesture, "alt-up", &fields);
                }
                if finished {
                    retire(gesture);
                }
            }
        } else if active && alt && key == VK_TAB {
            // Ownership starts at the first accepted Tab, before scene creation.
            // Never let a modified repeat open the native switcher on top.
            let direction = if down(VK_SHIFT) { VK_LEFT } else { VK_RIGHT };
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
                log::warn("Alt+Tab navigation could not be queued.");
            }
            return 1;
        } else if event.flags & LLKHF_INJECTED == 0 && alt && (active || key == VK_TAB) {
            let blocked = down(VK_CONTROL) || down(VK_LWIN) || down(VK_RWIN);
            let registered = if down(VK_SHIFT) {
                REVERSE_REGISTERED.get()
            } else {
                FORWARD_REGISTERED.get()
            };
            if !active && !blocked && registered && key == VK_TAB {
                // Only the first Tab goes to the registered shortcut. Repeats
                // and Alt-up stay on the same FIFO as hook-owned gestures.
                if tab_count != 0 && tab_count <= trace::MAX_LOGGED_TABS {
                    trace::event(0, "tab-pass", &[("count", tab_count.to_string())]);
                }
                // SAFETY: forward the original hook arguments unchanged.
                return unsafe { CallNextHookEx(null_mut(), code, msg, data) };
            }
            let action = if active && key == VK_F4 && !blocked {
                Some(VK_F4)
            } else {
                navigation(key, active, event.flags, down(VK_SHIFT), blocked)
            };
            if let Some(action) = action {
                let (cmd, param) = match action {
                    VK_ESCAPE => (FINISH, 0),
                    VK_RETURN | VK_SPACE => (FINISH, 1),
                    VK_DELETE | VK_F4 => (CLOSE_SELECTED, 0),
                    _ => (NAVIGATE, usize::from(action)),
                };
                let owner = if active { gesture } else { begin_gesture() };
                if !active && trace::enabled() {
                    let mut fields = trace::foreground_fields();
                    fields.push(("via", "hook".to_owned()));
                    fields.push(("key", action.to_string()));
                    trace::event(owner, "gesture-begin", &fields);
                }
                if post(cmd, param) {
                    if cmd == FINISH {
                        trace::event(
                            owner,
                            "finish-posted",
                            &[("commit", u8::from(param == 1).to_string())],
                        );
                        retire(owner);
                    }
                    return 1;
                }
                if !active {
                    retire(owner);
                }
            } else if active
                && !matches!(
                    key,
                    VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_MENU | VK_LMENU | VK_RMENU
                )
                && post(FINISH, 0)
            {
                trace::event(gesture, "finish-posted", &[("commit", "0".to_owned())]);
                retire(gesture);
            }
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
    monitor: usize,
    style: AltTabStyle,
    is_dark: bool,
    windows: Vec<RunningWindow>,
    selected: usize,
    pressed_close: Option<(usize, u32)>,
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
    wheel: HHOOK,
}

impl Drop for Session {
    fn drop(&mut self) {
        retire(self.gesture);
        FRAME_NOTIFY_PENDING.store(false, Ordering::Release);
        unhook(self.wheel);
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
        let style = STYLE.get();
        let monitor = super::foreground_monitor_or_cursor_fallback();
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
            title: i18n::t("Desktop"),
            exe_path: String::new(),
            aumid: String::new(),
            is_foreground: false,
        });
        let current = windows.iter().position(|w| w.is_foreground).or_else(|| {
            // A modal popup can be foreground while only its owner is listed.
            // SAFETY: read-only HWND queries, no input queue attachment.
            let owner = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) } as usize;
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
            monitor,
            style,
            is_dark,
            windows,
            selected,
            pressed_close: None,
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
            wheel: null_mut(),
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
        // SAFETY: installs the session mouse-wheel hook on this UI thread and
        // reveals the prepared popup without activating it.
        unsafe {
            self.wheel = SetWindowsHookExW(WH_MOUSE_LL, Some(wheel), GetModuleHandleW(null()), 0);
            if self.wheel.is_null() {
                log::warn(format!("Alt+Tab wheel hook: {}", Error::from_thread()));
            }
            ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        if trace::enabled() {
            let mut fields = trace::foreground_fields();
            fields.extend(trace::overlay_fields());
            trace::event(self.gesture, "overlay-shown", &fields);
        }
        // Become the keyboard destination while Alt is still physically
        // held. Otherwise the old app can treat Alt-up as a bare menu key.
        if ACTIVE.load(Ordering::Acquire) == self.gesture && down(VK_MENU) {
            // SAFETY: read-only foreground query.
            let before = unsafe { GetForegroundWindow() };
            if before != self.hwnd {
                // SAFETY: our own visible popup may be brought forward.
                let accepted = unsafe { SetForegroundWindow(self.hwnd) };
                // SAFETY: read-only foreground query after the request.
                let after = unsafe { GetForegroundWindow() };
                if trace::enabled() {
                    let mut fields = trace::foreground_fields();
                    fields.push(("ret", accepted.to_string()));
                    fields.push(("fg_before", trace::hex(before as usize)));
                    fields.push(("fg_after", trace::hex(after as usize)));
                    fields.push(("verified", (after == self.hwnd).to_string()));
                    trace::event(self.gesture, "overlay-activate", &fields);
                }
                if accepted == 0 && after != self.hwnd {
                    log::warn("Alt+Tab keyboard foreground was declined.");
                }
            }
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
        Ok(())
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
            super::tray::show_action_error(0, &i18n::t("WindowCloseStillOpen"));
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
                    let message = i18n::t("WindowCloseStillOpen");
                    let worker_message = message.clone();
                    // UI Automation can block on an external provider. Keep the switcher
                    // responsive and leave the card in place until liveness confirms closure.
                    if let Err(error) = thread::Builder::new()
                        .name("alt-tab-window-close".into())
                        .spawn(move || {
                            if !crate::platform::win32_helpers::close_window_via_uia(hwnd, pid)
                                && tracker::window_identity_matches(hwnd, pid)
                            {
                                super::tray::show_action_error(0, &worker_message);
                            }
                        })
                    {
                        log::warn(format!("Could not start Alt+Tab close worker: {error}"));
                        super::tray::show_action_error(0, &message);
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

enum CommitAction {
    Activate { hwnd: usize, pid: u32 },
    ShowDesktop { monitor: usize },
}

fn handle(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    slot: &mut Option<Session>,
) -> Result<Option<CommitAction>> {
    if matches!(msg, NAVIGATE | FINISH | CLOSE_SELECTED)
        && slot
            .as_ref()
            .is_some_and(|session| session.gesture != l as usize)
    {
        // A nested COM pump may defer an old command until after a new session.
        // A nested COM pump may defer an old command until after a new session.
        if msg != NAVIGATE || l as usize != ACTIVE.load(Ordering::Acquire) {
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
    if msg == WM_DISPLAYCHANGE {
        clear_preview_cache();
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
        let step = match w as u16 {
            VK_LEFT => Move::Previous,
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
            PENDING.set(None);
            crate::dock::run::dismiss_active_popups();
            *slot = Session::start(hwnd, step, l as usize);
            if slot.is_none() {
                retire(l as usize);
            }
        }
        return Ok(None);
    }
    let Some(session) = slot else { return Ok(None) };
    if msg == FINISH && trace::enabled() {
        let mut fields = trace::foreground_fields();
        fields.extend(trace::input_fields());
        fields.push(("commit", u8::from(w == 1).to_string()));
        fields.push(("selected", session.selected.to_string()));
        if let Some(window) = session.windows.get(session.selected) {
            fields.push(("target", trace::hex(window.hwnd)));
            fields.push(("target_pid", window.pid.to_string()));
            fields.extend(trace::window_fields(window.hwnd));
        }
        trace::event(session.gesture, "finish", &fields);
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
    let target = match msg {
        FINISH => (w == 1).then_some(session.selected),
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
        WM_TIMER => {
            trace::event(
                session.gesture,
                "timer-commit",
                &[("selected", session.selected.to_string())],
            );
            Some(session.selected)
        }
        _ => None,
    };
    let action = target
        .and_then(|i| session.windows.get(i))
        .and_then(|window| {
            if window.hwnd == 0 {
                Some(CommitAction::ShowDesktop {
                    monitor: session.monitor,
                })
            } else if capture::live(window) {
                // HWND/PID identity is verified again at commit time so a
                // recycled handle never activates an unrelated window.
                Some(CommitAction::Activate {
                    hwnd: window.hwnd,
                    pid: window.pid,
                })
            } else {
                None
            }
        });
    if trace::enabled() {
        let mut fields = Vec::new();
        match &action {
            Some(CommitAction::Activate { hwnd, pid }) => {
                fields.push(("kind", "activate".to_owned()));
                fields.push(("target", trace::hex(*hwnd)));
                fields.push(("target_pid", pid.to_string()));
                fields.extend(trace::window_fields(*hwnd));
            }
            Some(CommitAction::ShowDesktop { monitor }) => {
                fields.push(("kind", "desktop".to_owned()));
                fields.push(("mon", trace::hex(*monitor)));
            }
            None => fields.push(("kind", "none".to_owned())),
        }
        trace::event(session.gesture, "finish-action", &fields);
    }
    // A keyboard-active overlay must hand off foreground before SW_HIDE
    // can select the previous application. Release the session borrow first.
    if !matches!(action, Some(CommitAction::Activate { .. })) {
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
                | FRAME_READY
                | WM_TIMER
                | WM_CLOSE
                | WM_DISPLAYCHANGE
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
        tracker::Activation::Foreground => show_visual(visual),
        tracker::Activation::Stale | tracker::Activation::Denied => {}
    }
}

pub(crate) fn pending_activation() -> bool {
    PENDING.with(|pending| pending.get().is_some())
}

fn show_visual(visual: super::genie::ActivationVisual) {
    let gesture = visual.trace();
    let enabled = super::genie::is_genie_globally_enabled();
    let queued = enabled
        && super::run::queue_genie_action(
            None,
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
                // Keep the keyboard session until its matching FINISH.
                session.scene = None;
                session.revealed = false;
                unhook(std::mem::replace(&mut session.wheel, null_mut()));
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
    match result {
        Ok(Some(CommitAction::Activate { hwnd, pid })) => {
            let gesture =
                SESSION.with_borrow(|slot| slot.as_ref().map_or(0, |session| session.gesture));
            let session = SESSION.with_borrow_mut(Option::take);
            let (visual, result) =
                super::genie::ActivationVisual::submit_traced(hwnd, pid, gesture);
            drop(session);
            trace::gesture_event(
                gesture,
                "activation-outcome",
                &[("result", trace::activation_name(result).to_owned())],
            );
            match result {
                tracker::Activation::Stale => {}
                tracker::Activation::Denied => log::warn("Alt+Tab target foreground was declined."),
                tracker::Activation::Requested | tracker::Activation::Foreground => {
                    PENDING.set(Some(visual));
                    on_foreground(0);
                }
            }
        }
        Ok(Some(CommitAction::ShowDesktop { monitor })) => {
            if !crate::dock::run::post_show_desktop_to_monitor(monitor) {
                log::warn("Show Desktop has no live dock on the selected display.");
            }
        }
        Err(error) => log::warn(format!("Alt+Tab overlay: {error}")),
        Ok(None) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
