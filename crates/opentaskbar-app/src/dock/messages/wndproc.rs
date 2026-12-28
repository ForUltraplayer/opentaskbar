#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::assigning_clones, clippy::redundant_closure_for_method_calls)]
use crate::dock::flyouts::hide_dock_tooltip;
use crate::dock::run::ShutdownReason;
use crate::dock::wake_scheduler::{WakeBatch, WakeSource};
use crate::dock::*;
use opentaskbar_ui::chip_look::TailAction;
use windows_sys::Win32::System::Shutdown::{EWX_LOGOFF, ExitWindowsEx};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, MA_ACTIVATE, MA_NOACTIVATE, WM_CAPTURECHANGED, WM_COPYDATA,
    WM_ENDSESSION, WM_MOUSEACTIVATE, WM_QUERYENDSESSION, WM_SETTINGCHANGE, WM_SYSCOLORCHANGE,
    WM_THEMECHANGED,
};

const PBT_APMRESUMESUSPEND: u32 = 0x0007;
const PBT_APMRESUMEAUTOMATIC: u32 = 0x0012;

/// # Safety
/// The arguments must be the original power broadcast parameters.
unsafe fn display_power_change(event: u32, lparam: LPARAM) -> Option<bool> {
    if event != PBT_POWERSETTINGCHANGE || lparam == 0 {
        return None;
    }
    // SAFETY: the power setting payload is valid for this dispatch.
    let setting = unsafe { &*(lparam as *const POWERBROADCAST_SETTING) };
    if !guid_eq(setting.PowerSetting, GUID_SESSION_DISPLAY_STATUS) || setting.DataLength == 0 {
        return None;
    }
    let status = if setting.DataLength >= 4 {
        let ptr = std::ptr::addr_of!(setting.Data).cast::<u32>();
        unsafe { ptr.read_unaligned() }
    } else {
        u32::from(setting.Data[0])
    };
    Some(status == 0)
}

/// Returns `true` when clicking the dock should activate it on `WM_MOUSEACTIVATE`
/// so Windows natively light-dismisses an open Start/Search/Quick Settings shell
/// flyout and grants foreground permission for switching to the clicked app.
/// Start and Search button clicks stay `MA_NOACTIVATE` so `WM_LBUTTONDOWN` can
/// still observe whether the shell menu was open before toggling it.
#[must_use]
fn should_activate_on_mouse_down(
    shell_flyout_foreground: bool,
    hit_shell: Option<ShellButton>,
) -> bool {
    shell_flyout_foreground && !matches!(hit_shell, Some(ShellButton::Start | ShellButton::Search))
}

// HWND holding mouse capture for an active right-button gesture. Kept here
// (rather than in `DockState`) because `WM_NCHITTEST` runs before the state
// pointer is resolved and must decide between `HTCLIENT` / `HTTRANSPARENT`
// without touching it. `HTTRANSPARENT` during a right press would let the
// message fall through to Explorer's taskbar and reveal it.
thread_local! {
    // A mirrored release can finish before Windows delivers WM_LBUTTONUP.
    // Each native down (including a double click) authorizes one completion.
    static LEFT_PRESS_OWNER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static RBUTTON_CAPTURE_OWNER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Buttons currently holding capture. Release only when the last one goes up;
    /// a chorded right+left release must not drop capture while right is still down.
    static CAPTURED_BUTTONS: std::cell::Cell<(usize, u8)> = const { std::cell::Cell::new((0, 0)) };
    static INTENTIONAL_CAPTURE_RELEASE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Wakeup hook for an open modal Power Mode flyout when `WM_POWERBROADCAST` or
    /// `WM_APP_POWER_MODE_CHANGED` arrives while `DockWndProcGuard` is held.
    static POWER_MODE_LIVE_WAKEUP: std::cell::RefCell<Option<std::sync::Arc<dyn Fn() + Send + Sync>>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) fn set_power_mode_live_wakeup(cb: Option<std::sync::Arc<dyn Fn() + Send + Sync>>) {
    POWER_MODE_LIVE_WAKEUP.with(|slot| {
        *slot.borrow_mut() = cb;
    });
}

fn wake_power_mode_flyout_reentrant() {
    POWER_MODE_LIVE_WAKEUP.with(|slot| {
        if let Some(cb) = slot.borrow().as_ref() {
            cb();
        }
    });
}
pub(crate) const CAP_LEFT: u8 = 1;
pub(crate) const CAP_RIGHT: u8 = 2;
pub(crate) const CAP_MIDDLE: u8 = 4;

fn apply_dock_profile(settings: &mut DockSettings, profile: &settings::DockProfile) {
    settings.apply_full_profile(profile);
    // Older dock snapshots could contain only geometry and enabled widgets.
    settings.position = profile.position;
    settings.size = profile.size;
    settings.auto_hide = profile.auto_hide;
    if profile.enabled_widgets.is_empty() {
        settings.enabled_widgets.clear();
    }
    // The schema defaults missing lists to empty. A full snapshot always includes
    // these optional settings, so its empty lists represent explicit clears.
    let full_snapshot = profile.is_full_snapshot();
    if full_snapshot {
        if profile.installed_widgets.is_empty() {
            settings.installed_widgets.clear();
        }
        if profile.widget_order.is_empty() {
            settings.widget_order.clear();
        }
        if profile.dock_item_order.is_empty() {
            settings.dock_item_order.clear();
        }
    }
    if full_snapshot || !profile.hidden_apps.is_empty() {
        settings.user_unpinned_apps.clone_from(&profile.hidden_apps);
    }
    settings.extra.extend(profile.extra.clone());
    settings.canonicalize_widget_keys();
    let (show_clock, show_stats) = profile_widget_flags(&settings.enabled_widgets);
    settings.show_clock_widget = show_clock;
    settings.show_system_stats_widget = show_stats;
}

fn captured_buttons(hwnd: HWND) -> u8 {
    let (owner, mask) = CAPTURED_BUTTONS.get();
    if owner == hwnd as usize { mask } else { 0 }
}

pub(crate) fn acquire_capture(hwnd: HWND, button: u8) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetCapture;
    // SetCapture can synchronously notify the previous dock of capture loss.
    unsafe {
        if GetCapture() != hwnd {
            SetCapture(hwnd);
        }
        if GetCapture() != hwnd {
            clear_capture(hwnd);
            return;
        }
    }
    let buttons = captured_buttons(hwnd) | button;
    CAPTURED_BUTTONS.set((hwnd as usize, buttons));
    input_trace::capture_change("acquire", buttons);
}

impl DockState {
    pub(crate) fn release_capture(&self, button: u8) {
        let hwnd = self.hwnd as HWND;
        let buttons = captured_buttons(hwnd);
        if buttons & button == 0 {
            return;
        }
        let next = buttons & !button;
        if next == 0 {
            cancel_capture_for_dock(hwnd);
        } else {
            CAPTURED_BUTTONS.set((self.hwnd, next));
        }
        input_trace::capture_change("release", next);
    }
}

fn clear_capture(hwnd: HWND) {
    if LEFT_PRESS_OWNER.get() == hwnd as usize {
        LEFT_PRESS_OWNER.set(0);
    }
    if CAPTURED_BUTTONS.get().0 == hwnd as usize {
        CAPTURED_BUTTONS.set((0, 0));
    }
    if RBUTTON_CAPTURE_OWNER.get() == hwnd as usize {
        RBUTTON_CAPTURE_OWNER.set(0);
    }
}

pub(crate) fn cancel_capture_for_dock(hwnd: HWND) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetCapture;
    clear_capture(hwnd);
    // SAFETY: capture is thread-local and may have moved to another surface.
    unsafe {
        if GetCapture() == hwnd {
            INTENTIONAL_CAPTURE_RELEASE.set(true);
            ReleaseCapture();
            INTENTIONAL_CAPTURE_RELEASE.set(false);
        }
    }
}

/// Pure hit-test policy: while a right-button gesture is captured, the dock
/// claims the hit even outside the visual pill so the matching `WM_RBUTTONUP`
/// cannot leak to Explorer.
#[must_use]
pub(crate) fn nchit_for_dock(over_dock: bool, right_capture: bool) -> u32 {
    if over_dock || right_capture {
        HTCLIENT
    } else {
        HTTRANSPARENT as u32
    }
}

/// Converts a dock-local DIP point into physical screen pixels using the same
/// window origin as `dock_menu_anchor`, so monitor/DPI work areas and menu
/// alignment are computed from one point.
#[must_use]
pub(crate) fn screen_point_from_dock(left: i32, top: i32, dpi: f32, mx: f32, my: f32) -> POINT {
    let dpi = dpi.max(0.5);
    POINT {
        x: left + (mx * dpi).round() as i32,
        y: top + (my * dpi).round() as i32,
    }
}

/// Dock window procedure. Dispatches to [`dock_wnd_proc`], then scopes the
/// Escape keyboard hook to dock item drags: a message that started (or armed)
/// a drag installs it and the one that ended or cancelled the last drag
/// removes it, so no global keyboard hook runs while nothing is dragged.
pub unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let result = unsafe { dock_wnd_proc(hwnd, msg, wparam, lparam) };
    // A nested call for a window whose outer frame still owns its state must
    // not read it; the outer frame reconciles once it returns.
    if !DockWndProcGuard::is_entered(hwnd as usize) {
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const DockState };
        let drag_active = !ptr.is_null()
            && msg != WM_DESTROY
            // SAFETY: the pointer is the live `DockState` owned by this window
            // and no other frame on this thread is borrowing it.
            && unsafe { &*ptr }.needs_escape_hook();
        sync_escape_hook_for_drag(hwnd as usize, drag_active);
    }
    result
}

