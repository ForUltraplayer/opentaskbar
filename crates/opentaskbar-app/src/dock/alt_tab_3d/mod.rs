//! Opt-in Alt+Tab. The hook only posts commands. The dock UI thread owns
//! the hidden message target, and only a visible session owns GPU resources.
mod capture;
mod layout;
mod scene;

use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use opentaskbar_core::{
    log,
    settings::{AltTabStyle, DockSettings},
    wide,
};
use opentaskbar_shell::tracker::{self, RunningWindow};
use windows::core::{Error, Result};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::{GetMonitorInfoW, MONITORINFO},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

use layout::{Move, Spring, select_for_style};
use scene::Scene;

const CLASS: &str = "OpenTaskbarAltTab3D";
const NAVIGATE: u32 = WM_APP + 1;
const FINISH: u32 = WM_APP + 2;
const FRAME: usize = 1;

thread_local! {
    static TARGET: Cell<HWND> = const { Cell::new(null_mut()) };
    static KEYBOARD: Cell<HHOOK> = const { Cell::new(null_mut()) };
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static MOTION: Cell<bool> = const { Cell::new(false) };
    static STYLE: Cell<AltTabStyle> = const { Cell::new(AltTabStyle::CoverFlow) };
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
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
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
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
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), instance, 0);
        if hook.is_null() {
            log::warn(format!("Alt+Tab keyboard hook: {}", Error::from_thread()));
            DestroyWindow(hwnd);
            return;
        }
        TARGET.set(hwnd);
        KEYBOARD.set(hook);
    }
}

fn unhook(handle: HHOOK) {
    // SAFETY: callers remove each owned hook from storage before releasing it.
    if !handle.is_null() && unsafe { UnhookWindowsHookEx(handle) } == 0 {
        log::warn(format!("Alt+Tab unhook: {}", Error::from_thread()));
    }
}

