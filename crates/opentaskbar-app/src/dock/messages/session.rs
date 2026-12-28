#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
use crate::dock::*;

impl DockState {
    /// After a secure-desktop session switch the cached foreground/Start state is
    /// stale. Re-sample it on the UI thread so the next Start click restores to
    /// the correct application instead of the lock screen.
    pub(crate) fn resync_foreground_after_session(&mut self) {
        let foreground = unsafe { GetForegroundWindow() } as usize;
        let start_hwnd = crate::platform::start_menu_state::start_window();
        self.flyout_focus_return = restore_target_for_press(foreground, start_hwnd, self.hwnd);
        self.start_restore_hwnd = self.flyout_focus_return;
        self.pressed_shell_start_was_open = crate::platform::start_menu_state::is_open();
        self.keyboard_focus = None;
        self.keyboard_hovered_app = None;
        // Refresh The cached Start window without walking windows here:
        // a dock activation note is the same signal the normal click path uses.
        if crate::platform::start_menu_state::is_open() {
            crate::platform::start_menu_state::on_dock_activated();
        }
        self.overlap_dirty = true;
        self.evaluate_auto_hide();
    }

    /// Session switch / lock resets all transient UI (`App.xaml.cs` SessionSwitch).
    pub(crate) fn reset_transient_ui(&mut self) {
        self.island.reset_transient();
        cancel_capture_for_dock(self.hwnd as HWND);
        self.cancel_edit_press();
        self.touch.cancel();
        self.pressed_idx = None;
        self.pressed_shell = None;
        self.pressed_shell_start_was_open = false;
        self.pressed_shell_search_was_open = false;
        self.pressed_tray = false;
        self.pressed_tray_pin = None;
        self.pressed_middle_tray_pin = None;
        self.pressed_bin = false;
        self.pressed_widget = None;
        self.pressed_scroll = None;
        self.pressed_middle = None;
        self.keyboard_focus = None;
        self.keyboard_hovered_app = None;
        self.drag = None;
        self.stack_drag = None;
        self.widget_drag = None;
        self.tray_drag = None;
        if self.media_scrub.take().is_some() {
            self.widget_runtime.cancel_media_drag();
        }
        self.cancel_content_order_drag();
        self.resize_drag = None;
        self.scroll_pan = None;
        unsafe {
            let _ = KillTimer(self.hwnd as HWND, TIMER_DRAG_MERGE);
        }
        self.session_max_scale = layout::MAX_FISHEYE_SCALE;
        self.hide_preview_now();
        self.hovered_shell = None;
        self.hovered_tray = false;
        self.hovered_tray_pin = None;
        self.hovered_bin = false;
        self.hovered_stack = None;
        self.pressed_stack = None;
        self.stack_hover_x = None;
        self.hover_rest_sm = None;
        self.hovered_widget = None;
        self.hovered_widget_sub = None;
        self.disarm_hover_intent();
        self.widget_runtime.hover.reset();
        self.hover_flyout_pending = None;
        self.hover_flyout_open = false;
        self.hover_capture_id = None;
        clear_escape_click_latch();
        self.hovered_scroll = None;
        self.hovered_resize = None;
        self.hover_mouse_x = None;
        self.hovered_idx = None;
        self.last_mouse_move = None;
        self.win_key_reveal_until = None;
        // A session switch can change the desktop/HWND state outside this dock;
        // force the next sync to re-read the real Win32 state.
        self.invalidate_native_visibility();
        // Session switch/lock is a genuine shell change: request a rescan, still
        // subject to the 1 s minimum interval.
        self.overlap_dirty = true;
        if !self.is_suspended() {
            self.evaluate_auto_hide();
            self.ensure_animation();
            self.update_visuals();
        }
    }
}