unsafe extern "system" fn dock_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == input_trace::WM_INPUT_TRACE_HOOK {
        input_trace::drain_hook_events();
        return 0;
    }
    // Session-end handshake. On QUERY we only consent: restoring here would
    // be wrong if the user cancels the shutdown (the query is per-window;
    // a later veto elsewhere leaves us running untouched). On ENDSESSION
    // the session is really ending (wparam != 0), so run the same restore
    // sequence as WM_CLOSE before the watchdog heartbeat stops.
    // `end_replacement` is idempotent (atomic DONE flag + journal restore),
    // so multiple dock windows and a concurrent WM_CLOSE cannot double-run
    // it. MSIX deployment does not guarantee these messages (it terminates
    // package processes for servicing), which is why the watchdog/journal
    // remain the fallback, this handler only improves the graceful path.
    if msg == WM_QUERYENDSESSION {
        return 1;
    }
    let update_message = UPDATE_SHUTDOWN_MSG.load(Ordering::Acquire);
    if update_message != 0 && msg == update_message {
        if u32::try_from(wparam).is_ok_and(opentaskbar_platform::update::authorize_update_shutdown)
        {
            crate::ui::flyout::dismiss_active_flyout();
            crate::ui::menu::dismiss_active_menu();
            crate::dock::run::prepare_shutdown(ShutdownReason::Update);
            crate::dock::run::end_replacement_for_shutdown();
            unsafe { PostQuitMessage(0) };
            return 1;
        }
        return 0;
    }
    if msg == WM_ENDSESSION && wparam != 0 {
        opentaskbar_widgets_ui::screen_time::flush_shared_screen_time();
        crate::ui::flyout::dismiss_active_flyout();
        crate::ui::menu::dismiss_active_menu();
        crate::dock::run::prepare_shutdown(ShutdownReason::SystemShutdown);
        design::glass_guard::session_ending();
        crate::dock::run::end_replacement_for_shutdown();
        unsafe { PostQuitMessage(0) };
        return 0;
    }
    // A flyout pumps messages while the dock handler that opened it owns the state.
    // Handle shutdown before the reentrancy guard without accessing that state.
    if msg == WM_CLOSE {
        opentaskbar_widgets_ui::screen_time::flush_shared_screen_time();
        crate::ui::flyout::dismiss_active_flyout();
        crate::ui::menu::dismiss_active_menu();
        crate::dock::run::prepare_shutdown(ShutdownReason::WindowClose);
        crate::dock::run::end_replacement_for_shutdown();
        unsafe { PostQuitMessage(0) };
        return 0;
    }
    // Validate incoming external commands synchronously so `SendMessageTimeoutW` returns
    // immediately (`1` = accepted, `0` = ignored/rejected) without blocking on modal UI or
    // aliasing `&mut DockState`.
    if msg == WM_COPYDATA {
        // SAFETY: Win32 guarantees `lparam` is valid for the synchronous duration of `WM_COPYDATA`.
        let Some(command) =
            (unsafe { crate::platform::command_bridge::parse_copydata_command(lparam) })
        else {
            return 0;
        };
        if matches!(
            command,
            opentaskbar_core::external_command::ExternalCommand::Quit
        ) {
            opentaskbar_widgets_ui::screen_time::flush_shared_screen_time();
            crate::ui::flyout::dismiss_active_flyout();
            crate::ui::menu::dismiss_active_menu();
            crate::dock::run::prepare_shutdown(ShutdownReason::ExternalQuit);
            crate::dock::run::end_replacement_for_shutdown();
            unsafe { PostQuitMessage(0) };
            return 1;
        }
        if matches!(
            command,
            opentaskbar_core::external_command::ExternalCommand::ToggleFlyout { .. }
        ) && crate::ui::flyout::is_active_flyout_open()
        {
            crate::ui::flyout::dismiss_active_flyout();
            return 1;
        }
        crate::dock::run::enqueue_external_command(command);
        // SAFETY: posting to this dock's own window on the UI thread.
        unsafe {
            let _ = PostMessageW(hwnd, WM_APP_EXTERNAL_COMMAND, 0, 0);
        }
        return 1;
    }
    if msg == WM_APP_TRAY_ACTIVATE {
        tray::finish_window_activation(hwnd as usize, wparam);
        return 0;
    }
    let Some(_guard) = DockWndProcGuard::try_enter(hwnd as usize) else {
        // A nested dispatch cannot borrow DockState. Stop the hook immediately
        // and let the owner unwind before clearing the rest of the gesture.
        if matches!(
            msg,
            WM_CAPTURECHANGED
                | windows_sys::Win32::UI::WindowsAndMessaging::WM_CANCELMODE
                | WM_LBUTTONUP
                | drag_input::DRAG_UP
                | drag_input::DRAG_COMMIT
        ) && !INTENTIONAL_CAPTURE_RELEASE.get()
            && (captured_buttons(hwnd) != 0
                || drag_input::is_armed(hwnd as usize)
                || drag_input::release_pending(hwnd as usize))
            && (!matches!(msg, drag_input::DRAG_UP | drag_input::DRAG_COMMIT)
                || wparam == drag_input::generation())
        {
            drag_input::cancel(hwnd as usize);
            cancel_capture_for_dock(hwnd);
            defer_dock_message(
                hwnd as usize,
                drag_input::DRAG_ABORT,
                drag_input::generation(),
            );
            return 0;
        }
        if msg == crate::dock::screen_time::WM_APP_SCREEN_TIME_FOREGROUND
            && opentaskbar_platform::screen_time::is_hook_owner(hwnd as usize)
        {
            opentaskbar_widgets_ui::screen_time::record_foreground(wparam);
            return 0;
        }
        // A modal loop can span a lock or sleep while DockState is borrowed.
        if matches!(
            msg,
            WM_POWERBROADCAST | WM_WTSSESSION_CHANGE | crate::dock::screen_time::WM_TIMECHANGE
        ) && opentaskbar_platform::screen_time::is_hook_owner(hwnd as usize)
        {
            let event = wparam as u32;
            let display_off = if msg == WM_POWERBROADCAST {
                unsafe { display_power_change(event, lparam) }
            } else {
                None
            };
            let slot = opentaskbar_widgets_ui::screen_time::shared_screen_time();
            if let Ok(mut guard) = slot.try_lock()
                && let Some(tracker) = guard.as_mut()
            {
                let now = std::time::Instant::now();
                let (today, seconds) = opentaskbar_widgets::screen_time::local_now();
                let idle = opentaskbar_platform::screen_time::idle_millis().unwrap_or(0);
                match msg {
                    WM_WTSSESSION_CHANGE => match event {
                        WTS_SESSION_LOCK | WTS_SESSION_LOGOFF => {
                            tracker.set_locked(true, now, today, seconds, idle);
                        }
                        WTS_SESSION_UNLOCK => {
                            tracker.set_locked(false, now, today, seconds, idle);
                            tracker.set_display_off(false, now, today, seconds, idle);
                        }
                        _ => {}
                    },
                    WM_POWERBROADCAST if event == crate::dock::screen_time::PBT_APMSUSPEND => {
                        tracker.on_suspend(now, today, seconds, idle);
                    }
                    WM_POWERBROADCAST
                        if matches!(event, PBT_APMRESUMESUSPEND | PBT_APMRESUMEAUTOMATIC) =>
                    {
                        tracker.on_resume(now, today);
                        tracker.set_display_off(false, now, today, seconds, idle);
                    }
                    WM_POWERBROADCAST => {
                        if let Some(off) = display_off {
                            tracker.set_display_off(off, now, today, seconds, idle);
                        }
                    }
                    crate::dock::screen_time::WM_TIMECHANGE => {
                        tracker.on_clock_change(now, today, seconds, idle);
                    }
                    _ => {}
                }
            }
        }
        // If an external Command Palette / launcher activates while a modal flyout or
        // context menu is pumping messages on this dock, dismiss our popup immediately
        // without borrowing `DockState`.
        let shellhook_msg = SHELLHOOK_MSG.load(Ordering::Relaxed);
        if msg != 0
            && msg == shellhook_msg
            && matches!(
                wparam,
                HSHELL_WINDOWACTIVATED_CODE | HSHELL_RUDEAPPACTIVATED_CODE
            )
            && crate::platform::launcher_compat::should_dismiss_popups_now(
                crate::platform::launcher_compat::is_enabled(),
                crate::platform::launcher_compat::is_launcher_hwnd(lparam as HWND)
                    || crate::platform::launcher_compat::is_launcher_foreground(),
            )
        {
            crate::ui::flyout::dismiss_active_flyout();
            crate::ui::menu::dismiss_active_menu();
        }
        // A reentrant call must not consume the VSync pending flag: it is cleared
        // only in the normal WM_APP_VSYNC handler. Re-post at most once so the
        // VSync producer cannot stall with `tick_pending` stuck true, and a
        // re-post loop can never spin forever.
        if msg == WM_APP_VSYNC {
            let repost = VSYNC_REPOST_PENDING
                .with(|pending| layout::vsync_repost_allowed(pending.replace(true)));
            if repost {
                // SAFETY: re-posting the tick message to this dock's own window.
                if unsafe { PostMessageW(hwnd, msg, wparam, lparam) } == 0 {
                    dcomp::log_graphics_error(
                        "PostMessageW VSync repost failed",
                        format_args!("hwnd={hwnd:?}"),
                    );
                }
            } else {
                // Record the dropped VSync tick so exiting the modal guard recovers
                // `tick_pending` with one fresh WM_APP_VSYNC instead of stalling permanently.
                mark_vsync_dropped(hwnd as usize);
            }
        }
        if msg == WM_APP_POWER_MODE_CHANGED
            || (msg == WM_POWERBROADCAST
                && crate::platform::power_mode::is_power_mode_broadcast(wparam, lparam))
        {
            wake_power_mode_flyout_reentrant();
            return if msg == WM_POWERBROADCAST { 1 } else { 0 };
        }
        if msg == WM_APP_DISMISS_POPUPS {
            crate::ui::flyout::dismiss_active_flyout();
            crate::ui::menu::dismiss_active_menu();
            return 0;
        }
        if msg == WM_APP_GENIE_WINDOW_ACTION {
            // Dismiss any modal flyout or context menu holding `DockWndProcGuard`
            // and re-post the Genie action once the guard unwinds so queued
            // Alt+Tab window switches are never stranded.
            crate::ui::flyout::dismiss_active_flyout();
            crate::ui::menu::dismiss_active_menu();
            mark_genie_action_dropped(hwnd as usize);
            return 0;
        }
        if matches!(
            msg,
            WM_REFRESH_DISPLAY
                | windows_sys::Win32::UI::WindowsAndMessaging::WM_DISPLAYCHANGE
                | windows_sys::Win32::UI::WindowsAndMessaging::WM_DPICHANGED
        ) {
            let dpi = if msg == windows_sys::Win32::UI::WindowsAndMessaging::WM_DISPLAYCHANGE {
                0
            } else {
                wparam
            };
            defer_dock_message(hwnd as usize, WM_REFRESH_DISPLAY, dpi);
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        if msg == WM_APP_NATIVE_BAR || work_area_changed(msg, wparam) {
            defer_dock_message(hwnd as usize, WM_APP_NATIVE_BAR, 0);
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    if msg == WM_CREATE {
        if lparam != 0 {
            let cs = unsafe { &*(lparam as *const CREATESTRUCTW) };
            if !cs.lpCreateParams.is_null() {
                if SHELLHOOK_MSG.load(Ordering::Relaxed) == 0 {
                    let shell_msg = unsafe { RegisterWindowMessageW(wide("SHELLHOOK").as_ptr()) };
                    SHELLHOOK_MSG.store(shell_msg, Ordering::Relaxed);
                }
                // SAFETY: registers this main dock window for shell hook messages.
                let registered = unsafe { RegisterShellHookWindow(hwnd) };
                if alt_tab_3d::trace::enabled() {
                    // RegisterShellHookWindow documents only the BOOL result;
                    // GetLastError has no documented meaning here.
                    alt_tab_3d::trace::event(
                        0,
                        "shell-hook",
                        &[
                            ("dock", alt_tab_3d::trace::hex(hwnd as usize)),
                            ("registered", (registered != 0).to_string()),
                        ],
                    );
                }
            }
        }
        return 0;
    }
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DockState };
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *ptr };

    // Windows can broadcast several notifications for one appearance change.
    // Rebuild each dock when its effective light/dark mode or high contrast pair
    // changed, or when the accent/neutral ramp changed without a polarity flip.
    if matches!(msg, WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE) {
        let appearance = SystemAppearance::read(state.settings.theme);
        let palette_changed = opentaskbar_design::theme::windows_palette_differs(
            &opentaskbar_design::windows_palette::read_for(appearance.is_dark),
        );
        if state.applied_appearance() != appearance || palette_changed {
            // SAFETY: the dock HWND belongs to this thread.
            if unsafe { PostMessageW(hwnd, WM_APP_SYSTEM_THEME_CHANGED, 0, 0) } == 0 {
                opentaskbar_core::log::error("Could not queue system theme change");
            }
        }
    }

    if work_area_changed(msg, wparam) {
        // Leaves the synchronous broadcast first; repeats end in one comparison.
        // SAFETY: a pointer-free message to this thread's own dock window.
        unsafe { PostMessageW(hwnd, WM_APP_NATIVE_BAR, 0, 0) };
    }

    if msg != 0 && msg == state.reload_msg {
        if wparam != state.hwnd {
            // A save broadcasts once per dock window and palette notifications can
            // add more; coalesce them into one idle reload instead of rebuilding
            // every surface per message.
            if layout::claim_deferred_reload(&mut state.settings_broadcast_pending)
                && unsafe { PostMessageW(hwnd, WM_APP_SETTINGS_RELOAD, 0, 0) } == 0
            {
                state.settings_broadcast_pending = false;
            }
        }
        return 0;
    }
    let hotkey_capture_msg = HOTKEY_CAPTURE_MSG.load(Ordering::Relaxed);
    if msg != 0 && msg == hotkey_capture_msg {
        if HOTKEY_OWNER.get() == state.hwnd {
            if wparam != 0 {
                HOTKEYS_SUSPENDED.set(true);
                unregister_global_hotkeys(hwnd);
                unsafe {
                    SetTimer(hwnd, TIMER_HOTKEY_CAPTURE, 2000, None);
                }
            } else {
                HOTKEYS_SUSPENDED.set(false);
                unsafe {
                    let _ = KillTimer(hwnd, TIMER_HOTKEY_CAPTURE);
                }
                register_global_hotkeys(hwnd, &state.settings);
            }
        }
        return 0;
    }
    let shellhook_msg = SHELLHOOK_MSG.load(Ordering::Relaxed);
    if msg != 0 && msg == shellhook_msg {
        state.handle_shell_hook(wparam, lparam as usize);
        return 0;
    }

    match msg {
        drag_input::DRAG_ABORT => {
            if wparam == drag_input::generation() {
                state.clear_pointer_press();
            }
            0
        }
        drag_input::DRAG_TARGET => {
            if widget_transfer::target_point(hwnd as usize, wparam).is_some() {
                // The target resolves the gap and transfer payload together
                // from this frame's unshifted, ordered cells.
                state.update_visuals();
            }
            0
        }
        drag_input::DRAG_MOVE | drag_input::DRAG_UP | drag_input::DRAG_COMMIT => {
            if msg == drag_input::DRAG_MOVE && !drag_input::is_armed(hwnd as usize) {
                // A previous target may need to clear its feedback.
                state.update_visuals();
                return 0;
            }
            if wparam != drag_input::generation() {
                return 0;
            }
            if msg != drag_input::DRAG_MOVE && state.consume_escaped_release() {
                state.end_app_drag_ghost();
                drag_input::cancel(hwnd as usize);
                state.finish_widget_pointer_capture();
                state.reconcile_pointer_after_interaction();
                state.update_visuals();
                return 0;
            }
            let point = if msg == drag_input::DRAG_MOVE {
                drag_input::take_move(hwnd as usize, wparam)
            } else {
                drag_input::take_up(hwnd as usize, wparam, lparam)
            };
            if let Some(point) = point {
                if msg != drag_input::DRAG_MOVE {
                    LEFT_PRESS_OWNER.set(0);
                }
                let mut local = point;
                // SAFETY: ScreenToClient converts the supplied local POINT in place.
                if unsafe { ScreenToClient(hwnd, &raw mut local) } != 0 {
                    let mx = local.x as f32 / state.dpi;
                    let my = local.y as f32 / state.dpi;
                    if msg != drag_input::DRAG_COMMIT {
                        state.handle_mouse_move(mx, my);
                    }
                    if msg != drag_input::DRAG_MOVE {
                        if msg == drag_input::DRAG_UP
                            && drag_input::defer_cross_surface_drop(hwnd as usize, point)
                        {
                            return 0;
                        }
                        drag_input::with_drop_point(point, || {
                            state.handle_lbutton_up(mx, my);
                        });
                        drag_input::cancel(hwnd as usize);
                        state.finish_widget_pointer_capture();
                        state.reconcile_pointer_after_interaction();
                    }
                } else if msg != drag_input::DRAG_MOVE {
                    state.end_app_drag_ghost();
                    let _ = state.cancel_active_drag();
                    let _ = state.consume_escaped_release();
                    state.finish_widget_pointer_capture();
                    state.reconcile_pointer_after_interaction();
                }
            }
            0
        }
        WM_APP_SYSTEM_THEME_CHANGED => {
            // Posted only when polarity or the Windows palette actually changed.
            crate::ui::flyout::dismiss_active_flyout();
            // Several WM_SETTINGCHANGE notifications can queue this message
            // before the first reload applies; re-check so duplicates are no-ops.
            let appearance = SystemAppearance::read(state.settings.theme);
            if state.applied_appearance() != appearance
                || opentaskbar_design::theme::windows_palette_differs(
                    &opentaskbar_design::windows_palette::read_for(appearance.is_dark),
                )
            {
                state.reload_settings_live();
            }
            0
        }
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: loword_i16(lparam) as i32,
                y: hiword_i16(lparam) as i32,
            };
            unsafe {
                ScreenToClient(hwnd, &mut pt);
            }
            let mx = pt.x as f32 / state.dpi;
            let my = pt.y as f32 / state.dpi;
            let right_capture = RBUTTON_CAPTURE_OWNER.with(|owner| owner.get() == hwnd as usize);
            // While a screen-capture overlay owns the foreground, the dock
            // must not claim the hit test: returning HTTRANSPARENT here keeps
            // the selection drag (and hover/magnification) out of the dock
            // even before the WS_EX_TRANSPARENT style transition lands.
            // A button gesture already captured by the dock keeps its hit.
            let capture_active = !right_capture
                && captured_buttons(hwnd) == 0
                && crate::platform::win32::capture_overlay_present(&state.monitor);
            let over_dock = !capture_active && state.hit_test_dips(mx, my);
            if !over_dock && state.pointer_over_content {
                // An HTTRANSPARENT point gets no WM_MOUSEMOVE or reliable leave, so this
                // is the only notice that the pointer left the dock for the headroom.
                // The region changes outside hit testing.
                state.pointer_over_content = false;
                // SAFETY: posting to this dock's own window.
                if unsafe { PostMessageW(hwnd, WM_APP_INPUT_REGION, 0, 0) } == 0 {
                    dcomp::log_graphics_error(
                        "PostMessageW WM_APP_INPUT_REGION failed",
                        format_args!("hwnd={hwnd:?}"),
                    );
                }
            }
            nchit_for_dock(over_dock, right_capture) as LRESULT
        }
        WM_SETCURSOR => {
            let cursor_id = if state.hovered_resize.is_some() || state.resize_drag.is_some() {
                IDC_SIZEWE
            } else if state.edit.hand_cursor()
                || state.hovered_shell.is_some()
                || state.hovered_idx.is_some()
                || state.hovered_tray
                || state.hovered_tray_pin.is_some()
                || state.hovered_bin
                || state.hovered_stack.is_some()
                || state.hovered_widget.is_some()
                || state.hovered_scroll.is_some()
                || state.widget_drag.is_some()
                || state.stack_drag.is_some()
                || state.tray_drag.is_some()
            {
                IDC_HAND
            } else {
                IDC_ARROW
            };
            unsafe {
                SetCursor(LoadCursorW(std::ptr::null_mut(), cursor_id));
            }
            1
        }
        WM_LBUTTONDBLCLK => {
            if input_trace::enabled() {
                let mx = loword_i16(lparam) / state.dpi;
                let my = hiword_i16(lparam) / state.dpi;
                input_trace::button(
                    "dock",
                    "dblclk",
                    hwnd,
                    lparam,
                    Some(state.hit_test_dips(mx, my)),
                    Some(state),
                );
            }
            let mx = loword_i16(lparam) / state.dpi;
            let my = hiword_i16(lparam) / state.dpi;
            if !state.edit.active() && state.hit_resize_edge(mx, my).is_some() {
                state.settings.dock_custom_width_dips = None;
                if let Err(error) = state.save_settings_change(&settings::settings_path()) {
                    opentaskbar_core::log::error(format!("Could not save dock width: {error}"));
                }
                state.sync_window_bounds();
                state.update_visuals();
            } else {
                // `CS_DBLCLKS` is registered solely so double-clicking a resize edge
                // resets custom dock width. Rapid clicks elsewhere on the dock (within
                // Windows's double-click window, e.g. back-to-back app / Genie toggles)
                // must still press like `WM_LBUTTONDOWN` instead of dropping before up.
                if escape_click_latch_pending() {
                    clear_escape_click_latch();
                    return 0;
                }
                state.clear_keyboard_navigation(true);
                LEFT_PRESS_OWNER.set(hwnd as usize);
                state.handle_lbutton_down(mx, my);
                if state.drag.is_some() || state.widget_drag.is_some() {
                    drag_input::arm(hwnd as usize);
                }
                state.tray_double_press = state.pressed_tray_pin.is_some()
                    && state.pressed_tray_pin == state.last_tray_click;
                state.last_tray_click = None;
                if crate::platform::start_menu_state::is_open() {
                    crate::platform::start_menu_state::on_dock_activated();
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            if drag_input::is_armed(hwnd as usize) {
                return 0;
            }
            let mx_px = loword_i16(lparam);
            let my_px = hiword_i16(lparam);
            let mx = mx_px / state.dpi;
            let my = my_px / state.dpi;
            // 1000 Hz mice repeat the same point many times; hit testing and
            // animation wake-ups must run only for a genuinely new coordinate.
            if layout::mouse_move_coalesce(&mut state.last_mouse_move, mx, my) {
                // The glass hover light aims at most once per coalesced move;
                // its follow spring glides on the frame tick (1 commit/frame).
                state.aim_glass_light(mx_px, my_px);
                // Ambient mode: pointer activity over the dock restores it immediately.
                if state.ambient_opacity < 1.0 {
                    state.set_ambient_dim(false);
                }
                // Re-entry cancels the pending 400 ms delayed hide.
                unsafe { KillTimer(hwnd, TIMER_HIDE_DELAY) };
                state.handle_mouse_move(mx, my);
            }
            // Still drain a pending flyout armed by the hover-intent timer.
            state.open_pending_hover_flyout();
            0
        }
        WM_MOUSELEAVE => {
            // The light freezes in place and fades out gently (instantly
            // with motion off); nothing re-rasterizes.
            state.exit_glass_light();
            state.handle_mouse_leave();
            0
        }
        WM_MOUSEACTIVATE => {
            let result = if crate::dock::autohide::dock_input_transparent(
                state.target_hidden,
                state.drag.is_some()
                    || state.stack_drag.is_some()
                    || state.widget_drag.is_some()
                    || state.tray_drag.is_some(),
                state.resize_drag.is_some(),
                state.scroll_pan.is_some(),
            ) {
                MA_NOACTIVATE as isize
            } else {
                let mut pt = POINT { x: 0, y: 0 };
                unsafe {
                    GetCursorPos(&mut pt);
                    ScreenToClient(hwnd, &mut pt);
                }
                let mx = pt.x as f32 / state.dpi;
                let my = pt.y as f32 / state.dpi;
                if should_activate_on_mouse_down(
                    tracker::is_shell_flyout_foreground(),
                    state.hit_shell_button(mx, my),
                ) {
                    MA_ACTIVATE as isize
                } else {
                    MA_NOACTIVATE as isize
                }
            };
            input_trace::mouse_activate("dock", hwnd, result);
            result
        }
        WM_LBUTTONDOWN => {
            if input_trace::enabled() {
                let mx = loword_i16(lparam) / state.dpi;
                let my = hiword_i16(lparam) / state.dpi;
                input_trace::button(
                    "dock",
                    "down",
                    hwnd,
                    lparam,
                    Some(state.hit_test_dips(mx, my)),
                    Some(state),
                );
            }
            if state.display_off {
                state.update_suspension_state(state.session_locked, false);
            }
            // Swallow a press queued after an Escape-cancelled drag: it must not
            // re-arm the grab. The latch re-arms for that gesture's release only
            // while the button is still down; a later fresh press clears it so
            // one swallowed press can never cascade into a second.
            if escape_click_latch_pending() {
                clear_escape_click_latch();
                return 0;
            }
            let mx = loword_i16(lparam) / state.dpi;
            let my = hiword_i16(lparam) / state.dpi;
            state.clear_keyboard_navigation(true);
            state.last_tray_click = None;
            state.tray_double_press = false;
            LEFT_PRESS_OWNER.set(hwnd as usize);
            state.handle_lbutton_down(mx, my);
            if state.drag.is_some() || state.widget_drag.is_some() {
                drag_input::arm(hwnd as usize);
            }
            // The dock can take focus while WS_EX_NOACTIVATE suppresses the
            // foreground hook; notify the start-menu state module so Start's cached state is refreshed
            // (after the down snapshot was taken). Gate on cached state so the
            // live validation inside the API never runs on an ordinary click.
            if crate::platform::start_menu_state::is_open() {
                crate::platform::start_menu_state::on_dock_activated();
            }
            0
        }
        WM_LBUTTONUP => {
            if LEFT_PRESS_OWNER.get() != hwnd as usize || drag_input::release_pending(hwnd as usize)
            {
                return 0;
            }
            LEFT_PRESS_OWNER.set(0);
            input_trace::button("dock", "up", hwnd, lparam, None, Some(state));
            drag_input::cancel(hwnd as usize);
            if state.consume_escaped_release() {
                state.evaluate_auto_hide();
                state.update_visuals();
                return 0;
            }
            let mx = loword_i16(lparam) / state.dpi;
            let my = hiword_i16(lparam) / state.dpi;
            state.handle_lbutton_up(mx, my);
            state.finish_widget_pointer_capture();
            state.reconcile_pointer_after_interaction();
            0
        }
        WM_MBUTTONDOWN => {
            let mx = loword_i16(lparam) / state.dpi;
            let my = hiword_i16(lparam) / state.dpi;
            state.clear_keyboard_navigation(true);
            state.handle_mbutton_down(mx, my);
            0
        }
        WM_MBUTTONUP => {
            let mx = loword_i16(lparam) / state.dpi;
            let my = hiword_i16(lparam) / state.dpi;
            state.handle_mbutton_up(mx, my);
            0
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let horizontal = msg == WM_MOUSEHWHEEL;
            let delta = ((wparam >> 16) & 0xffff) as i16;
            // Wheel messages carry *screen* coordinates in lParam.
            let mut pt = POINT {
                x: loword_i16(lparam) as i32,
                y: hiword_i16(lparam) as i32,
            };
            unsafe {
                ScreenToClient(hwnd, &mut pt);
            }
            let mx = pt.x as f32 / state.dpi;
            let my = pt.y as f32 / state.dpi;
            // The `WH_MOUSE_LL` route usually delivers the same notch first:
            // one physical notch must fire exactly once.
            if state.wheel_dedup.accept(
                layout::WheelSource::Window,
                delta,
                horizontal,
                Instant::now(),
            ) {
                state.handle_mouse_wheel(mx, my, delta, horizontal);
            }
            0
        }
        WM_RBUTTONDOWN => {
            let mx = loword_i16(lparam) / state.dpi;
            let my = hiword_i16(lparam) / state.dpi;
            state.clear_keyboard_navigation(true);
            state.disarm_hover_intent();
            state.hover_flyout_pending = None;
            // Hit-test from the press coordinates: a stale hover target after a
            // reveal/modal close must not suppress the wrong widget.
            if let Some(wid) = state.widget_at(mx, my) {
                state.widget_runtime.hover.suppress(&wid, Instant::now());
            }
            // Capture the matching up message. Without it a right release over
            // Explorer can raise the Windows taskbar context menu.
            acquire_capture(hwnd, CAP_RIGHT);
            if captured_buttons(hwnd) & CAP_RIGHT != 0 {
                RBUTTON_CAPTURE_OWNER.set(hwnd as usize);
            }
            0
        }
        WM_CAPTURECHANGED | windows_sys::Win32::UI::WindowsAndMessaging::WM_CANCELMODE => {
            if msg != WM_CAPTURECHANGED {
                cancel_capture_for_dock(hwnd);
            }
            input_trace::capture_change("capture-changed", captured_buttons(hwnd));
            // Capture can be lost without a matching button-up (window teardown,
            // another app calling SetCapture). Never keep claiming hit-tests or
            // interaction locks that would pin auto-hide open forever.
            clear_capture(hwnd);
            drag_input::cancel(hwnd as usize);
            let intentional = INTENTIONAL_CAPTURE_RELEASE.with(std::cell::Cell::get);
            if !intentional {
                state.clear_pointer_press();
            }
            0
        }
        WM_RBUTTONUP => {
            let owned = RBUTTON_CAPTURE_OWNER.with(|owner| {
                if owner.get() == hwnd as usize {
                    owner.set(0);
                    true
                } else {
                    false
                }
            });
            if owned {
                state.release_capture(CAP_RIGHT);
            }
            let mx = loword_i16(lparam) / state.dpi;
            let my = hiword_i16(lparam) / state.dpi;
            state.handle_rbutton_up(mx, my);
            if crate::platform::start_menu_state::is_open() {
                crate::platform::start_menu_state::on_dock_activated();
            }
            state.reconcile_pointer_after_interaction();
            0
        }
        WM_TOUCH => {
            let events =
                unsafe { crate::touch::win32::decode_wm_touch(hwnd, wparam, lparam, state.dpi) };
            for decoded in events {
                state.handle_touch(decoded);
            }
            0
        }
        WM_DROPFILES => {
            state.handle_drop_files(wparam);
            0
        }
        external_drop::WM_APP_DRAG_HOVER_DOCK | external_drop::WM_APP_DRAG_HOVER_PREVIEW => {
            state.update_drag_hover(
                POINT {
                    x: wparam as i32,
                    y: lparam as i32,
                },
                msg == external_drop::WM_APP_DRAG_HOVER_PREVIEW,
            );
            0
        }
        external_drop::WM_APP_DRAG_HOVER_LEAVE => {
            state.cancel_drag_hover();
            0
        }
        external_drop::WM_APP_EXTERNAL_FILE_DROP => {
            for dropped in external_drop::take_pending(hwnd as usize) {
                state.handle_external_file_drop(
                    dropped.files,
                    POINT {
                        x: dropped.screen_x,
                        y: dropped.screen_y,
                    },
                );
            }
            0
        }
        WM_APP_VSYNC => {
            state.handle_dock_vsync();
            0
        }
        WM_APP_DOCK_ESCAPE => {
            if state.dismiss_edit_mode() || state.cancel_active_drag() {
                state.evaluate_auto_hide();
            }
            0
        }
        WM_APP_DOCK_ACCESSIBLE_INVOKE => {
            state.invoke_accessible(wparam);
            0
        }
        WM_APP_NATIVE_BAR => {
            state.refresh_native_bar();
            0
        }
        WM_APP_SHELL_RESTARTED => {
            state.shell_restarted();
            0
        }
        WM_APP_SHOW_DESKTOP => {
            if wparam == 0 {
                state.toggle_show_desktop();
            } else {
                state.toggle_show_desktop_for_monitor(wparam);
            }
            0
        }
        WM_APP_SHOW_DESKTOP_SHORTCUT => {
            state.toggle_show_desktop_from_shortcut(wparam);
            0
        }
        WM_APP_SHELL_WINDOW_EVENT => {
            state.handle_shell_hook(wparam, lparam as usize);
            0
        }
        WM_APP_WINDOW_MOVED => {
            crate::dock::run::clear_window_move_pending();
            if !state.is_suspended() {
                state.window_snapshot_dirty = true;
                if state.sync_slots(true) {
                    state.update_visuals();
                }
            }
            0
        }
        WM_APP_WINDOW_SNAPSHOT => {
            if state.window_snapshot_in_flight && !state.is_suspended() && state.sync_slots(true) {
                state.update_visuals();
                state.evaluate_auto_hide();
            }
            0
        }
        WM_APP_ICONS => {
            if state.sync_live_tray_icons() {
                state.update_visuals();
            }
            state.drain_loaded_icons();
            0
        }
        WM_APP_PREVIEW_LEAVE => {
            if state.hovered_idx.is_none() {
                state.schedule_preview_hide();
            }
            state.evaluate_auto_hide();
            0
        }
        WM_APP_STARTUP_DEFERRED => {
            state.apply_deferred_startup();
            0
        }
        WM_APP_WINKEY_REVEAL => {
            if state.is_suspended() {
                return 0;
            }
            let now = Instant::now();
            // Refresh fullscreen state immediately before monitor scoping so a
            // newly launched fullscreen app is never missed by the 1 s throttle.
            state.refresh_fullscreen_state_now(now);
            if WIN_KEY_REVEAL_GATE.load(Ordering::Relaxed)
                && !crate::platform::start_menu_state::closed_recently(now)
            {
                // Multi-monitor scoping: prefer the monitor snapshotted on Win
                // *keydown* (in `wparam`, before Shell/Start steals foreground),
                // falling back to the live foreground/cursor monitor if `0`.
                let target_monitor = if wparam != 0 {
                    wparam
                } else {
                    foreground_monitor_or_cursor_fallback()
                };
                if crate::dock::autohide::should_arm_win_key_reveal_on_monitor(
                    state.fullscreen_on_own_monitor,
                    target_monitor,
                    state.monitor.handle,
                ) {
                    state.arm_win_key_reveal();
                }
            }
            state.evaluate_auto_hide();
            if !state.target_hidden {
                // Re-assert top-of-topmost Z-order so a dock revealed from
                // `SW_HIDE` over a fullscreen app or Start does not stay buried.
                state.raise_dock_topmost_for_user_reveal();
            }
            0
        }
        WM_APP_WINKEY_START_TOGGLE => {
            // Alone Win tap whose keyup the LL hook swallowed: act only on
            // the dock owning the keydown-snapshotted monitor, through the
            // same toggle the Start button uses (pre-positioned cloaked
            // canvas + SC_TASKLIST open / verified close). Every dock gets
            // the post; non-matching monitors ignore it.
            let target_monitor = if wparam != 0 {
                wparam
            } else {
                foreground_monitor_or_cursor_fallback()
            };
            if state.monitor.handle == target_monitor {
                state.toggle_start_menu(true);
            }
            0
        }
        WM_APP_START_MENU_STATE => {
            if state.is_suspended() {
                return 0;
            }
            // Posted by `notify_start_menu_state_changed` from the Start-menu
            // WinEvent hook: wakes hidden docks instantly on Start open/close.
            let open = wparam != 0;
            if !open {
                // Dismissing Start (clicking the fullscreen app, tapping Win
                // again) ends the hold immediately, while a fresh Win tap with
                // Start closed still gets the full grace window.
                state.win_key_reveal_until = None;
            }
            state.evaluate_auto_hide();
            if open && !state.target_hidden {
                // Promote to top-of-topmost right after Start finishes uncloaking.
                state.raise_dock_topmost();
            }
            0
        }
        WM_APP_EDGE_REVEAL => {
            if crate::platform::launcher_compat::should_suppress_edge_reveal(
                state.settings.command_palette_compat_enabled,
                crate::platform::launcher_compat::is_launcher_foreground(),
            ) {
                return 0;
            }
            // Posted by the WH_MOUSE_LL hook: the hidden dock is HTTRANSPARENT,
            // so edge motion cannot reach it through ordinary mouse messages.
            // Each dock judges the point against its own monitor and edge.
            let (x, y) = layout::unpack_cursor_point(lparam);
            let at_edge = state.cursor_at_dock_edge(effective_edge(&state.settings), x, y);
            if crate::dock::autohide::edge_reveal_requested(
                at_edge,
                state.target_hidden,
                state.fullscreen_on_own_monitor,
            ) {
                // The policy must decide before changing hit testing; queued edge
                // messages must never expose a fullscreen-suppressed HWND.
                state.evaluate_auto_hide();
            }
            0
        }
        WM_APP_WIN_SLOT => {
            if wparam == crate::dock::run::WIN_TRAY_FOCUS {
                state.start_tray_keyboard_navigation();
            } else {
                state.activate_slot_by_hotkey(wparam, lparam != 0);
            }
            0
        }
        WM_APP_VOLUME_KEY => {
            state.handle_volume_key(wparam);
            0
        }
        WM_APP_APP_VOLUME => {
            state.handle_app_volume_answer();
            0
        }
        WM_APP_VOLUME_CHANGED => {
            state.handle_volume_notification();
            0
        }
        WM_APP_AUDIO_ENDPOINT_CHANGED => {
            state.handle_audio_endpoint_changed();
            0
        }
        WM_APP_POWER_MODE_CHANGED => {
            state.handle_power_mode_notification();
            0
        }
        WM_APP_OVERLAY_ICONS => {
            if !state.is_suspended() {
                state.update_visuals();
            }
            0
        }
        WM_APP_INPUT_REGION => {
            state.sync_input_region();
            0
        }
        WM_APP_EXTERNAL_FOREGROUND => {
            alt_tab_3d::on_foreground(hwnd as usize);
            state.note_external_foreground();
            if let Some(host) = crate::platform::start_menu_state::search_host_for(state.hwnd)
                && !win32::is_window_on_monitor(host, state.monitor.handle)
            {
                state.request_flyout_anchor(FlyoutKind::Search);
            }
            state.on_genie_activation_event();
            0
        }
        WM_APP_EXTERNAL_COMMAND => {
            for command in crate::dock::run::drain_external_commands() {
                state.execute_external_command(command);
            }
            0
        }
        WM_APP_DISMISS_POPUPS => {
            crate::ui::flyout::dismiss_active_flyout();
            crate::ui::menu::dismiss_active_menu();
            0
        }
        WM_APP_GENIE_WINDOW_ACTION => {
            use crate::dock::run::QueuedGenieAction;
            while let Some(command) = crate::dock::run::take_genie_action(hwnd as usize) {
                let action = match command {
                    QueuedGenieAction::Native(action) => action,
                    QueuedGenieAction::Visual(visual) => {
                        if alt_tab_3d::trace::enabled() {
                            let mut fields = alt_tab_3d::trace::foreground_fields();
                            fields.push(("dock", alt_tab_3d::trace::hex(hwnd as usize)));
                            alt_tab_3d::trace::gesture_event(
                                visual.trace(),
                                "genie-visual",
                                &fields,
                            );
                        }
                        state.animate_activated_window(visual);
                        continue;
                    }
                };
                match action {
                    crate::dock::run::GenieWindowAction::Activate { hwnd, pid } => {
                        let _ = state.activate_window_with_genie(hwnd, pid, None);
                    }
                    crate::dock::run::GenieWindowAction::ActivateOrToggle { hwnd, pid } => {
                        let _ = state.activate_or_toggle_window_with_genie(hwnd, pid, None);
                    }
                    crate::dock::run::GenieWindowAction::Close { hwnd, pid } => {
                        if !state.close_window_with_genie(hwnd, pid, None)
                            && !tracker::close_window_verified(hwnd, pid)
                        {
                            let error_message = opentaskbar_core::i18n::t(
                                opentaskbar_core::i18n::Key::ErrorAppGracefulClose,
                            );
                            if std::thread::Builder::new()
                                .name("genie-window-close".into())
                                .spawn(move || {
                                    if !crate::platform::win32_helpers::close_window_via_uia(
                                        hwnd, pid,
                                    ) {
                                        tray::show_action_error(0, error_message);
                                    }
                                })
                                .is_err()
                            {
                                tray::show_action_error(
                                    0,
                                    opentaskbar_core::i18n::t(
                                        opentaskbar_core::i18n::Key::ErrorAppGracefulClose,
                                    ),
                                );
                            }
                        }
                    }
                }
            }
            0
        }
        WM_APP_EXTERNAL_MINIMIZE => {
            if lparam == 0 {
                state.capture_external_minimize_snapshot(wparam);
            } else {
                state.note_external_foreground();
                state.on_genie_activation_event();
            }
            0
        }
        WM_APP_FULLSCREEN_RECHECK => {
            if !state.is_suspended() {
                state.recheck_fullscreen_now();
                // SAFETY: re-arming this dock's own one-shot timer on its UI thread.
                unsafe { SetTimer(hwnd, TIMER_FULLSCREEN_RECHECK, FULLSCREEN_RECHECK_MS, None) };
            }
            0
        }
        WM_APP_SETTINGS_RELOAD => {
            // Idle half: save + reload only once per coalesced request.
            let reloaded = state.flush_deferred_settings_reload();
            if layout::take_deferred_reload(&mut state.settings_broadcast_pending) && !reloaded {
                state.reload_settings_live();
            }
            0
        }
        WM_APP_GRAPHICS_FAULT => {
            state.handle_graphics_fault();
            0
        }
        WM_APP_WHEEL_ROUTE => {
            // Coordinate-only wheel route: hit-test on this UI thread against
            // the dock's own rects (never from the low-level hook).
            let horizontal = (wparam & 1) != 0;
            let delta = (wparam >> 1) as u32 as i16;
            let (x, y) = layout::unpack_cursor_point(lparam);
            let point = POINT { x, y };
            let target = unsafe { WindowFromPoint(point) };
            let root = unsafe { GetAncestor(target, GA_ROOT) };
            if target.is_null() || root != hwnd {
                return 0;
            }
            let mut pt = POINT { x, y };
            unsafe {
                ScreenToClient(hwnd, &mut pt);
            }
            let mx = pt.x as f32 / state.dpi;
            let my = pt.y as f32 / state.dpi;
            if state.hit_test_dips(mx, my)
                && state.wheel_dedup.accept(
                    layout::WheelSource::Hook,
                    delta,
                    horizontal,
                    Instant::now(),
                )
            {
                state.handle_mouse_wheel(mx, my, delta, horizontal);
            }
            0
        }
        WM_APP_NOTIFICATION_BADGE => {
            state.drain_notification_badges();
            0
        }
        WM_APP_ATTENTION_RELAY => {
            // The main dock saw an app flash; show it on this monitor's dock too.
            if matches!(wparam, HSHELL_FLASH_CODE | HSHELL_REDRAW_CODE) {
                if alt_tab_3d::trace::relevant() {
                    alt_tab_3d::trace::event(
                        alt_tab_3d::trace::correlation(),
                        "attention-relay",
                        &[
                            ("dock", alt_tab_3d::trace::hex(hwnd as usize)),
                            ("event", alt_tab_3d::trace::hex(wparam)),
                            ("target", alt_tab_3d::trace::hex(lparam as usize)),
                        ],
                    );
                }
                state.handle_shell_hook(wparam, lparam as usize);
            }
            0
        }
        WM_APP_RECYCLE_BIN_REFRESH => {
            if state.refresh_widgets() {
                state.update_visuals();
            }
            0
        }
        WM_APP_FOLDER_SNAPSHOT => {
            state.drain_folder_snapshots();
            0
        }
        WM_APP_SHELL_FLYOUT => {
            let kind = flyout_kind_from_code(wparam);
            // The message carries the originating dock HWND. The worker
            // discovers the native Search or Control Center window separately.
            crate::on_shell_flyout_opened(kind, lparam as usize);
            0
        }
        WM_HOTKEY => {
            match wparam as i32 {
                HOTKEY_LAUNCHER_ID => {
                    state.request_flyout_anchor(FlyoutKind::Search);
                    opentaskbar_shell::taskbar::open_search_with_owner(state.hwnd);
                }
                HOTKEY_DOCK_ID => {
                    // The dock hotkey starts keyboard navigation (Tab / arrows move
                    // between slots, Enter launches, Escape returns focus).
                    state.start_keyboard_navigation();
                }
                HOTKEY_ISLAND_TOGGLE => state.toggle_island_from_hotkey(),
                _ => {}
            }
            0
        }
        WM_KEYDOWN => {
            // Bit 30: the key was already down, so this is the key repeat.
            state.handle_key_down(wparam as u16, lparam & (1 << 30) != 0);
            0
        }
        windows_sys::Win32::UI::WindowsAndMessaging::WM_DISPLAYCHANGE
        | windows_sys::Win32::UI::WindowsAndMessaging::WM_DPICHANGED
        | WM_REFRESH_DISPLAY => {
            input_trace::event(
                "display-change",
                &[
                    ("hwnd", input_trace::fmt_hwnd(hwnd)),
                    ("message", msg.to_string()),
                    ("dpi_x", (wparam & 0xffff).to_string()),
                    ("dpi_y", ((wparam >> 16) & 0xffff).to_string()),
                ],
            );
            // Per-monitor taskbars are recreated when the topology or DPI
            // changes; cached Explorer tray handles must not survive it.
            opentaskbar_shell::native_tray::invalidate_discovery_cache();
            if msg != windows_sys::Win32::UI::WindowsAndMessaging::WM_DPICHANGED {
                state.widget_runtime.on_display_change(&state.settings);
            }
            let dpi = (wparam & 0xffff) as u32;
            let dpi_changed = msg != windows_sys::Win32::UI::WindowsAndMessaging::WM_DISPLAYCHANGE
                && dpi != 0
                && state.all_monitors.iter().any(|monitor| {
                    monitor.handle == state.monitor.handle
                        && (monitor.dpi_scale * 96.0).round() as u32 != dpi
                });
            state.check_display_change(dpi_changed);
            if !crate::dock::run::rebuild_pending() {
                state.refresh_native_bar();
            }
            if msg == WM_REFRESH_DISPLAY {
                return 0;
            }
            // SAFETY: forward the original, unchanged window message to default processing.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        windows_sys::Win32::UI::WindowsAndMessaging::WM_DEVICECHANGE => {
            // A device was added, removed, or re-enumerated (for example a Bluetooth
            // peripheral connected/disconnected or a wireless mouse switched to its cable):
            // re-probe wireless batteries now instead of waiting for the next poll.
            // Bursts of notifications coalesce into one queued refresh.
            let event = wparam as u32;
            if matches!(
                event,
                windows_sys::Win32::UI::WindowsAndMessaging::DBT_DEVNODES_CHANGED
                    | windows_sys::Win32::UI::WindowsAndMessaging::DBT_DEVICEARRIVAL
                    | windows_sys::Win32::UI::WindowsAndMessaging::DBT_DEVICEREMOVECOMPLETE
            ) && state.settings.is_widget_enabled("bluetoothbattery")
            {
                state
                    .widget_runtime
                    .refresh_bluetooth_devices_forced(&state.settings);
            }
            1
        }
        WM_POWERBROADCAST => {
            let event = wparam as u32;
            if let Some(off) = unsafe { display_power_change(event, lparam) } {
                state.update_suspension_state(state.session_locked, off);
            } else if matches!(event, PBT_APMRESUMESUSPEND | PBT_APMRESUMEAUTOMATIC) {
                if state.display_off {
                    state.update_suspension_state(state.session_locked, false);
                }
                if !state.is_secondary {
                    state.widget_runtime.on_screen_time_resume(&state.settings);
                }
            } else if event == crate::dock::screen_time::PBT_APMSUSPEND && !state.is_secondary {
                state.widget_runtime.on_screen_time_suspend();
            }
            if crate::platform::power_mode::is_power_mode_broadcast(wparam, lparam) {
                state.handle_power_mode_notification();
            }
            1
        }
        crate::dock::screen_time::WM_TIMECHANGE => {
            if !state.is_secondary {
                state.widget_runtime.on_screen_time_clock_change();
            }
            0
        }
        crate::dock::screen_time::WM_APP_SCREEN_TIME_FOREGROUND => {
            state.handle_screen_time_foreground(wparam);
            0
        }
        WM_WTSSESSION_CHANGE => {
            let event = wparam as u32;
            if matches!(
                event,
                WTS_SESSION_LOGOFF | WTS_SESSION_LOCK | WTS_SESSION_UNLOCK
            ) {
                // A logoff/logon or secure-desktop transition can restart the
                // shell; cached tray handles are only valid within one session.
                opentaskbar_shell::native_tray::invalidate_discovery_cache();
            }
            if matches!(event, WTS_SESSION_LOGOFF | WTS_SESSION_LOCK) {
                // A keyup lost across the secure desktop can leave a synthetic
                // modifier held down; release before the session is suspended.
                opentaskbar_shell::taskbar::release_held_keys();
                // Same for this process's hook bookkeeping and Alt+Tab
                // gesture: the physical key-ups never arrive while locked.
                crate::dock::run::reset_input_state_after_session();
                crate::dock::alt_tab_3d::disable();
                state.update_suspension_state(true, state.display_off);
            }
            if matches!(
                event,
                WTS_SESSION_LOGOFF | WTS_SESSION_LOCK | WTS_SESSION_UNLOCK
            ) {
                state.reset_transient_ui();
            }
            if event == WTS_SESSION_UNLOCK {
                // A secure-desktop transition can drop key-ups and unregister
                // hotkeys. Release *physical* left/right modifiers with real
                // Win32 key-up injection, then the shell's generic key cleanup,
                // re-register both hotkeys and resync the cached state.
                crate::platform::shell_shortcuts_ex::release_stuck_modifiers();
                opentaskbar_shell::taskbar::release_held_keys();
                // The switcher was dropped on lock; recreate it if enabled.
                crate::dock::alt_tab_3d::apply_settings(&state.settings);
                if !state.is_secondary {
                    register_global_hotkeys(hwnd, &state.settings);
                }
                state.resync_foreground_after_session();
                // Unlocking the interactive session guarantees the display is active;
                // clear any missed display-off state so timers always resume.
                state.update_suspension_state(false, false);
            }
            0
        }
        WM_TIMER if wparam == TIMER_APP_VOLUME_TIP => {
            state.clear_app_volume_tip();
            0
        }
        WM_TIMER if wparam == TIMER_EDIT_HOLD => {
            state.check_edit_hold(Instant::now());
            0
        }
        WM_TIMER if wparam == TIMER_HOTKEY_CAPTURE => {
            HOTKEYS_SUSPENDED.set(false);
            unsafe {
                let _ = KillTimer(hwnd, TIMER_HOTKEY_CAPTURE);
            }
            if HOTKEY_OWNER.get() == state.hwnd {
                register_global_hotkeys(hwnd, &state.settings);
            }
            0
        }
        WM_TIMER if wparam == TIMER_GLASS_LOOK => {
            // SAFETY: the timer belongs to this dock window.
            unsafe { KillTimer(hwnd, TIMER_GLASS_LOOK) };
            state.update_visuals();
            0
        }
        WM_TIMER if wparam == TIMER_SIZE_SETTLE => {
            state.settle_live_resize();
            0
        }
        WM_TIMER if wparam == TIMER_GRAPHICS_RECOVERY => {
            unsafe {
                let _ = KillTimer(hwnd, TIMER_GRAPHICS_RECOVERY);
            }
            state.handle_graphics_fault();
            0
        }
        WM_TIMER if wparam == TIMER_DRAG_MERGE => {
            unsafe {
                let _ = KillTimer(hwnd, TIMER_DRAG_MERGE);
            }
            if state.is_suspended() {
                return 0;
            }
            if let Some(mut drag) = state.drag
                && drag.active
                && let Some(cand) = drag.merge_candidate
                && cand != drag.idx
                && state.slots.get(cand).is_some_and(|s| !s.is_exiting())
            {
                drag.merge_target = Some(cand);
                state.drag = Some(drag);
                state.ensure_animation();
                state.update_visuals();
            }
            0
        }
        WM_TIMER if wparam == TIMER_REVEALED_GUARD => {
            if state.is_suspended() {
                return 0;
            }
            // Never mark overlap dirty here: the 200 ms tick must not turn into a
            // cross-process window scan (nor a Start-process validation).
            state.evaluate_auto_hide_guard();
            0
        }
        WM_TIMER if wparam == TIMER_MOTION_SETTLE => {
            // A native auto-hide flight finished (or a reversal moved its
            // deadline): finalize the slide, sync the native HWND state and
            // leave no timer behind.
            state.on_motion_settle();
            0
        }
        WM_TIMER if wparam == TIMER_HOVER_INTENT => {
            if state.is_suspended()
                || (state.fullscreen_on_own_monitor && state.target_hidden)
                || crate::platform::launcher_compat::should_suppress_edge_reveal(
                    state.settings.command_palette_compat_enabled,
                    crate::platform::launcher_compat::is_launcher_foreground(),
                )
            {
                return 0;
            }
            state.tick_widget_hover();
            state.open_pending_hover_flyout();
            0
        }
        WM_TIMER if wparam == TIMER_HIDE_DELAY => {
            // Pointer stayed outside for the full `AutoHideDelayMs` window.
            unsafe { KillTimer(hwnd, TIMER_HIDE_DELAY) };
            if state.is_suspended() {
                return 0;
            }
            state.evaluate_auto_hide();
            0
        }
        WM_TIMER if wparam == TIMER_DRAG_HOVER => {
            state.finish_drag_hover();
            0
        }
        WM_TIMER if wparam == TIMER_PREVIEW_SHOW => {
            unsafe {
                let _ = KillTimer(hwnd, TIMER_PREVIEW_SHOW);
            }
            if state.is_suspended()
                || crate::platform::launcher_compat::should_suppress_edge_reveal(
                    state.settings.command_palette_compat_enabled,
                    crate::platform::launcher_compat::is_launcher_foreground(),
                )
            {
                state.preview_pending_idx = None;
                return 0;
            }
            if let Some(idx) = state.preview_pending_idx.take()
                && state.hovered_idx == Some(idx)
            {
                state.show_preview_for_slot(idx);
            }
            0
        }
        WM_TIMER if wparam == TIMER_PREVIEW_HIDE => {
            unsafe {
                let _ = KillTimer(hwnd, TIMER_PREVIEW_HIDE);
            }
            if state.is_suspended() {
                return 0;
            }
            if !state.is_cursor_over_dock_or_preview() {
                state.hide_preview_now();
                state.hover_mouse_x = None;
                state.hovered_idx = None;
                state.evaluate_auto_hide();
                state.ensure_animation();
                state.update_visuals();
            }
            0
        }
        WM_TIMER if wparam == TIMER_PREVIEW_WATCH => {
            if state.is_suspended() {
                unsafe {
                    let _ = KillTimer(hwnd, TIMER_PREVIEW_WATCH);
                }
                return 0;
            }
            if state
                .preview
                .as_deref()
                .and_then(|p| p.try_borrow().ok())
                .is_some_and(|p| p.is_visible())
            {
                // Cold-source registrations that failed at show time get a
                // bounded retry on each watch tick while the preview is open,
                // instead of staying blank until the next hover.
                if let Some(mut preview) = state
                    .preview
                    .as_deref()
                    .and_then(|p| p.try_borrow_mut().ok())
                {
                    preview.retry_failed_thumbnails();
                }
                if !state.is_cursor_over_dock_or_preview() {
                    state.hide_preview_now();
                    state.hover_mouse_x = None;
                    state.hovered_idx = None;
                    state.evaluate_auto_hide();
                    state.ensure_animation();
                    state.update_visuals();
                }
            } else {
                unsafe {
                    let _ = KillTimer(hwnd, TIMER_PREVIEW_WATCH);
                }
            }
            0
        }
        WM_TIMER if wparam == TIMER_SCHEDULER => {
            if state.is_suspended() {
                return 0;
            }
            // Only a timer whose earliest deadline has actually passed may
            // consume it; a stale or duplicate WM_TIMER must not run the next
            // source up to one interval early.
            if let Some(due) = state.wakes.take_due_if_ready(Instant::now()) {
                state.run_due_wakes_batch(due);
            } else {
                state.arm_wake_timer();
            }
            0
        }
        WM_TIMER if wparam == TIMER_WIDGETS => {
            // Posted for an immediate widget refresh (startup, fresh telemetry);
            // the periodic timer is now the coalesced TIMER_SCHEDULER.
            if state.is_suspended() {
                return 0;
            }
            state.tick_widgets();
            0
        }
        WM_TIMER if wparam == TIMER_FULLSCREEN_RECHECK => {
            // SAFETY: stopping this dock's own one-shot timer on its UI thread.
            unsafe { KillTimer(hwnd, TIMER_FULLSCREEN_RECHECK) };
            if !state.is_suspended() {
                state.recheck_fullscreen_now();
            }
            0
        }
        WM_TIMER if wparam == TIMER_WIDGET_ANIM => {
            if state.is_suspended() {
                return 0;
            }
            if dynamic_island::is_modal_flyout_active() {
                if state.tick_and_repaint_live_chips() {
                    state.update_visuals();
                }
                return 0;
            }
            if state.widget_drag.is_some_and(|d| d.active) {
                return 0;
            }
            // A hidden or fullscreen-covered dock parks the timer instead of
            // repainting chips nobody can see.
            if state.widget_anim_gate_open()
                && state.widget_anim_wanted()
                && !state.is_animating()
                && state.refresh_widgets_animation()
            {
                // As in `tick_widgets`: a repainted chip surface alone keeps hit
                // testing valid, and a resize already invalidated the layout.
                state.draw_frame(None);
            }
            // Re-armed after the repaint so the next tick lands on the next phase step.
            state.sync_widget_anim_timer();
            0
        }
        WM_TIMER if wparam == TIMER_WINDOW_CREATION => {
            state.handle_window_creation_timer();
            0
        }
        crate::dock::clipboard_history::WM_CLIPBOARDUPDATE => {
            state.capture_clipboard_history();
            0
        }
        WM_DESTROY => {
            // The accessible children outlive the paint loop that owns their
            // geometry; tear them down while the dock still exists.
            state.accessible.borrow_mut().clear(hwnd);
            state.end_app_drag_ghost();
            drag_input::cancel(hwnd as usize);
            widget_transfer::unregister_surface(hwnd as usize);
            external_drop::unregister(hwnd as usize);
            hide_dock_tooltip(hwnd as usize);
            state.cancel_genie(false);
            crate::ui::flyout::dismiss_active_flyout();
            sync_escape_hook_for_drag(hwnd as usize, false);
            state.set_clipboard_history_listener(false);
            state.power_mode_watcher = None;
            if !state.is_secondary {
                set_power_mode_live_wakeup(None);
                sync_keyboard_hook(false);
                // Unhook on this thread, then persist the batched tracker data.
                state.screen_time_hook = None;
                opentaskbar_widgets_ui::screen_time::flush_shared_screen_time();
            }
            if let Some(fallback) = &state.wake_fallback {
                fallback.cancel();
            }
            unsafe {
                KillTimer(hwnd, TIMER_SCHEDULER);
                KillTimer(hwnd, TIMER_PREVIEW_SHOW);
                KillTimer(hwnd, TIMER_PREVIEW_HIDE);
                KillTimer(hwnd, TIMER_PREVIEW_WATCH);
                KillTimer(hwnd, TIMER_WIDGET_ANIM);
                KillTimer(hwnd, TIMER_REVEALED_GUARD);
                KillTimer(hwnd, TIMER_HOVER_INTENT);
                KillTimer(hwnd, TIMER_HIDE_DELAY);
                KillTimer(hwnd, TIMER_HOTKEY_CAPTURE);
                KillTimer(hwnd, TIMER_DRAG_MERGE);
                KillTimer(hwnd, TIMER_WINDOW_CREATION);
                if state.session_notifications_registered {
                    let _ = WTSUnRegisterSessionNotification(hwnd);
                    state.session_notifications_registered = false;
                }
                if state.power_notify != 0 {
                    let _ = UnregisterPowerSettingNotification(state.power_notify);
                    state.power_notify = 0;
                }
                if state.shell_hook_registered {
                    let _ = DeregisterShellHookWindow(hwnd);
                    state.shell_hook_registered = false;
                }
            }
            if let Ok(mut anchors) = SHELL_BUTTON_ANCHORS.lock() {
                retain_dock(&mut anchors, state.hwnd);
            }
            state.window_close_timer_ms = None;
            state.window_close_fast_until = None;
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Explorer moved, resized, showed or hid a taskbar, or some AppBar changed.
const fn work_area_changed(msg: u32, wparam: WPARAM) -> bool {
    msg == WM_SETTINGCHANGE
        && wparam == windows_sys::Win32::UI::WindowsAndMessaging::SPI_SETWORKAREA as usize
}

impl DockState {
    fn retry_taskbar_start(&mut self) {
        if !crate::taskbar_consent::replacement_enabled() {
            self.taskbar_start_retries = 0;
            return;
        }
        self.taskbar_start_retries -= 1;
        let auto_hide = self.settings.auto_hide != AutoHideMode::Disabled;
        let height = if self.monitor.is_primary {
            self.effective.reserved_strip_px(&self.settings, self.dpi)
        } else {
            0
        };
        let start = opentaskbar_shell::taskbar::begin_replacement(self.hwnd, auto_hide, height);
        self.taskbar_start_retries =
            crate::dock::run::taskbar_started(start, self.taskbar_start_retries);
        if !crate::taskbar_consent::replacement_enabled() {
            opentaskbar_core::log::warn(
                "The native taskbar could not be replaced; leaving it available.",
            );
        }
    }

    /// Physical screen point of a dock-local DIP coordinate.
    pub(crate) fn click_screen_point(&self, mx: f32, my: f32) -> POINT {
        let (left, top, _, _) = self.dock_screen_rect();
        screen_point_from_dock(left, top, self.dpi, mx, my)
    }

    /// Menu anchor for a right click: the clicked icon's column on a bottom/top
    /// dock (or its row on a side dock), with the pill's vertical bounds and
    /// edge so the menu still opens outside the visible dock.
    pub(crate) fn menu_anchor_for_click(
        &self,
        mx: f32,
        my: f32,
    ) -> Option<crate::ui::menu::MenuAnchor> {
        let base = self.dock_menu_anchor()?;
        let pill = self.visible_pill_screen_rect()?;
        // Shell buttons have no app slot; anchor the menu to the clicked cell
        // instead of falling back to GetCursorPos with a whole-pill rect.
        if let Some(shell) = self.hit_shell_button(mx, my) {
            // Republish first so a resize whose bounds were unchanged cannot
            // leave a stale registry rect behind; the menu then tracks the
            // button's current painted cell.
            self.refresh_shell_button_anchors();
            let anchor = self.shell_button_screen_anchor(shell);
            return Some(crate::ui::menu::MenuAnchor {
                visible_rect: windows::Win32::Foundation::RECT {
                    left: anchor.0,
                    top: anchor.1,
                    right: anchor.2,
                    bottom: anchor.3,
                },
                edge: base.edge,
            });
        }
        let (tray_rc, _, _) = self.right_widget_rects_dips();
        if let Some(index) = self.hit_tray_pin(tray_rc, mx, my)
            && let Some(tray) = tray_rc
        {
            let cell = tray_pin_cell(self.size_profile().cell);
            let count = self.tray_pin_visuals.len();
            let (left, _, right, _) = tray_pin_rect(tray, cell, self.widget_gap(), count, index);
            let (pill_left, _, _, _) = self.live_pill_geometry();
            return Some(crate::ui::menu::MenuAnchor {
                visible_rect: windows::Win32::Foundation::RECT {
                    left: pill.left + ((left - pill_left) * self.dpi).round() as i32,
                    top: pill.top,
                    right: pill.left + ((right - pill_left) * self.dpi).round() as i32,
                    bottom: pill.bottom,
                },
                edge: base.edge,
            });
        }
        let idx = self.app_slot_at(mx, my)?;
        let (pill_left, _, _, _) = self.live_pill_geometry();
        let center = self.live_slot_center_x(idx);
        let cx = pill.left + ((center - pill_left) * self.dpi).round() as i32;
        let half = (self.size_profile().cell * 0.5 * self.dpi).round() as i32;
        Some(crate::ui::menu::MenuAnchor {
            visible_rect: windows::Win32::Foundation::RECT {
                left: cx - half,
                top: pill.top,
                right: cx + half,
                bottom: pill.bottom,
            },
            edge: base.edge,
        })
    }

    /// After a modal menu / picker closes, Explorer briefly reasserts its own
    /// taskbar. Re-hide it from the primary dock just like the poll tick does.
    pub(crate) fn reassert_taskbar_hidden_after_modal(&self) {
        if !self.is_secondary {
            let _ = opentaskbar_shell::taskbar::ensure_hidden();
        }
        // The context menu just closed: give back its transient GDI/D2D
        // working-set pages (throttled by `maybe_trim_working_set`).
        maybe_trim_working_set();
    }

    pub(crate) fn handle_rbutton_up(&mut self, mx: f32, my: f32) {
        if self.dismiss_edit_mode() {
            return;
        }
        let point = self.click_screen_point(mx, my);
        let anchor = self.menu_anchor_for_click(mx, my);
        let this = &mut *self;
        crate::ui::menu::with_explicit_menu_origin(point, anchor, move || {
            let _modal_guard = dynamic_island::ModalFlyoutGuard::enter();
            this.handle_rbutton_up_at(mx, my);
        });
        // A menu command that reloaded the settings could not repaint while the
        // menu guard was held; finish that now instead of at the next widget tick.
        if self
            .widget_visuals
            .iter()
            .any(|widget| widget.last_key.is_empty())
        {
            let stale_count = self
                .widget_visuals
                .iter()
                .filter(|widget| widget.last_key.is_empty())
                .count();
            opentaskbar_core::log::debug(format!(
                "Repainting {stale_count} dock widget chip(s) after modal menu guard release."
            ));
            self.refresh_widgets_interaction();
            self.update_visuals();
        }
        if let Some(ref mut island) = self.dynamic_island {
            island.render_pending_after_modal();
        }
    }

    fn handle_rbutton_up_at(&mut self, mx: f32, my: f32) {
        self.hide_preview_now();
        // A context menu owns the pointer interaction until it closes. Hide
        // both the in-window fallback and the shared popup immediately so a
        // stale hover label cannot remain beside the menu.
        self.hide_tooltip_for_flyout();
        // Cancel and suppress any armed widget hover-intent so right-clicking a widget or
        // keeping its context menu open never pops the widget's flyout behind/after the menu.
        self.disarm_hover_intent();
        self.hover_flyout_pending = None;
        if let Some(wid) = self.widget_at(mx, my) {
            self.widget_runtime.hover.suppress(&wid, Instant::now());
        }

        let sm = self.live_scroll_metrics();
        let (tray_rc, bin_rc, wrects) = self.right_widget_rects_dips();
        if let Some(index) = self.hit_stack(mx, my) {
            self.show_stack_context_menu(index);
            return;
        }
        if let Some(index) = self.hit_tray_pin(tray_rc, mx, my)
            && let Some(path) = self.active_tray_pins.get(index).cloned()
        {
            let click_point = self.click_screen_point(mx, my);
            self.hover_flyout_open = true;
            let unpin = tray::show_pinned_app_menu(
                self.hwnd,
                self.is_dark,
                &self.settings,
                &path,
                click_point,
                self.dock_menu_anchor(),
            );
            self.reassert_taskbar_hidden_after_modal();
            self.hover_flyout_open = false;
            if unpin {
                self.set_background_pin(&path, false);
            }
            return;
        }
        if self.hit_rect_in_dock_viewport(&sm, bin_rc, mx, my) {
            self.hover_flyout_open = true;
            let action = win32::show_recycle_bin_context_menu(
                self.hwnd,
                self.is_dark,
                &self.settings,
                self.dock_menu_anchor(),
            );
            self.reassert_taskbar_hidden_after_modal();
            self.hover_flyout_open = false;
            match action {
                RecycleBinAction::Open => {
                    self.launch_app_on_dock("shell:RecycleBinFolder".to_owned(), None, false);
                }
                RecycleBinAction::Empty => {
                    widgets::empty_recycle_bin(self.hwnd, WM_APP_RECYCLE_BIN_REFRESH);
                    self.refresh_widgets_throttled();
                    self.update_visuals();
                }
                RecycleBinAction::None => {}
            }
            return;
        }
        if let Some((widget_index, _)) = wrects
            .iter()
            .find(|(_, rc)| self.hit_rect_in_dock_viewport(&sm, Some(*rc), mx, my))
        {
            let Some(wid) = self
                .widget_visuals
                .get(*widget_index)
                .map(|widget| widget.id.clone())
            else {
                return;
            };
            self.widget_runtime
                .hover
                .suppress(wid.as_str(), Instant::now());
            // Additional finance instance chips (`currency:EUR-TRY`, `crypto:SOL`,
            // `stockmarket:NVDA`) belong to their catalog widget for placement/settings/menu labels.
            let owner = match widgets::canonical_widget_id(wid.as_str()) {
                "currency" => "currency",
                "crypto" => "crypto",
                "stockmarket" => "stockmarket",
                _ => wid.as_str(),
            };
            let reset_label = loc::t(loc::Key::Reset);
            let sound_label =
                loc::t(loc::Key::RadioSettings.args(&[loc::t(loc::Key::LauncherSound)]));
            let display_label = loc::t(loc::Key::DisplayOpenSettings);
            let focus_label = loc::t(loc::Key::FocusMode);
            let secondary_label = match wid.as_str() {
                "stopwatch" | "countdown" | "focus" => Some(reset_label),
                "audio" => Some(sound_label.as_str()),
                "brightness" => Some(display_label),
                "quicksettings" => Some(focus_label),
                _ => None,
            };
            let visible: Vec<String> = self
                .movable_content_cells()
                .into_iter()
                .map(|cell| cell.token)
                .collect();
            let token = format!(
                "widget:{}",
                settings::canonical_widget_setting_id(wid.as_str())
            );
            let position = visible
                .iter()
                .position(|key| layout::content_token_matches(key, &token));
            let can_move_earlier = position.is_some_and(|pos| pos > 0);
            let can_move_later = position.is_some_and(|pos| pos + 1 < visible.len());
            self.hover_flyout_open = true;
            let action = win32::show_widget_context_menu(
                self.hwnd,
                self.is_dark,
                owner,
                secondary_label,
                &self.all_monitors,
                None,
                can_move_earlier,
                can_move_later,
                &self.settings,
                self.dock_menu_anchor(),
                &crate::platform::widget_settings_menu_label(owner),
            );
            self.reassert_taskbar_hidden_after_modal();
            self.hover_flyout_open = false;
            self.disarm_hover_intent();
            self.hover_flyout_pending = None;
            self.widget_runtime
                .hover
                .suppress(wid.as_str(), Instant::now());
            match action {
                WidgetContextAction::ScreenshotInstant => {
                    let _ = crate::widgets::widget_screenshot::handle_screenshot_flyout_action(
                        crate::widgets::widget_screenshot::SCREENSHOT_ACTION_INSTANT,
                    );
                }
                WidgetContextAction::ScreenshotRecord => {
                    let _ = crate::widgets::widget_screenshot::handle_screenshot_flyout_action(
                        crate::widgets::widget_screenshot::SCREENSHOT_ACTION_RECORD,
                    );
                }
                WidgetContextAction::ScreenshotSnip => {
                    let _ = crate::widgets::widget_screenshot::handle_screenshot_flyout_action(
                        crate::widgets::widget_screenshot::SCREENSHOT_ACTION_SNIP,
                    );
                }
                WidgetContextAction::PlaceAllDisplays => {
                    crate::dock::dynamic_island::set_widget_context_placement(
                        &mut self.settings,
                        owner,
                        opentaskbar_core::dynamic_island::WidgetPlacementTarget::All,
                    );
                    if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                        opentaskbar_core::log::error(format!(
                            "Could not place widget {wid} on Dynamic Island: {error}"
                        ));
                    } else {
                        self.reload_settings_live();
                        if self.reload_msg != 0 {
                            unsafe {
                                let _ = PostMessageW(HWND_BROADCAST, self.reload_msg, self.hwnd, 0);
                            }
                        }
                    }
                }
                WidgetContextAction::PlaceOnDisplay(idx) => {
                    if let Some(mon) = self.all_monitors.get(idx) {
                        crate::dock::dynamic_island::set_widget_context_placement(
                            &mut self.settings,
                            owner,
                            opentaskbar_core::dynamic_island::WidgetPlacementTarget::Display(
                                mon.settings_id().to_owned(),
                            ),
                        );
                        if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                            opentaskbar_core::log::error(format!(
                                "Could not place widget {wid} on display: {error}"
                            ));
                        } else {
                            self.reload_settings_live();
                            if self.reload_msg != 0 {
                                unsafe {
                                    let _ =
                                        PostMessageW(HWND_BROADCAST, self.reload_msg, self.hwnd, 0);
                                }
                            }
                        }
                    }
                }
                WidgetContextAction::MoveToTaskbar => {
                    crate::dock::dynamic_island::set_widget_context_placement(
                        &mut self.settings,
                        owner,
                        opentaskbar_core::dynamic_island::WidgetPlacementTarget::Disabled,
                    );
                    if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                        opentaskbar_core::log::error(format!(
                            "Could not move widget {wid} to the taskbar: {error}"
                        ));
                    }
                    self.reload_settings_live();
                }
                WidgetContextAction::MoveEarlier | WidgetContextAction::MoveLater => {
                    if let Some(position) = position {
                        let insertion = if action == WidgetContextAction::MoveEarlier {
                            position.saturating_sub(1)
                        } else {
                            (position + 2).min(visible.len())
                        };
                        self.settings.dock_item_order = layout::move_content_token(
                            &self.settings.dock_item_order,
                            &visible,
                            &token,
                            insertion,
                        );
                        self.persist_pin_order();
                        self.hover_rest_sm = None;
                        self.update_visuals();
                    }
                }
                WidgetContextAction::Remove => {
                    let accounts = self.email_accounts();
                    edit_mode::remove_widget(&mut self.settings, &accounts, wid.as_str());
                    if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                        opentaskbar_core::log::error(format!(
                            "Could not remove widget {wid}: {error}"
                        ));
                    } else {
                        self.reload_settings_live();
                        if self.reload_msg != 0 {
                            // SAFETY: notify sibling docks on other monitors asynchronously.
                            if unsafe {
                                PostMessageW(HWND_BROADCAST, self.reload_msg, self.hwnd, 0)
                            } == 0
                            {
                                opentaskbar_core::log::warn(
                                    "Could not broadcast settings reload after widget removal.",
                                );
                            }
                        }
                    }
                }
                WidgetContextAction::Secondary => {
                    if let Some(outcome) = self
                        .widget_runtime
                        .handle_secondary_click(wid.as_str(), &mut self.settings)
                    {
                        match outcome {
                            widgets::DirectClickOutcome::SettingsChanged => {
                                if let Err(error) =
                                    self.save_settings_change(&settings::settings_path())
                                {
                                    opentaskbar_core::log::error(format!(
                                        "Could not save widget {wid} settings: {error}"
                                    ));
                                }
                                self.reload_settings_live();
                            }
                            widgets::DirectClickOutcome::Handled
                            | widgets::DirectClickOutcome::Failed
                            | widgets::DirectClickOutcome::OpenFlyout
                            | widgets::DirectClickOutcome::OpenNetworkFlyout(_) => {
                                self.refresh_widgets_throttled();
                                self.update_visuals();
                            }
                        }
                    }
                }
                WidgetContextAction::OpenSettings => spawn_settings_for_widget(owner),
                WidgetContextAction::Dock(act) => self.execute_context_action(act),
                WidgetContextAction::ToggleIslandDetails
                | WidgetContextAction::ToggleIslandPin
                | WidgetContextAction::None => {}
            }
            return;
        }

        if self.hit_shell_button(mx, my) == Some(ShellButton::Start) {
            // `handle_rbutton_up` wraps this in `with_explicit_menu_origin`
            // with the click point and the *clicked button cell* anchor from
            // `menu_anchor_for_click`, so the menu opens on the Start button.
            let scheduled_shutdown = self
                .widget_runtime
                .shutdown_timer
                .pending_label(Instant::now(), self.settings.clock_24_hour);
            let act = win32::show_start_context_menu(
                self.hwnd,
                self.is_dark,
                &self.settings,
                scheduled_shutdown,
                self.dock_menu_anchor(),
            );
            self.reassert_taskbar_hidden_after_modal();
            self.execute_context_action(act);
            return;
        }

        if self.hit_shell_button(mx, my) == Some(ShellButton::TaskView) {
            let action = win32::show_taskview_context_menu(
                self.hwnd,
                self.is_dark,
                &self.settings,
                self.dock_menu_anchor(),
            );
            self.reassert_taskbar_hidden_after_modal();
            match action {
                TaskViewAction::PreviousDesktop => opentaskbar_shell::taskbar::previous_desktop(),
                TaskViewAction::NextDesktop => opentaskbar_shell::taskbar::next_desktop(),
                TaskViewAction::NewDesktop => opentaskbar_shell::taskbar::new_desktop(),
                TaskViewAction::TaskView => opentaskbar_shell::taskbar::open_task_view(),
                TaskViewAction::None => {}
            }
            return;
        }

        if let Some(idx) = self.app_slot_at(mx, my)
            && let Some(slot) = self.slots.get(idx).cloned()
        {
            let running = !slot.windows.is_empty();
            let window = slot.windows.first().map(|window| window.hwnd);
            let terminate_exe = slot
                .windows
                .first()
                .and_then(|first| resolve_terminate_exe(&slot, first, &self.running_windows))
                .map(str::to_owned);
            let icon_style = crate::dock::sync::icon_styles::slot_icon_style(
                &slot,
                &self.pins,
                &self.running_windows,
                &self.settings.app_icon_styles,
            );
            // The app's own menu commands are merged into the normal right-click
            // menu by show_app_context_menu; no Ctrl modifier is required.
            let action = win32::show_app_context_menu(
                self.hwnd,
                window,
                self.is_dark,
                &slot.launch_path,
                slot.pinned,
                running,
                terminate_exe.is_some(),
                slot.group_index.is_some(),
                &self.settings,
                self.dock_menu_anchor(),
                icon_style,
            );
            self.reassert_taskbar_hidden_after_modal();
            match action {
                AppContextAction::Open => {
                    let identities: Vec<(usize, u32)> =
                        slot.windows.iter().map(|w| (w.hwnd, w.pid)).collect();
                    if !self.activate_dock_windows(idx, &identities) {
                        // Tray-resident instance: wake it, do not relaunch.
                        let wake_tray = identities.is_empty()
                            && tray::try_wake_tray_resident(self.hwnd, &slot.launch_path);
                        if !wake_tray {
                            self.launch_app_on_dock(slot.launch_path, window, false);
                        }
                    }
                }
                AppContextAction::NewWindow => {
                    self.launch_app_on_dock(slot.launch_path, window, false);
                }
                AppContextAction::RunAsAdmin => {
                    self.launch_app_on_dock(slot.launch_path, window, true);
                }
                AppContextAction::TogglePin => self.toggle_pin_for_slot(idx),
                AppContextAction::CreateGroup => {
                    // Open the editor with this app preselected instead of the
                    // old partner picker; the editor owns naming and selection.
                    self.open_app_group_editor(None, vec![slot.launch_path.clone()]);
                }
                AppContextAction::AddToGroup { id, .. } => {
                    if let Some(group) = self
                        .settings
                        .app_groups
                        .iter()
                        .find(|group| group.id == id)
                        .cloned()
                    {
                        let mut members = group.executable_paths.clone();
                        let already_member = members.iter().any(|path| {
                            group_member_matches_slot(
                                path,
                                &slot,
                                &self.pins,
                                &self.running_windows,
                            )
                        });
                        if !already_member {
                            members.push(slot.launch_path.clone());
                            let draft = opentaskbar_core::settings::AppGroupDraft {
                                group_id: Some(group.id),
                                name: group.name,
                                members,
                            };
                            match opentaskbar_core::settings::upsert_group(
                                &mut self.settings,
                                &draft,
                            ) {
                                Ok(_) => self.save_and_reload_settings(),
                                Err(error) => opentaskbar_core::log::error(format!(
                                    "Could not add app to group: {error:?}"
                                )),
                            }
                        }
                    }
                }
                AppContextAction::EditGroup => {
                    if let Some(gidx) = slot.group_index
                        && let Some(group) = self.settings.app_groups.get(gidx)
                    {
                        self.open_app_group_editor(Some(group.id.clone()), Vec::new());
                    }
                }
                AppContextAction::RenameGroup => {
                    if let Some(gidx) = slot.group_index
                        && let Some(current) =
                            self.settings.app_groups.get(gidx).map(|g| g.name.clone())
                    {
                        let title = loc::t(loc::Key::RenameGroup);
                        let label = loc::t(loc::Key::GroupNamePrompt);
                        // `ask_name` yields None for a blank entry, so an empty
                        // rename leaves the stored name untouched.
                        if let Some(name) = crate::ui::prompt::ask_name(
                            self.hwnd,
                            self.is_dark,
                            title,
                            label,
                            &current,
                        ) && let Some(group) = self.settings.app_groups.get_mut(gidx)
                        {
                            group.name = name;
                            if let Err(error) =
                                self.save_settings_change(&settings::settings_path())
                            {
                                opentaskbar_core::log::error(format!(
                                    "Could not save app group name: {error}"
                                ));
                                tray::show_action_error(
                                    self.hwnd,
                                    loc::t(loc::Key::ErrorSaveAppGroup),
                                );
                            }
                            self.reload_settings_live();
                        }
                    }
                }
                AppContextAction::Ungroup => {
                    if let Some(gidx) = slot.group_index
                        && let Some(group_id) =
                            self.settings.app_groups.get(gidx).map(|g| g.id.clone())
                        && opentaskbar_core::settings::ungroup(&mut self.settings, &group_id)
                    {
                        if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                            opentaskbar_core::log::error(format!(
                                "Could not save app group ungroup: {error}"
                            ));
                            tray::show_action_error(self.hwnd, loc::t(loc::Key::ErrorSaveAppGroup));
                        }
                        self.reload_settings_live();
                    }
                }
                AppContextAction::SetIconStyle(style) => {
                    if crate::dock::sync::icon_styles::set_slot_icon_style(
                        &mut self.settings,
                        &slot,
                        &self.pins,
                        &self.running_windows,
                        style,
                    ) {
                        if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                            opentaskbar_core::log::error(format!(
                                "Could not save icon style: {error}"
                            ));
                            tray::show_action_error(self.hwnd, loc::t("ErrorSaveIconStyle"));
                        }
                        self.reload_settings_live();
                    }
                }
                AppContextAction::Minimize => {
                    if let [only] = slot.windows.as_slice() {
                        let _ = self.minimize_window_with_genie(only.hwnd, only.pid, Some(idx));
                    } else {
                        for w in &slot.windows {
                            let _ = self.minimize_window_with_genie(w.hwnd, w.pid, Some(idx));
                        }
                    }
                }
                AppContextAction::Restore => {
                    if let Some(target) = slot
                        .windows
                        .iter()
                        .find(|w| unsafe { IsIconic(w.hwnd as HWND) != 0 })
                        .or_else(|| slot.windows.first())
                    {
                        let _ = self.restore_window_with_genie(target.hwnd, target.pid, Some(idx));
                    }
                }
                AppContextAction::Close => {
                    let genie_handled = matches!(slot.windows.as_slice(), [only] if self.close_dock_window(idx, only.hwnd, only.pid));
                    if !genie_handled {
                        for w in &slot.windows {
                            tracker::close_window_verified(w.hwnd, w.pid);
                        }
                    }
                }
                AppContextAction::Terminate => {
                    if let (Some(first), Some(expected_exe)) =
                        (slot.windows.first(), terminate_exe.as_deref())
                    {
                        tracker::terminate_window_process_verified(
                            first.hwnd,
                            first.pid,
                            expected_exe,
                        );
                    }
                }
                AppContextAction::NativeAppCommand(target, command) => {
                    crate::ui::menu::invoke_native_app_command(target, command);
                }
                AppContextAction::Dock(act) => self.execute_context_action(act),
                AppContextAction::None => {}
            }
            return;
        }

        let (_, act) = win32::show_dock_context_menu_with_entries(
            self.hwnd,
            self.is_dark,
            &self.settings,
            Vec::new(),
            self.dock_menu_anchor(),
        );
        self.reassert_taskbar_hidden_after_modal();
        self.execute_context_action(act);
    }

    pub(crate) fn execute_context_action(&mut self, action: ContextAction) {
        match action {
            ContextAction::Search => {
                self.request_flyout_anchor(FlyoutKind::Search);
                opentaskbar_shell::taskbar::open_search_with_owner(self.hwnd);
            }
            ContextAction::ApplyProfile { name, .. } => {
                if let Some(profile) = self
                    .settings
                    .profiles
                    .iter()
                    .find(|profile| profile.name == name)
                {
                    let previous = self.settings.clone();
                    let mut next = previous.clone();
                    apply_dock_profile(&mut next, profile);
                    self.settings.clone_from(&next);
                    match self.save_settings_change(&settings::settings_path()) {
                        Ok(()) => {
                            // Reload against the previous settings so monitor geometry changes
                            // can request a dock rebuild. Notify the other docks asynchronously.
                            self.reload_settings_live();
                            if self.reload_msg != 0 {
                                // SAFETY: notify sibling docks asynchronously.
                                if unsafe {
                                    PostMessageW(HWND_BROADCAST, self.reload_msg, self.hwnd, 0)
                                } == 0
                                {
                                    opentaskbar_core::log::warn(
                                        "Could not broadcast settings reload after profile apply.",
                                    );
                                }
                            }
                        }
                        Err(error) => {
                            self.settings = previous;
                            opentaskbar_core::log::error(format!(
                                "Could not save profile change: {error}"
                            ));
                        }
                    }
                }
            }
            ContextAction::SaveNewProfile => {
                let title = loc::t(loc::Key::Profiles);
                let label = loc::t(loc::Key::ProfileNamePrompt);
                if let Some(name) =
                    crate::ui::prompt::ask_name(self.hwnd, self.is_dark, title, label, "")
                {
                    let snap = crate::ui::settings::snapshot_profile(&self.settings, name.clone());
                    self.settings
                        .profiles
                        .retain(|p| !p.name.eq_ignore_ascii_case(&name));
                    self.settings.profiles.push(snap);
                    self.settings.active_profile = Some(name);
                    if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                        opentaskbar_core::log::error(format!(
                            "Could not save new profile: {error}"
                        ));
                    }
                    self.reload_settings_live();
                }
            }
            ContextAction::DeleteProfile { index, name } => {
                let title = loc::t(loc::Key::ProfileDeleteConfirmTitle);
                let message = loc::t(loc::Key::ProfileDeleteConfirmMessage.args(&[&name]));
                let confirmed = crate::ui::prompt::confirm_replace(title, &message);
                self.reassert_taskbar_hidden_after_modal();
                if !confirmed {
                    return;
                }
                match self.settings.remove_profile(index, &name) {
                    // The menu was stale (the profile vanished or was renamed): drop it from
                    // this dock too instead of keeping a name that no longer exists on disk.
                    settings::ProfileRemoval::NotFound => self.reload_settings_live(),
                    removal => {
                        if let settings::ProfileRemoval::Activate(profile) = &removal {
                            // The core policy only switched the name; finish with the dock's
                            // full apply path (hidden apps, extra keys, legacy flags).
                            apply_dock_profile(&mut self.settings, profile);
                        }
                        match self.save_settings_change(&settings::settings_path()) {
                            Ok(()) => {
                                self.reload_settings_live();
                                if self.reload_msg != 0 {
                                    unsafe {
                                        let _ = PostMessageW(
                                            HWND_BROADCAST,
                                            self.reload_msg,
                                            self.hwnd,
                                            0,
                                        );
                                    }
                                }
                            }
                            Err(error) => {
                                opentaskbar_core::log::error(format!(
                                    "Could not delete profile: {error}"
                                ));
                                let _ = crate::platform::toast::show_info_toast(loc::t(
                                    "ProfileDeleteFailed",
                                ));
                                // Reload even after a failed save so the menu and the dock
                                // agree with disk.
                                self.reload_settings_live();
                            }
                        }
                    }
                }
            }
            ContextAction::AddStack(folder) => {
                if let Some(base) = std::env::var_os("USERPROFILE") {
                    let path = std::path::PathBuf::from(base).join(folder);
                    if path.is_dir() {
                        let p = path.to_string_lossy().into_owned();
                        if !self
                            .settings
                            .stack_folders
                            .iter()
                            .any(|x| x.eq_ignore_ascii_case(&p))
                        {
                            self.settings.stack_folders.push(p);
                            if let Err(error) =
                                self.save_settings_change(&settings::settings_path())
                            {
                                opentaskbar_core::log::error(format!(
                                    "Could not save folder stack: {error}"
                                ));
                            }
                            self.reload_settings_live();
                        }
                    }
                }
            }
            ContextAction::AddCustomFolderStack => self.add_custom_folder_stack(),
            ContextAction::RemoveStack { path, .. } => {
                if let Some(idx) = self
                    .settings
                    .stack_folders
                    .iter()
                    .position(|folder| folder.eq_ignore_ascii_case(&path))
                {
                    self.settings.stack_folders.remove(idx);
                    if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                        opentaskbar_core::log::error(format!(
                            "Could not remove folder stack: {error}"
                        ));
                    }
                    self.reload_settings_live();
                }
            }
            ContextAction::ToggleFocusMode => {
                self.settings.focus_mode = !self.settings.focus_mode;
                if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                    opentaskbar_core::log::error(format!("Could not save focus mode: {error}"));
                }
                self.reload_settings_live();
            }
            ContextAction::NewGroup => self.open_app_group_editor(None, Vec::new()),
            ContextAction::EditAppGroup { id, .. } => {
                if let Some(group) = self.settings.app_groups.iter().find(|group| group.id == id) {
                    self.open_app_group_editor(Some(group.id.clone()), Vec::new());
                }
            }
            ContextAction::EditDock => self.enter_edit_mode(),
            ContextAction::Settings => settings_ui::spawn_settings_window(),
            ContextAction::TaskManager => {
                self.launch_app_on_dock("taskmgr.exe".to_owned(), None, false);
            }
            ContextAction::FileExplorer => {
                self.launch_app_on_dock("explorer.exe".to_owned(), None, false);
            }
            ContextAction::Terminal => self.launch_app_on_dock("wt.exe".to_owned(), None, false),
            ContextAction::TerminalAdmin => {
                self.launch_app_on_dock("wt.exe".to_owned(), None, true);
            }
            ContextAction::RunDialog => opentaskbar_shell::taskbar::open_run_dialog(),
            ContextAction::Notifications => opentaskbar_shell::taskbar::open_notifications(),
            ContextAction::TrayOverflow => opentaskbar_shell::taskbar::open_tray_overflow(),
            ContextAction::ControlCenter => {
                self.request_flyout_anchor(FlyoutKind::ControlCenter);
                opentaskbar_shell::taskbar::open_control_center();
            }
            ContextAction::DeviceManager => {
                self.launch_app_on_dock("devmgmt.msc".to_owned(), None, false);
            }
            ContextAction::DiskManagement => {
                self.launch_app_on_dock("diskmgmt.msc".to_owned(), None, false);
            }
            ContextAction::ComputerManagement => {
                self.launch_app_on_dock("compmgmt.msc".to_owned(), None, false);
            }
            ContextAction::EventViewer => {
                self.launch_app_on_dock("eventvwr.msc".to_owned(), None, false);
            }
            ContextAction::NetworkConnections => {
                self.launch_app_on_dock("ncpa.cpl".to_owned(), None, false);
            }
            ContextAction::LockWorkstation => {
                if !opentaskbar_platform::privacy_dots::lock_workstation() {
                    opentaskbar_core::log::error("Could not lock the workstation");
                }
            }
            ContextAction::SignOut => {
                // SAFETY: logs off the current interactive session without forcing applications closed.
                if unsafe { ExitWindowsEx(EWX_LOGOFF, 0) } == 0 {
                    opentaskbar_core::log::error("Could not sign out of the current session");
                }
            }
            ContextAction::RestartComputer => {
                pins::launch_with_args("shutdown.exe".to_owned(), "/r /t 0".to_owned());
            }
            ContextAction::ShutDownComputer => {
                pins::launch_with_args("shutdown.exe".to_owned(), "/s /t 0".to_owned());
            }
            ContextAction::ScheduleShutdown => {
                // Windows' own Remote Shutdown Dialog, opened without
                // `shutdown.exe`'s console window showing next to it.
                widgets::shutdown_timer::open_shutdown_dialog();
            }
            ContextAction::SleepComputer => {
                if let Err(error) = std::thread::Builder::new()
                    .name("opentaskbar-suspend".to_owned())
                    .spawn(|| {
                        if let Err(error) = opentaskbar_platform::privacy_dots::sleep_system() {
                            opentaskbar_core::log::error(format!(
                                "Could not suspend the system: {error}"
                            ));
                        }
                    })
                {
                    opentaskbar_core::log::error(format!(
                        "Could not start the suspend worker: {error}"
                    ));
                }
            }
            ContextAction::ShowDesktop => self.toggle_show_desktop(),
            ContextAction::RestoreTaskbar => {
                crate::ui::flyout::dismiss_active_flyout();
                crate::dock::run::prepare_shutdown(ShutdownReason::RestoreTaskbar);
                crate::dock::run::end_replacement_for_shutdown();
                opentaskbar_shell::taskbar::restore_from_journal();
                unsafe { PostQuitMessage(0) };
            }
            ContextAction::Exit => {
                crate::ui::flyout::dismiss_active_flyout();
                crate::ui::menu::dismiss_active_menu();
                crate::dock::run::prepare_shutdown(ShutdownReason::UserExit);
                crate::dock::run::end_replacement_for_shutdown();
                unsafe { PostQuitMessage(0) };
            }
            ContextAction::None => {}
        }
    }

    /// Dispatches a validated external command delivered from a Command Palette, launcher,
    /// `opentaskbar://` URI, or CLI `--command` invocation.
    pub(crate) fn execute_external_command(
        &mut self,
        command: opentaskbar_core::external_command::ExternalCommand,
    ) {
        use opentaskbar_core::external_command::ExternalCommand;

        match command {
            ExternalCommand::OpenSettings { section } => {
                settings_ui::spawn_settings_window_for_section(section);
            }
            ExternalCommand::ToggleFlyout { widget_id } => {
                crate::ui::menu::dismiss_active_menu();
                if crate::ui::flyout::is_active_flyout_open() {
                    crate::ui::flyout::dismiss_active_flyout();
                    return;
                }
                let canonical = registry::canonical_widget_id(&widget_id);
                let target_id = if canonical.is_empty() {
                    widget_id.as_str()
                } else {
                    canonical
                };
                let (_, _, wrects) = self.right_widget_rects_dips();
                let anchor_rc = wrects
                    .iter()
                    .find(|(index, _)| {
                        self.widget_visuals
                            .get(*index)
                            .is_some_and(|widget| widget.id.eq_ignore_ascii_case(target_id))
                    })
                    .map_or_else(
                        || {
                            let (pill_left, pill_top, pill_w, pill_h) = self.live_pill_geometry();
                            let cx = pill_left + pill_w * 0.5;
                            (cx - 24.0, pill_top, cx + 24.0, pill_top + pill_h)
                        },
                        |(_, rc)| *rc,
                    );
                crate::ui::flyout::set_next_hover_anchor(None);
                crate::platform::launcher_compat::note_external_flyout_opened();
                let changed = self.open_widget_flyout_at(target_id, anchor_rc);
                if changed {
                    if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                        opentaskbar_core::log::error(format!(
                            "Could not save widget settings after external command: {error}"
                        ));
                    }
                    self.reload_settings_live();
                } else {
                    let _ = self.refresh_widgets();
                    self.update_visuals();
                }
            }
            ExternalCommand::ToggleDock => {
                if self.target_hidden {
                    self.execute_external_command(ExternalCommand::ShowDock);
                } else {
                    self.execute_external_command(ExternalCommand::HideDock);
                }
            }
            ExternalCommand::ShowDock => {
                self.manual_hidden_override = Some(false);
                self.win_key_reveal_until =
                    Some(Instant::now() + Duration::from_millis(layout::WIN_KEY_GRACE_MS));
                self.set_target_hidden(false);
                self.sync_window_input_and_visibility();
                self.raise_dock_topmost_for_user_reveal();
                self.ensure_animation();
                self.update_visuals();
            }
            ExternalCommand::HideDock => {
                self.manual_hidden_override = Some(true);
                self.win_key_reveal_until = None;
                crate::ui::flyout::dismiss_active_flyout();
                crate::ui::menu::dismiss_active_menu();
                self.set_target_hidden(true);
                self.sync_window_input_and_visibility();
                self.ensure_animation();
                self.update_visuals();
            }
            ExternalCommand::ToggleFocus => {
                self.widget_runtime
                    .focus
                    .with_mut(crate::widgets::focus_break::FocusSession::toggle);
                self.widget_runtime.sync_focus_mirrors();
                self.refresh_widgets_throttled();
                self.update_visuals();
            }
            ExternalCommand::ReloadSettings => {
                self.reload_settings_live();
                if self.reload_msg != 0 {
                    // SAFETY: broadcasting the registered settings-reload message to secondary docks.
                    unsafe {
                        let _ = PostMessageW(HWND_BROADCAST, self.reload_msg, self.hwnd, 0);
                    }
                }
            }
            ExternalCommand::ToggleIsland => {
                self.toggle_island_from_hotkey();
            }
            ExternalCommand::Quit => {
                self.execute_context_action(ContextAction::Exit);
            }
        }
    }
}