fn disable() {
    unhook(KEYBOARD.replace(null_mut()));
    let hwnd = TARGET.replace(null_mut());
    if !hwnd.is_null() {
        ACTIVE.set(false);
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
    let hwnd = TARGET.get();
    // SAFETY: only scalar commands go to our own UI thread.
    !hwnd.is_null() && unsafe { PostMessageW(hwnd, message, value, 0) } != 0
}

fn navigation(key: u16, active: bool, flags: u32, shift: bool, blocked: bool) -> Option<u16> {
    if blocked || flags & LLKHF_ALTDOWN == 0 {
        return None;
    }
    match key {
        VK_TAB => Some(if shift { VK_LEFT } else { VK_RIGHT }),
        VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_ESCAPE | VK_RETURN
        | VK_SPACE
            if active =>
        {
            Some(key)
        }
        _ => None,
    }
}

unsafe extern "system" fn keyboard(code: i32, msg: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && data != 0 {
        // SAFETY: WH_KEYBOARD_LL supplies this struct for HC_ACTION only.
        let event = unsafe { &*(data as *const KBDLLHOOKSTRUCT) };
        let key = event.vkCode as u16;
        let active = ACTIVE.get();
        if event.flags & LLKHF_UP != 0 {
            if active && matches!(key, VK_LMENU | VK_RMENU | VK_MENU) && post(FINISH, 1) {
                ACTIVE.set(false);
            }
        } else if event.flags & LLKHF_INJECTED == 0 {
            let alt = event.flags & LLKHF_ALTDOWN != 0;
            if alt && (active || key == VK_TAB) {
                let blocked = down(VK_CONTROL) || down(VK_LWIN) || down(VK_RWIN);
                if let Some(action) = navigation(key, active, event.flags, down(VK_SHIFT), blocked)
                {
                    let cancel = action == VK_ESCAPE;
                    let confirm = matches!(action, VK_RETURN | VK_SPACE);
                    let (cmd, param, stay_active) = if cancel {
                        (FINISH, 0, false)
                    } else if confirm {
                        (FINISH, 1, false)
                    } else {
                        (NAVIGATE, usize::from(action), true)
                    };
                    if post(cmd, param) {
                        ACTIVE.set(stay_active);
                        return 1;
                    }
                } else if active
                    && !matches!(
                        key,
                        VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_MENU | VK_LMENU | VK_RMENU
                    )
                    && post(FINISH, 0)
                {
                    ACTIVE.set(false);
                }
            }
        }
    }
    // SAFETY: Alt (including its release) and unrelated shortcuts always pass through.
    unsafe { CallNextHookEx(null_mut(), code, msg, data) }
}

unsafe extern "system" fn wheel(code: i32, msg: WPARAM, data: LPARAM) -> LRESULT {
    // A NOACTIVATE window cannot rely on foreground wheel routing.
    if code == HC_ACTION as i32 && msg as u32 == WM_MOUSEWHEEL && data != 0 && ACTIVE.get() {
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
    hwnd: HWND,
    style: AltTabStyle,
    windows: Vec<RunningWindow>,
    selected: usize,
    scene: Option<Scene>,
    spring: Spring,
    last: Instant,
    next_capture: Instant,
    wheel: HHOOK,
}

impl Drop for Session {
    fn drop(&mut self) {
        unhook(self.wheel);
        // SAFETY: the owning popup is destroyed only after the session ends.
        unsafe {
            KillTimer(self.hwnd, FRAME);
            ShowWindow(self.hwnd, SW_HIDE);
        }
    }
}

impl Session {
    fn start(hwnd: HWND, step: Move) -> Result<Option<Self>> {
        let style = STYLE.get();
        let windows = tracker::enumerate_windows();
        let current = windows.iter().position(|w| w.is_foreground);
        let Some(selected) = select_for_style(style, windows.len(), current, step, 1) else {
            return Ok(None);
        };
        let now = Instant::now();
        let session = Self {
            hwnd,
            style,
            windows,
            selected,
            scene: None,
            spring: Spring::default(),
            last: now,
            next_capture: now,
            wheel: null_mut(),
        };
        // A fast tap can commit straight from the snapshot, before allocating surfaces.
        session.timer(10)?;
        Ok(Some(session))
    }

    fn timer(&self, ms: u32) -> Result<()> {
        // SAFETY: the zero-callback timer posts WM_TIMER to our popup only.
        if unsafe { SetTimer(self.hwnd, FRAME, ms, None) } == 0 {
            return Err(Error::from_thread());
        }
        Ok(())
    }

    fn show(&mut self) -> Result<()> {
        let monitor = super::foreground_monitor_or_cursor_fallback();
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
            )?;
            scene.focus(self.selected, &self.windows[self.selected])?;
            scene.arrange(self.selected, 0.0)?;
            self.scene = Some(scene);
            self.wheel = SetWindowsHookExW(WH_MOUSE_LL, Some(wheel), GetModuleHandleW(null()), 0);
            if self.wheel.is_null() {
                log::warn(format!("Alt+Tab wheel hook: {}", Error::from_thread()));
            }
            ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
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
        if let Some(scene) = &mut self.scene {
            if MOTION.get() {
                self.spring.shift(step);
            }
            self.last = Instant::now();
            self.next_capture = self.last;
            scene.focus(next, &self.windows[next])?;
            scene.arrange(next, self.spring.offset)?;
            self.timer(16)?;
        }
        Ok(())
    }

    fn hover_radial(&mut self, x: f32, y: f32) -> Result<()> {
        if self.style != AltTabStyle::RadialWheel {
            return Ok(());
        }
        let Some(scene) = &mut self.scene else {
            return Ok(());
        };
        let Some(next) = scene
            .layout
            .radial_slice_at(self.windows.len(), self.selected, x, y)
        else {
            return Ok(());
        };
        if next == self.selected {
            return Ok(());
        }
        let prev = self.selected;
        let (_, slices) = scene.layout.radial_window(self.windows.len(), next);
        self.selected = next;
        if MOTION.get() && slices > 1 {
            let n = slices as isize;
            let raw = (next as isize - prev as isize).rem_euclid(n);
            let delta = if raw > n / 2 { raw - n } else { raw };
            self.spring.shift_by(delta as f32);
        }
        self.last = Instant::now();
        scene.focus(next, &self.windows[next])?;
        scene.arrange(next, self.spring.offset)?;
        self.timer(16)
    }

    fn tick(&mut self) -> Result<()> {
        if self.scene.is_none() {
            self.show()?;
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32();
        self.last = now;
        if let Some(scene) = &mut self.scene {
            if self.spring.offset != 0.0 {
                self.spring.tick(dt);
                scene.arrange(self.selected, self.spring.offset)?;
            }
            if self.style.uses_live_capture() && now >= self.next_capture {
                scene.refresh(&self.windows, self.selected)?;
                self.next_capture = now + Duration::from_millis(60);
            }
        }
        let idle_ms = if self.style.uses_live_capture() {
            66
        } else {
            100
        };
        self.timer(if self.spring.offset == 0.0 {
            idle_ms
        } else {
            16
        })
    }

    fn hit(&self, x: f32, y: f32) -> Option<usize> {
        let scene = self.scene.as_ref()?;
        scene.hit(self.windows.len(), self.selected, x, y)
    }
}

fn handle(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    slot: &mut Option<Session>,
) -> Result<Option<usize>> {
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
            *slot = Session::start(hwnd, step)?;
            if slot.is_none() {
                ACTIVE.set(false);
            }
        }
        return Ok(None);
    }
    let Some(session) = slot else { return Ok(None) };
    if msg == WM_MOUSEMOVE {
        session.hover_radial(f32::from(l as i16), f32::from((l >> 16) as i16))?;
        return Ok(None);
    }
    let target = match msg {
        FINISH => (w == 1).then_some(session.selected),
        WM_LBUTTONUP => {
            ACTIVE.set(false);
            session.hit(f32::from(l as i16), f32::from((l >> 16) as i16))
        }
        // A release may arrive between PeekMessage and dispatch. Let the
        // queued FINISH choose commit vs. cancel before tearing down the session.
        WM_TIMER if !ACTIVE.get() => return Ok(None),
        WM_TIMER if down(VK_MENU) => {
            session.tick()?;
            return Ok(None);
        }
        WM_TIMER => {
            ACTIVE.set(false);
            Some(session.selected)
        }
        _ => {
            ACTIVE.set(false);
            None
        }
    };
    let hwnd = target
        .map(|i| &session.windows[i])
        .filter(|window| capture::live(window))
        .map(|window| window.hwnd);
    drop(slot.take());
    Ok(hwnd)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if hwnd == TARGET.get()
        && matches!(
            msg,
            NAVIGATE
                | FINISH
                | WM_TIMER
                | WM_CLOSE
                | WM_DISPLAYCHANGE
                | WM_LBUTTONUP
                | WM_MOUSEMOVE
        )
    {
        let result = SESSION.with(|state| {
            // COM calls may pump messages. Never borrow or destroy a scene reentrantly.
            let Ok(mut slot) = state.try_borrow_mut() else {
                if msg != WM_TIMER && msg != WM_MOUSEMOVE {
                    // SAFETY: these private commands contain only scalar values.
                    unsafe {
                        PostMessageW(hwnd, msg, w, l);
                    }
                }
                return Ok(None);
            };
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
                ACTIVE.set(false);
                drop(slot.take());
            }
            result
        });
        match result {
            Ok(Some(window)) => tracker::activate_window(window),
            Err(error) => log::warn(format!("Alt+Tab overlay: {error}")),
            Ok(None) => {}
        }
        return 0;
    }
    // SAFETY: unhandled messages use the default procedure for this HWND.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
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
