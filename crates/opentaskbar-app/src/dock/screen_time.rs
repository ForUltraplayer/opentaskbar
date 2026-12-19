//! Dock-side wiring for the local Screen Time widget: owns the event-driven
//! foreground hook, forwards session/power/clock transitions to the tracker and
//! flushes it on shutdown. No timers are created here.

use opentaskbar_platform::screen_time::{current_foreground_hwnd, install_foreground_hook};
use windows_sys::Win32::UI::WindowsAndMessaging::WM_APP;

use crate::dock::DockState;

/// Posted by the out-of-context foreground WinEvent hook (`wparam` = foreground
/// `HWND`). The UI thread resolves the process off the hook callback.
pub(crate) const WM_APP_SCREEN_TIME_FOREGROUND: u32 = WM_APP + 0x3B;
/// `WM_TIMECHANGE`: wall-clock step, timezone or DST change.
pub(crate) const WM_TIMECHANGE: u32 = 0x001E;
/// `PBT_APMSUSPEND`: the machine is about to sleep.
pub(crate) const PBT_APMSUSPEND: u32 = 0x0004;

impl DockState {
    /// True when this dock should own the foreground hook: only the primary
    /// dock tracks (one hook, one writer), and only while the widget and its
    /// tracking switch are on.
    fn wants_screen_time_hook(&self) -> bool {
        !self.is_secondary
            && self.settings.is_widget_enabled("screentime")
            && self.settings.screen_time_tracking_enabled()
    }

    /// Installs or removes the foreground hook to match the current settings and
    /// picks up a "Clear history" issued by the Settings process. Idempotent;
    /// called at startup and after every settings reload.
    pub(crate) fn sync_screen_time_tracking(&mut self) {
        if self.is_secondary {
            return;
        }
        if self.widget_runtime.sync_screen_time_external_clear() {
            self.tooltip_cache = None;
        }
        if self.settings.is_widget_enabled("screentime") {
            self.widget_runtime.ensure_screen_time_loaded();
            self.widget_runtime
                .prefetch_screen_time_icons(opentaskbar_widgets::screen_time::local_now().0, 3);
        }
        let want = self.wants_screen_time_hook();
        if want && self.screen_time_hook.is_some() {
            return;
        }
        if !want {
            self.screen_time_hook = None;
            self.widget_runtime
                .on_screen_time_tracking_off(!self.settings.is_widget_enabled("screentime"));
            return;
        }
        self.screen_time_hook = install_foreground_hook(self.hwnd, WM_APP_SCREEN_TIME_FOREGROUND);
        if self.screen_time_hook.is_none() {
            opentaskbar_core::log::warn("Screen time: foreground hook unavailable");
        } else {
            // Count the window that is already focused instead of waiting for
            // the next switch.
            let hwnd = current_foreground_hwnd();
            if hwnd != 0 {
                self.widget_runtime
                    .on_screen_time_foreground(hwnd, &self.settings);
            }
            self.widget_runtime
                .on_screen_time_suspension(self.session_locked, self.display_off);
        }
    }

    /// Handles a foreground-change message posted by the hook.
    pub(crate) fn handle_screen_time_foreground(&mut self, hwnd: usize) {
        if self.screen_time_hook.is_none() {
            return;
        }
        self.widget_runtime
            .on_screen_time_foreground(hwnd, &self.settings);
    }
}