impl DockState {
    /// Opens keyboard navigation from the dock hotkey. The dock itself is
    /// `WS_EX_NOACTIVATE`, so the focus ring is owned by the dock state rather
    /// than by Win32 focus; Enter activates the highlighted slot.
    fn visual_app_indices(&self) -> Vec<usize> {
        self.movable_content_cells()
            .into_iter()
            .filter_map(|cell| match cell.item {
                layout::ContentItem::App(index) => Some(index),
                _ => None,
            })
            .collect()
    }

    /// The tray has a keyboard sequence independent of the ordinary dock items.
    fn start_tray_keyboard_navigation(&mut self) {
        if !self.settings.show_tray_button || self.is_suspended() {
            return;
        }
        self.clear_keyboard_navigation(false);
        self.keyboard_focus = Some("tray-overflow".to_owned());
        self.scroll_content_item_into_view(layout::ContentItem::Tray);
        self.set_target_hidden(false);
        self.raise_dock_topmost_for_user_reveal();
        // SAFETY: the explicit Win+B gesture requests keyboard focus for this dock.
        unsafe {
            SetForegroundWindow(self.hwnd as HWND);
        }
        self.ensure_animation();
        self.update_visuals();
        self.accessible
            .borrow()
            .announce_focus(self.hwnd as HWND, "tray-overflow");
    }

    pub(crate) fn tray_keyboard_index(&self) -> Option<usize> {
        let token = self.keyboard_focus.as_deref()?;
        if token == "tray-overflow" {
            return Some(self.tray_pin_visuals.len());
        }
        let pin = token.strip_prefix("tray-pin:")?;
        self.active_tray_pins
            .iter()
            .take(self.tray_pin_visuals.len())
            .position(|key| key == pin)
    }

    pub(crate) fn tray_keyboard_rect(&self) -> Option<DipRect> {
        let index = self.tray_keyboard_index()?;
        let count = self.tray_pin_visuals.len();
        let tray = self.right_widget_rects_dips().0?;
        if index == count {
            return Some(tray);
        }
        Some(tray_pin_rect_for_axis(
            layout::axis_for_edge(effective_edge(&self.settings)),
            tray,
            tray_pin_cell(self.size_profile().cell),
            self.widget_gap(),
            count,
            index,
        ))
    }

    fn handle_tray_keyboard(&mut self, vk: u16) -> bool {
        let Some(index) = self.tray_keyboard_index() else {
            return false;
        };
        let count = self.tray_pin_visuals.len();
        let reverse = vk == VK_LEFT || vk == VK_UP || (vk == VK_TAB && win32::is_shift_down());
        if matches!(vk, VK_TAB | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) {
            let next = if reverse {
                (index + count) % (count + 1)
            } else {
                (index + 1) % (count + 1)
            };
            self.keyboard_focus = Some(if next == count {
                "tray-overflow".to_owned()
            } else {
                format!("tray-pin:{}", self.active_tray_pins[next])
            });
            self.ensure_animation();
            self.update_visuals();
            if let Some(token) = self.keyboard_focus.as_deref() {
                self.accessible
                    .borrow()
                    .announce_focus(self.hwnd as HWND, token);
            }
            return true;
        }
        if matches!(vk, VK_RETURN | 0x20) {
            let rect = self.tray_keyboard_rect();
            self.clear_keyboard_navigation(false);
            if let Some(rect) = rect {
                if index == count {
                    self.open_background_apps_menu(rect);
                } else if let Some(pin) = self.active_tray_pins.get(index) {
                    let point =
                        self.click_screen_point((rect.0 + rect.2) * 0.5, (rect.1 + rect.3) * 0.5);
                    tray::keyboard_activate_pinned_app(self.hwnd, pin, point);
                }
            }
            self.update_visuals();
            return true;
        }
        if vk == 0x5D || (vk == 0x79 && win32::is_shift_down()) {
            if let Some(rect) = self.tray_keyboard_rect() {
                self.handle_rbutton_up((rect.0 + rect.2) * 0.5, (rect.1 + rect.3) * 0.5);
            }
            return true;
        }
        false
    }

    /// First/last focusable cell for Home/End: the same target filtering as
    /// Tab traversal, via the `None`-current edge of the shared index helper.
    fn keyboard_focus_edge_cell(&self, last: bool) -> Option<layout::ContentCell> {
        let cells = self.movable_content_cells();
        let index = layout::next_keyboard_focus_cell_index(&cells, None, last)?;
        cells.get(index).cloned()
    }

    fn next_keyboard_focus_cell(&self, reverse: bool) -> Option<layout::ContentCell> {
        let cells = self.movable_content_cells();
        let index = layout::next_keyboard_focus_cell_index(
            &cells,
            self.keyboard_focus.as_deref(),
            reverse,
        )?;
        cells.get(index).cloned()
    }

    pub(crate) fn current_keyboard_focus_cell(&self) -> Option<layout::ContentCell> {
        let token = self.keyboard_focus.as_deref()?;
        self.movable_content_cells()
            .into_iter()
            .find(|cell| cell.token == token)
    }

    /// Ends the active keyboard-navigation session, clearing the focus token and hiding
    /// the keyboard focus ring. When `preserve_pointer_hover` is `false`, any hover state
    /// owned by keyboard navigation is also cleared; when `true`, pointer-owned hover stays
    /// intact so normal mouse interaction continues seamlessly.
    pub(crate) fn clear_keyboard_navigation(&mut self, preserve_pointer_hover: bool) -> bool {
        if self.keyboard_focus.is_none() && self.keyboard_hovered_app.is_none() {
            return false;
        }
        self.drop_chip_button();
        self.keyboard_focus = None;
        if let Some(index) = self.keyboard_hovered_app.take()
            && !preserve_pointer_hover
            && self.hovered_idx == Some(index)
        {
            self.hovered_idx = None;
            self.hover_mouse_x = None;
            self.sync_preview_hover();
        }
        self.keyboard_focus_scroll_node.hide();
        self.keyboard_focus_pill_node.hide();
        self.sync_chip_expand();
        true
    }

    fn set_keyboard_focus_cell(&mut self, cell: Option<layout::ContentCell>, reveal: bool) {
        let previous = self.keyboard_focus.clone();
        self.drop_chip_button();
        if let Some(index) = self.keyboard_hovered_app.take()
            && self.hovered_idx == Some(index)
        {
            self.hovered_idx = None;
            self.hover_mouse_x = None;
            self.sync_preview_hover();
        }
        self.keyboard_focus = cell.as_ref().map(|cell| cell.token.clone());
        if let Some(cell) = cell {
            self.scroll_content_item_into_view(cell.item);
            if let layout::ContentItem::App(index) = cell.item {
                self.begin_hover_session();
                let center = self.rest_slot_center_x(index);
                self.hover_mouse_x = Some(center);
                self.hovered_idx = Some(index);
                self.keyboard_hovered_app = Some(index);
                self.sync_preview_hover();
                self.session_max_scale = layout::MAX_FISHEYE_SCALE;
            }
        }
        self.sync_chip_expand();
        if reveal {
            self.arm_win_key_reveal();
        }
        self.ensure_animation();
        self.evaluate_auto_hide();
        self.update_visuals();
        // Announce only real accessible children; clearing focus raises no event.
        if self.keyboard_focus != previous
            && let Some(key) = self.keyboard_focus.as_deref()
        {
            self.accessible
                .borrow()
                .announce_focus(self.hwnd as HWND, key);
        }
    }

    pub(crate) fn start_keyboard_navigation(&mut self) {
        let cells = self.movable_content_cells();
        let index =
            layout::next_keyboard_focus_cell_index(&cells, self.keyboard_focus.as_deref(), false)
                .or_else(|| layout::next_keyboard_focus_cell_index(&cells, None, false));
        let Some(cell) = index.and_then(|index| cells.get(index).cloned()) else {
            return;
        };
        self.set_target_hidden(false);
        self.raise_dock_topmost_for_user_reveal();
        // SAFETY: the user pressed the dock hotkey, so this dock may request
        // foreground; without it Tab/arrows stay with the focused application.
        unsafe {
            SetForegroundWindow(self.hwnd as HWND);
        }
        self.set_keyboard_focus_cell(Some(cell), true);
    }

    pub(crate) fn activate_keyboard_slot(&mut self) {
        let Some(cell) = self.current_keyboard_focus_cell() else {
            return;
        };
        let button = match cell.item {
            layout::ContentItem::Widget(index) => self
                .widget_visuals
                .get(index)
                .and_then(|widget| self.focused_button(&widget.id)),
            _ => None,
        };
        self.clear_keyboard_navigation(false);
        match cell.item {
            layout::ContentItem::App(index) => self.activate_keyboard_app(index),
            layout::ContentItem::Stack(index) => self.open_stack_in_explorer(index),
            layout::ContentItem::Widget(index) => self.activate_keyboard_widget(index, button),
            layout::ContentItem::Start | layout::ContentItem::Tray => {}
        }
    }

    /// Runs the default action posted by an accessible child button. The
    /// element's stable identity is re-verified against live dock state, so a
    /// queued invocation can never activate a recycled slot, a reordered stack
    /// or a background-app icon that has since been hidden.
    pub(crate) fn invoke_accessible(&mut self, token: usize) {
        // The element's last synced state may already be stale: never act
        // while the dock is hidden, mid-gesture or being edited. This is the
        // same predicate that hides the children.
        if !self.accessible_shown() {
            return;
        }
        // A modal flyout owns the dock in its nested loop; a queued invocation
        // from a child behind it must not re-enter that state. The first frame
        // after it closes re-syncs the children.
        if dynamic_island::is_modal_flyout_active() {
            return;
        }
        let target = self.accessible.borrow().target(token);
        let Some((kind, key)) = target else {
            return;
        };
        match kind {
            DockAccessibleKind::Slot => {
                let Some(index) = self
                    .slots
                    .iter()
                    .position(|slot| slot.key == key && !slot.is_exiting())
                else {
                    return;
                };
                self.activate_keyboard_app(index);
            }
            DockAccessibleKind::Shell(shell) => {
                if is_shell_button_visible(&self.settings, shell) {
                    self.invoke_shell_button(shell);
                }
            }
            DockAccessibleKind::Stack => {
                let Some(index) = self
                    .stack_visuals
                    .iter()
                    .position(|stack| stack.order_token == key && !stack.path.trim().is_empty())
                else {
                    return;
                };
                self.open_stack_in_explorer(index);
            }
            DockAccessibleKind::Widget => {
                let Some(index) = self
                    .widget_visuals
                    .iter()
                    .position(|widget| widget.order_token == key)
                else {
                    return;
                };
                let button = self.focused_button(&self.widget_visuals[index].id);
                self.activate_keyboard_widget(index, button);
            }
            DockAccessibleKind::TrayPin => {
                let Some(index) = self.active_tray_pins.iter().position(|pin| pin == &key) else {
                    return;
                };
                // Only icons the painted frame still shows are invokable.
                if index >= self.tray_pin_visuals.len() {
                    return;
                }
                tray::click_pinned_app(self.hwnd, &key, false);
            }
            DockAccessibleKind::TrayButton => {
                if !self.settings.show_tray_button {
                    return;
                }
                let Some(rect) = self.right_widget_rects_dips().0 else {
                    return;
                };
                self.open_background_apps_menu(rect);
            }
            DockAccessibleKind::RecycleBin => {
                if !self.settings.show_recycle_bin {
                    return;
                }
                pins::launch("shell:RecycleBinFolder".to_owned());
            }
        }
    }

    fn activate_keyboard_app(&mut self, idx: usize) {
        let animations_on = self.animations_effective();
        let Some(slot) = self.slots.get_mut(idx) else {
            return;
        };
        let group_index = slot.group_index;
        let identities: Vec<(usize, u32)> = slot.windows.iter().map(|w| (w.hwnd, w.pid)).collect();
        let launch_path = slot.launch_path.clone();
        let hwnds = slot.hwnds();
        if animations_on {
            let (squish, push) = tap_impulse(self.icon_animations.press_depth);
            slot.press_scale = slot.press_scale.min(squish);
            slot.press_vel = slot.press_vel.min(push);
            if hwnds.is_empty() {
                slot.bounce_started = Some(Instant::now());
                slot.bounce_kind = BounceKind::Launch;
            } else if hwnds.len() == 1 && unsafe { IsIconic(hwnds[0] as HWND) != 0 } {
                slot.bounce_started = Some(Instant::now());
                slot.bounce_kind = BounceKind::Restore;
            } else {
                slot.bounce_started = None;
            }
        }
        self.ensure_animation();
        self.update_visuals();
        // Same group path as the mouse click and Win+1..9 hotkey.
        if let Some(gidx) = group_index {
            self.open_group_flyout(gidx, &launch_path);
            return;
        }
        if !self.activate_dock_windows(idx, &identities) {
            self.launch_app_on_dock(launch_path, hwnds.first().copied(), false);
        }
    }

    /// Activates chip `index`, or the `button` (hover zone) the keyboard reached inside it.
    fn activate_keyboard_widget(&mut self, index: usize, button: Option<u8>) {
        let Some(id) = self
            .widget_visuals
            .get(index)
            .map(|widget| widget.id.clone())
        else {
            return;
        };
        let Some((_, rect)) = self
            .right_widget_rects_dips()
            .2
            .into_iter()
            .find(|(widget_index, _)| *widget_index == index)
        else {
            return;
        };
        let fit = self.widget_fit_scale();
        let width = self.chip_body_dips(index, ((rect.2 - rect.0) / fit).max(1.0));
        let stopped_blink = self.clear_ai_reset_alert(&id);
        if stopped_blink && widgets::telemetry::chip_click_opens_claude(&id, &self.settings) {
            return;
        }
        let vertical = layout::is_vertical(effective_edge(&self.settings));
        let outcome = if let Some(action) = button.and_then(TailAction::from_zone) {
            self.press_tail_action(&id, action)
        } else if matches!(id.as_str(), "screenshot" | "awake") {
            // Keyboard activation selects the whole chip, never an inline control.
            widgets::DirectClickOutcome::OpenFlyout
        } else if vertical && id == "media" {
            self.widget_runtime
                .handle_vertical_media_click(width * 0.5, width)
        } else {
            let rel_x = button.map_or_else(
                || layout::widget_direct_click_x(&id, width * 0.5, vertical),
                |zone| layout::quick_settings_click_x(zone, width),
            );
            self.widget_runtime
                .handle_direct_click(&id, rel_x, width, &mut self.settings)
        };
        match outcome {
            widgets::DirectClickOutcome::SettingsChanged => {
                if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                    opentaskbar_core::log::error(format!(
                        "Could not save widget settings: {error}"
                    ));
                }
                self.reload_settings_live();
            }
            widgets::DirectClickOutcome::Handled => {
                let _ = self.refresh_widgets();
                self.update_visuals();
            }
            widgets::DirectClickOutcome::Failed => self.update_visuals(),
            widgets::DirectClickOutcome::OpenFlyout
            | widgets::DirectClickOutcome::OpenNetworkFlyout(_) => {
                crate::ui::flyout::set_next_hover_anchor(None);
                let flyout_id = match outcome {
                    widgets::DirectClickOutcome::OpenNetworkFlyout(
                        widgets::NetworkPickerFocus::Wifi,
                    ) => "quicknetworkwifi",
                    widgets::DirectClickOutcome::OpenNetworkFlyout(
                        widgets::NetworkPickerFocus::Bluetooth,
                    ) => "quicknetworkbt",
                    _ => id.as_str(),
                };
                if self.open_widget_flyout_at(flyout_id, rect) {
                    if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                        opentaskbar_core::log::error(format!(
                            "Could not save widget settings: {error}"
                        ));
                    }
                    self.reload_settings_live();
                } else {
                    let _ = self.refresh_widgets();
                    self.update_visuals();
                }
            }
        }
    }

    /// Activates, cycles, or launches the dock slot at `idx` (`Win+1..9`, with `Shift`
    /// launching a new instance, matching Windows's native taskbar shortcuts).
    pub(crate) fn activate_slot_by_hotkey(&mut self, idx: usize, shift: bool) {
        let Some(idx) = self.visual_app_indices().get(idx).copied() else {
            return;
        };
        let animations_on = self.animations_effective();
        let Some(slot) = self.slots.get_mut(idx) else {
            return;
        };
        let group_index = slot.group_index;
        let is_foreground = slot.is_foreground;
        let hwnds = slot.hwnds();
        let identities: Vec<(usize, u32)> = slot.windows.iter().map(|w| (w.hwnd, w.pid)).collect();
        let launch_path = slot.launch_path.clone();
        if animations_on {
            let (squish, push) = tap_impulse(self.icon_animations.press_depth);
            slot.press_scale = slot.press_scale.min(squish);
            slot.press_vel = slot.press_vel.min(push);
            if hwnds.is_empty() || shift {
                slot.bounce_started = Some(Instant::now());
                slot.bounce_kind = BounceKind::Launch;
            } else if hwnds.len() == 1 && unsafe { IsIconic(hwnds[0] as HWND) != 0 } {
                slot.bounce_started = Some(Instant::now());
                slot.bounce_kind = BounceKind::Restore;
            } else {
                slot.bounce_started = None;
            }
        }
        self.ensure_animation();
        self.update_visuals();

        if let Some(gidx) = group_index {
            self.open_group_flyout(gidx, &launch_path);
            return;
        }
        if shift {
            self.launch_app_on_dock(launch_path, hwnds.first().copied(), false);
        } else if hwnds.len() > 1 && is_foreground {
            let _ = self.cycle_dock_windows_with_genie(idx, &identities, false);
        } else if !self.activate_dock_windows(idx, &identities) {
            self.launch_app_on_dock(launch_path, hwnds.first().copied(), false);
        }
        // Remember the activated app so a second hotkey press toggles it even
        // while `GetForegroundWindow` briefly reports no window.
        self.note_external_foreground();
    }

    /// Handles intercepted hardware volume keys (`VK_VOLUME_UP/DOWN/MUTE`) via Core Audio
    /// and immediately triggers the Dynamic Island Volume HUD animation.
    pub(crate) fn handle_volume_key(&mut self, action: usize) {
        match action {
            VOLUME_KEY_UP => widgets::adjust_audio_volume(2),
            VOLUME_KEY_DOWN => widgets::adjust_audio_volume(-2),
            VOLUME_KEY_MUTE => widgets::toggle_audio_mute(),
            _ => return,
        }
        // The write helpers already updated the shared snapshot from the same
        // endpoint handle, so reading it avoids a second COM activation on the UI thread.
        let (vol, muted) = widgets::audio_snapshot_peek().audio;
        self.show_volume_change(vol, muted);
    }

    /// Volume or mute changed from any source (keyboard knob, mixer, another app): show the
    /// Volume HUD at once instead of on the next widget poll. Our own key and wheel
    /// adjustments already updated the cached level, so their echo is ignored.
    pub(crate) fn handle_volume_notification(&mut self) {
        let Some(level) = self.volume_watcher.as_ref().map(|w| w.take_level()) else {
            return;
        };
        let vol = u32::from(level.pct);
        if (
            self.widget_runtime.audio_vol,
            self.widget_runtime.audio_muted,
        ) == (vol, level.muted)
        {
            return;
        }
        self.show_volume_change(vol, level.muted);
    }

    /// The default output device changed: follow it and refresh the cached level silently.
    pub(crate) fn handle_audio_endpoint_changed(&mut self) {
        let Some(level) = self.volume_watcher.as_mut().and_then(|w| w.rebind()) else {
            return;
        };
        self.widget_runtime.audio_vol = u32::from(level.pct);
        self.widget_runtime.audio_muted = level.muted;
        self.widget_runtime.tooltip_text = None;
        // The audio widget and its tooltip must follow the new device now, not
        // on the next 2 s poll.
        self.update_visuals();
    }

    /// Live OS notification for a power mode overlay, active plan, or AC/DC source change.
    /// Animates the dock pill smoothly when visible; costs zero wakeups when hidden or unchanged.
    pub(crate) fn handle_power_mode_notification(&mut self) {
        let Some(watcher) = self.power_mode_watcher.as_ref() else {
            return;
        };
        let _ = watcher.take_pending();
        let changed = self.widget_runtime.refresh_power_mode();
        if !changed {
            return;
        }
        self.tooltip_cache = None;
        if let Some(index) = self
            .widget_visuals
            .iter()
            .position(|wv| widgets::registry::canonical_widget_id(wv.id.as_str()) == "powermode")
        {
            if self.animates_power_mode_chip(&self.widget_visuals[index].id) {
                let live_w = self.widget_open_width_for(self.widget_visuals[index].id.as_str());
                let (animating, needs_bounds) = self.sync_power_mode_transition(index, live_w);
                let _ = self.paint_dock_widget_chip(index);
                if needs_bounds {
                    self.sync_window_bounds();
                }
                if animating {
                    self.ensure_animation();
                }
            } else {
                let _ = self.refresh_widgets_interaction();
            }
            if !self.is_suspended() && !self.target_hidden {
                self.update_visuals();
            }
        }
        if !self.is_secondary
            && self.settings.is_widget_enabled("powermode")
            && let Some(island) = &mut self.dynamic_island
        {
            island.tick();
        }
    }

    fn show_volume_change(&mut self, vol: u32, muted: bool) {
        self.widget_runtime.audio_vol = vol;
        self.widget_runtime.audio_muted = muted;
        self.widget_runtime.tooltip_text = None;
        if self.settings.dynamic_island_enable
            && self.settings.hud_volume_enabled()
            && let Some(island) = self.dynamic_island.as_mut()
        {
            let event =
                dynamic_island::make_volume_hud_event(vol.min(100) as u8, muted, &self.settings);
            island.push_hud_event(event);
        }
        let _ = self.refresh_widgets();
        self.tooltip_cache = None;
        self.update_visuals();
    }

    /// Keyboard navigation over dock items: Tab/arrows move focus, Escape closes any
    /// transient island/flyout/stack and returns focus to the originating dock item.
    pub(crate) fn handle_key_down(&mut self, vk: u16, repeated: bool) {
        if vk == VK_ESCAPE && self.dismiss_edit_mode() {
            return;
        }
        if self.handle_tray_keyboard(vk) || self.handle_app_volume_key(vk, repeated) {
            return;
        }
        match vk {
            VK_LWIN | VK_RWIN => {
                // `arm_win_key_reveal` applies the same gate as the low-level hook.
                self.arm_win_key_reveal();
                if win_key_reveal_enabled(
                    self.settings.reveal_dock_on_win_key,
                    self.settings.auto_hide,
                ) {
                    self.set_target_hidden(false);
                }
                self.evaluate_auto_hide();
                if !self.target_hidden {
                    self.raise_dock_topmost();
                }
            }
            VK_ESCAPE => {
                if self.cancel_active_drag() {
                    self.evaluate_auto_hide();
                    return;
                }
                if !self.island.expanded && self.leave_chip_buttons() {
                    return;
                }
                let mut closed_transient =
                    escape_closes_transient(false, false, self.island.expanded);
                if closed_transient {
                    self.island.pre_process_input(IslandInput::Escape);
                } else if self.island.pre_process_input(IslandInput::Escape)
                    == InputDisposition::PassThrough
                {
                    self.hide_preview_now();
                    self.clear_keyboard_navigation(false);
                    closed_transient = true;
                }
                if closed_transient && self.flyout_focus_return != 0 {
                    let start_hwnd = crate::platform::start_menu_state::start_window();
                    restore_app_foreground(self.flyout_focus_return, start_hwnd);
                    self.flyout_focus_return = 0;
                }
                self.evaluate_auto_hide();
                self.update_visuals();
            }
            VK_TAB | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                if !self.island.expanded && self.step_chip_button(vk) {
                    return;
                }
                let vertical = layout::is_vertical(effective_edge(&self.settings));
                let axis_key = if vertical {
                    vk == VK_UP || vk == VK_DOWN
                } else {
                    vk == VK_LEFT || vk == VK_RIGHT
                };
                if vk != VK_TAB && !axis_key {
                    return;
                }
                let reverse = if vk == VK_TAB {
                    win32::is_shift_down()
                } else if vertical {
                    vk == VK_UP
                } else {
                    vk == VK_LEFT
                };
                if self.island.expanded
                    && self.island.pre_process_input(if reverse {
                        IslandInput::Left
                    } else {
                        IslandInput::Right
                    }) == InputDisposition::Consumed
                {
                    return;
                }
                let next = self.next_keyboard_focus_cell(reverse);
                self.set_keyboard_focus_cell(next, false);
            }
            VK_RETURN | VK_SPACE => self.activate_keyboard_slot(),
            // The expanded island owns Home/End paging itself; dock
            // navigation only jumps while it is collapsed.
            VK_HOME | VK_END if !self.island.expanded => {
                let cell = self.keyboard_focus_edge_cell(vk == VK_END);
                self.set_keyboard_focus_cell(cell, false);
            }
            VK_PRIOR | VK_NEXT if !self.island.expanded => {
                self.rotate_focused_group(vk == VK_PRIOR);
            }
            _ => {}
        }
    }
}

fn submit_dock_frame(due: bool, moving: bool, genie_active: bool) -> bool {
    due || moving || !genie_active
}

#[test]
fn genie_only_ticks_skip_the_dock_after_its_resting_frame() {
    let mut due = true;
    let frames = [true, false, false].map(|moving| {
        let submit = submit_dock_frame(due, moving, true);
        due = moving;
        submit
    });
    assert_eq!(frames, [true, true, false]);
    assert!(submit_dock_frame(true, false, true));
}

impl DockState {
    fn handle_dock_vsync(&mut self) {
        // One theme sample per frame: theme mutations only happen on this
        // thread, and DockWndProcGuard rejects nested frames for one window, so
        // every query the frame makes can share it.
        self.frame_theme_status = Some(design::theme::ThemeManager::status());
        self.run_dock_frame();
        self.frame_theme_status = None;
    }

    fn run_dock_frame(&mut self) {
        VSYNC_REPOST_PENDING.with(|pending| pending.set(false));
        self.tick_pending.store(false, Ordering::Release);
        if self.is_suspended() {
            self.set_animating(false);
            self.dock_frame_due = false;
            self.last_frame = None;
            return;
        }
        let now = Instant::now();
        if self.genie.is_none() && !self.is_animating() && !self.has_pending_motion(now) {
            return;
        }
        crate::dock::dcomp::counters::record(crate::dock::dcomp::counters::Counter::FrameTick);
        let due = std::mem::take(&mut self.dock_frame_due);
        let (moving, prepared) = self.step_animations(now);
        self.update_preview_anchor();
        self.dock_frame_due |= moving;
        let had_genie = self.genie.is_some();
        if had_genie {
            self.tick_genie();
        }
        let genie_active = self.genie.is_some();
        let effective = effective_animations_enabled(
            self.settings.animations_enabled,
            self.settings.focus_mode,
        );
        if !vsync_tick_allowed(effective, moving || genie_active) {
            // Park BEFORE submitting the final snapped frame so `sync_rect_quantized`
            // sees `is_animating() == false` and snaps glass surfaces cleanly once.
            self.set_animating(false);
        }
        if had_genie && !genie_active {
            self.evaluate_auto_hide();
        }
        if submit_dock_frame(due, moving, genie_active) {
            // A genie completion may have changed the dock since hit testing.
            if !self.draw_frame(if had_genie { None } else { prepared }) {
                // Preserve the immediate retry only when the native update failed.
                self.sync_input_region();
            }
        }
    }

    /// Bounded reaction to a reported GPU fault: rebuild the dock windows once,
    /// back off, or shut down safely. Recovery state lives in
    /// [`crate::dock::dcomp::recovery`]; this method only performs the chosen
    /// action on the UI thread.
    fn handle_graphics_fault(&mut self) {
        use crate::dock::dcomp::recovery::{self, Action};

        if self.is_suspended() {
            // A lock, RDP transition or display-off can lose the device while
            // nothing draws. Do not spend the bounded recovery budget then:
            // park a pending retry (re-armed on resume) and let the next
            // failing commit re-report a fresh fault.
            if recovery::suppressed() {
                // SAFETY: killing this dock's own one-shot timer on its UI thread.
                unsafe {
                    let _ = KillTimer(self.hwnd as HWND, TIMER_GRAPHICS_RECOVERY);
                }
            } else {
                let _ = recovery::take_fault();
            }
            return;
        }

        let now = Instant::now();
        match recovery::poll(now) {
            Action::None => {
                if recovery::plain_surface() && self.spatial_glass.is_some() {
                    opentaskbar_core::log::warn(
                        "Live glass keeps failing; using the plain dock surface until restart.",
                    );
                    self.rebuild_theme_surfaces();
                    self.update_visuals();
                }
            }
            Action::Rebuild => {
                let current = design::spatial_glass::graphics_generation();
                opentaskbar_core::log::warn(format!(
                    "GPU device lost (engine generation {}, current {current}, attempt {}): rebuilding dock windows.",
                    self.dcomp.generation,
                    recovery::attempts()
                ));
                self.rebuild_for_graphics_fault();
            }
            Action::Wait(delay) => {
                // Park animation frames: nothing may touch the lost device
                // until the retry fires.
                self.set_animating(false);
                let backoff_ms =
                    u32::try_from(delay.as_millis().clamp(1, 60_000)).unwrap_or(60_000);
                // One-shot retry: no frames are drawn meanwhile, so the lost
                // device is not touched in a busy loop.
                // SAFETY: re-arming this dock's own one-shot timer on its UI thread.
                if unsafe { SetTimer(self.hwnd as HWND, TIMER_GRAPHICS_RECOVERY, backoff_ms, None) }
                    == 0
                {
                    // Without the timer the pending fault would suppress every
                    // later commit forever. Retry immediately instead; the
                    // attempt was already counted, so recovery stays bounded.
                    recovery::retry_now();
                    opentaskbar_core::log::error(
                        "GPU device lost: recovery timer could not be armed; retrying immediately.",
                    );
                    self.rebuild_for_graphics_fault();
                }
            }
            Action::GiveUp => {
                opentaskbar_core::log::error(
                    "GPU device lost: recovery attempts exhausted; shutting down to restore the taskbar.",
                );
                // A normal close restores the native taskbar and exits; the
                // watchdog can relaunch the app afterwards.
                // SAFETY: posts to this dock's own window on its UI thread.
                unsafe { PostMessageW(self.hwnd as HWND, WM_CLOSE, 0, 0) };
            }
        }
    }

    /// Leaves this dock's message loop for an in-process rebuild, or closes it
    /// safely when a rebuild cannot be queued (shutdown in progress).
    fn rebuild_for_graphics_fault(&mut self) {
        self.cancel_genie(true);
        if run::request_rebuild(run::RebuildReason::Graphics) || run::rebuild_pending() {
            // run.rs recreates every dock window and keeps the taskbar replacement.
            // SAFETY: posts to this UI thread, whose loop handles the rebuild.
            unsafe { PostQuitMessage(0) };
        } else {
            // SAFETY: posts to this dock's own window on its UI thread.
            unsafe { PostMessageW(self.hwnd as HWND, WM_CLOSE, 0, 0) };
        }
    }

    fn handle_window_creation_timer(&mut self) {
        // One-shot: Windows does not repeat it, but kill it explicitly so a
        // re-armed chain always starts from a clean self.
        unsafe {
            let _ = KillTimer(self.hwnd as HWND, TIMER_WINDOW_CREATION);
        }
        if self.is_suspended() {
            self.stop_window_creation_follow_up();
            return;
        }
        // Bypass the poll throttle for this event-driven scan. If another
        // scan is still in flight the dirty flag replays this one.
        if self.any_drag_active() {
            // A drag freezes snapshots; re-arm this step instead of consuming
            // the chain empty. The dirty flag survives for the later scan.
            self.window_snapshot_dirty = true;
            self.defer_window_creation_follow_up();
        } else {
            self.window_snapshot_dirty = true;
            if self.sync_slots(true) {
                self.update_visuals();
            }
            self.advance_window_creation_follow_up();
        }
    }

    /// Periodic shell poll: reservation recovery, slots, tray and input region.
    /// Runs all due wake sources while deferring intermediate re-arms so the OS
    /// timer is armed at most once per batch (preserving bounded failure backoff).
    fn run_due_wakes_batch(&mut self, due: WakeBatch) {
        self.wakes.begin_arm_batch();
        if due.contains(WakeSource::Poll) {
            self.tick_poll();
        }
        if due.contains(WakeSource::Widgets) {
            self.tick_widgets();
        }
        if due.contains(WakeSource::WindowClose) {
            self.tick_window_close();
        }
        if due.contains(WakeSource::ClockSecond) {
            self.tick_clock_second();
        }
        if due.contains(WakeSource::ClockHand) {
            self.tick_clock_hand();
        }
        if due.contains(WakeSource::WidgetRotation) {
            self.tick_rotation();
        }
        if due.contains(WakeSource::WidgetExpand) {
            self.tick_chip_expand();
        }
        self.wakes.end_arm_batch();
        self.arm_wake_timer();
    }

    fn tick_poll(&mut self) {
        self.wakes.set_at(
            WakeSource::Poll,
            Instant::now() + poll_interval(self.target_hidden),
        );
        if !self.is_secondary {
            opentaskbar_shell::watchdog::heartbeat();
        }
        self.recover_shell_reservation();
        if !self.is_secondary {
            if self.taskbar_start_retries > 0 {
                self.retry_taskbar_start();
            }
            self.retry_display_change();
            opentaskbar_shell::session::rearm_degraded_if_pending();
            crate::dock::run::acknowledge_update_startup();
            crate::recover_pending_shell_identity();
            if opentaskbar_shell::taskbar::keep_recovery_armed() {
                let _ = opentaskbar_shell::taskbar::ensure_hidden();
            } else {
                crate::dock::run::taskbar_replacement_lost();
            }
        }
        // Track the user's real target app for the Keyboard Layout widget.
        self.note_external_foreground();
        self.check_edit_focus();
        self.reconcile_pointer_after_interaction();
        // A missed mouse-leave must not leave the full headroom region in
        // place: this cheap validation runs on the existing poll timer.
        self.sync_input_region();
        let slots_changed = self.sync_slots(true);
        let tray_changed = self.sync_live_tray_icons();
        self.request_tray_refresh_if_stale(Instant::now());
        if !self.is_secondary {
            settings_ui::sweep_exited_settings_children();
        }
        self.evaluate_auto_hide();
        if slots_changed || tray_changed {
            self.update_visuals();
        }
    }

    /// Widget refresh tick: shared by the coalesced timer and immediate posts.
    fn tick_widgets(&mut self) {
        // Expired minimize snapshots hold full-window GPU textures; free them
        // once their TTL passes instead of keeping them until the next capture.
        self.evict_expired_genie_snapshots(Instant::now());
        if dynamic_island::is_modal_flyout_active() {
            if self.tick_and_repaint_live_chips() {
                self.update_visuals();
            }
            self.arm_widgets_timer(false);
            return;
        }
        if self.widget_drag.is_some_and(|d| d.active) {
            self.arm_widgets_timer(false);
            return;
        }
        // A dock without widgets would only duplicate the main dock's toasts.
        let alerts_changed = !self.renders_no_widgets() && self.check_ai_quota_resets();
        // A widget tick repaints chips on the UI thread; while an
        // animation (scroll/magnification) is running, defer it to the
        // next tick instead of dropping frames mid-gesture.
        // While the dock is fully auto-hidden nothing on the dock is on
        // screen: skip the chip rebuild and frame commit entirely. The
        // runtime still advances timers, reminders and provider schedules
        // at the 20 s cadence (without starting remote fetches) and the
        // islands keep ticking; the reveal path refreshes immediately.
        // Cheap alert checks above still run every tick.
        let fully_hidden = self.target_hidden && self.hide_motion.value >= 0.98;
        // Only a refresh that actually ticked the widget runtime leaves a
        // deadline list current enough to pull the timer earlier; every other
        // path re-arms at the base cadence.
        let mut deadlines_fresh = false;
        if fully_hidden {
            let now = Instant::now();
            let last = *self.hidden_refresh_at.get_or_insert(now);
            if crate::dock::visual::hidden_refresh_due(last, now) {
                self.hidden_refresh_at = Some(now);
                self.refresh_widgets_while_hidden();
            }
        } else {
            self.hidden_refresh_at = None;
            if !self.is_animating() {
                if self.refresh_widgets() || alerts_changed {
                    // Widget size and structure changes already invalidate layout
                    // during refresh. A changed chip surface alone keeps hit testing valid.
                    self.draw_frame(None);
                }
                deadlines_fresh = self.polls_widget_telemetry();
            }
        }
        self.arm_widgets_timer(deadlines_fresh);
        self.sync_clock_second_timer();
        self.sync_rotation_timer();
        self.display_care_tick();
        self.sync_widget_anim_timer();
    }

    /// Close watcher: detects windows that vanished between snapshots.
    fn tick_window_close(&mut self) {
        if self.drag.is_none()
            && self
                .slots
                .iter()
                .any(|slot| last_window_closed(slot, tracked_window_is_visible))
        {
            self.window_close_fast_until = Some(Instant::now() + WINDOW_CLOSE_FAST_HOLD);
            if self.sync_slots(true) {
                self.update_visuals();
            }
        }
        // The coalesced timer is one-shot per deadline: re-register in both
        // branches (the fast hold keeps the 50 ms cadence).
        self.sync_window_close_timer();
    }

    /// Seconds clock: repaints the seconds chip at the wall-clock boundary.
    fn tick_clock_second(&mut self) {
        if !self.is_suspended()
            && !dynamic_island::is_modal_flyout_active()
            && let Some(index) = self.seconds_clock_index()
            && self.paint_dock_widget_chip(index)
        {
            self.update_visuals();
        }
        self.sync_clock_second_timer();
    }

    /// Analog clock second-hand glide: advances one eased step and commits the
    /// repainted chip surface without re-laying out the dock.
    fn tick_clock_hand(&mut self) {
        if self.wakes.contains(WakeSource::ClockHand) {
            // An earlier handler in the same wake batch (ClockSecond or Widgets)
            // just started a fresh motion; leave its newly armed wake alone.
            return;
        }
        let Some(index) = self.seconds_clock_index() else {
            return;
        };
        if !self.widget_visuals[index].clock_hand.active() {
            return;
        }
        if !self.clock_hand_motion_enabled() {
            self.widget_visuals[index].clock_hand.finish();
            if !self.is_suspended()
                && !self.target_hidden
                && !self.fullscreen_on_own_monitor
                && self.paint_dock_widget_chip(index)
            {
                self.dcomp.commit_if_dirty();
            }
            return;
        }
        let more = self.widget_visuals[index].clock_hand.advance();
        if self.paint_dock_widget_chip(index) {
            self.dcomp.commit_if_dirty();
        }
        if more {
            self.wakes.set_at(
                WakeSource::ClockHand,
                Instant::now() + ClockHandMotion::STEP_INTERVAL,
            );
        }
    }

    pub(super) fn handle_tray_owner_message(&mut self, message: u32, wparam: usize, lparam: isize) {
        match message {
            WM_APP_VSYNC => self.handle_dock_vsync(),
            WM_APP_ICONS => {
                if self.sync_live_tray_icons() {
                    self.update_visuals();
                }
                self.drain_loaded_icons();
            }
            WM_TIMER if wparam == TIMER_WINDOW_CREATION => self.handle_window_creation_timer(),
            WM_APP_WINDOW_SNAPSHOT
                if !self.is_suspended()
                    && self.window_snapshot_in_flight
                    && self.sync_slots(true) =>
            {
                self.update_visuals();
            }
            WM_TIMER if wparam == TIMER_SCHEDULER && !self.is_suspended() => {
                // The tray flyout nested loop only serves the poll source; other
                // deadlines stay queued for the main loop.
                let now = Instant::now();
                let poll_only = WakeBatch::only(WakeSource::Poll);
                if self
                    .wakes
                    .next_deadline(poll_only)
                    .is_some_and(|deadline| deadline <= now)
                {
                    self.wakes.take_due_allowing(now, poll_only);
                    let slots_changed = self.sync_slots(true);
                    let tray_changed = self.sync_live_tray_icons();
                    self.request_tray_refresh_if_stale(Instant::now());
                    if slots_changed || tray_changed {
                        self.update_visuals();
                    }
                    self.wakes
                        .set_at(WakeSource::Poll, now + poll_interval(self.target_hidden));
                }
                self.arm_wake_timer_allowing(poll_only);
            }
            _ if message == SHELLHOOK_MSG.load(Ordering::Relaxed) => {
                self.handle_shell_hook(wparam, lparam as usize);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod profile_tests {
    use super::*;
    use opentaskbar_core::hotkey::HotkeyChoice;
    use settings::{DockPosition, DockProfile, DockSize};

    #[test]
    fn dock_profile_applies_full_snapshot() {
        let source = DockSettings {
            position: DockPosition::Left,
            size: DockSize::Compact,
            auto_hide: AutoHideMode::Smart,
            enabled_widgets: vec!["Clock".to_owned(), "Media".to_owned()],
            installed_widgets: vec!["Clock".to_owned(), "Media".to_owned(), "Weather".to_owned()],
            widget_order: vec!["Media".to_owned(), "Clock".to_owned()],
            dock_item_order: vec!["start".to_owned(), "widget:Clock".to_owned()],
            user_unpinned_apps: vec!["hidden.exe".to_owned()],
            dock_width_mode: DockWidthMode::Percent,
            dock_width_pixels: 1200,
            dock_width_percent: 70,
            theme: AppTheme::Dark,
            theme_pack: "nord".to_owned(),
            launcher_hotkey: HotkeyChoice::CtrlSpace,
            dock_hotkey: HotkeyChoice::WinAltD,
            custom_launcher_hotkey: Some("Ctrl+Alt+W".to_owned()),
            custom_dock_hotkey: Some("Ctrl+Alt+D".to_owned()),
            extra: serde_json::Map::from_iter([(
                "CustomAppearance".to_owned(),
                serde_json::json!("nord"),
            )]),
            ..DockSettings::default()
        };
        let profile = crate::ui::settings::snapshot_profile(&source, "Work".to_owned());
        let mut target = DockSettings {
            theme: AppTheme::Light,
            show_system_stats_widget: true,
            user_pinned_apps: vec!["pinned.exe".to_owned()],
            ..DockSettings::default()
        };

        apply_dock_profile(&mut target, &profile);

        assert_eq!(target.active_profile.as_deref(), Some("Work"));
        assert_eq!(target.position, source.position);
        assert_eq!(target.size, source.size);
        assert_eq!(target.auto_hide, source.auto_hide);
        assert_eq!(target.enabled_widgets, source.enabled_widgets);
        assert_eq!(target.installed_widgets, source.installed_widgets);
        assert_eq!(target.widget_order, source.widget_order);
        assert_eq!(target.dock_item_order, source.dock_item_order);
        assert_eq!(target.user_unpinned_apps, source.user_unpinned_apps);
        assert_eq!(target.user_pinned_apps, ["pinned.exe"]);
        assert_eq!(target.dock_width_mode, source.dock_width_mode);
        assert_eq!(target.dock_width_pixels, source.dock_width_pixels);
        assert_eq!(target.dock_width_percent, source.dock_width_percent);
        assert_eq!(target.theme, source.theme);
        assert_eq!(target.theme_pack, source.theme_pack);
        assert_eq!(target.launcher_hotkey, source.launcher_hotkey);
        assert_eq!(target.dock_hotkey, source.dock_hotkey);
        assert_eq!(target.custom_launcher_hotkey, source.custom_launcher_hotkey);
        assert_eq!(target.custom_dock_hotkey, source.custom_dock_hotkey);
        assert_eq!(target.extra, source.extra);
        assert!(target.show_clock_widget);
        assert!(!target.show_system_stats_widget);

        let legacy = DockProfile {
            name: "Legacy".to_owned(),
            ..DockProfile::default()
        };
        apply_dock_profile(&mut target, &legacy);
        assert_eq!(target.enabled_widgets, [] as [std::string::String; 0]);
        assert_eq!(target.installed_widgets, source.installed_widgets);
        assert_eq!(target.theme_pack, "nord");

        let empty =
            crate::ui::settings::snapshot_profile(&DockSettings::default(), "Empty".to_owned());
        apply_dock_profile(&mut target, &empty);
        assert!(target.enabled_widgets.is_empty() && target.installed_widgets.is_empty());
        assert!(target.widget_order.is_empty() && target.dock_item_order.is_empty());
        assert_eq!(target.user_unpinned_apps, [] as [std::string::String; 0]);
        assert!(!target.show_clock_widget);
        assert_eq!(target.theme_pack, "");
    }
}
