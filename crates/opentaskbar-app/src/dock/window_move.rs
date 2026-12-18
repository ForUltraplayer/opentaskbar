use crate::dock::*;
use crate::ui::menu::{MenuEntry, MenuIcon};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowPlacement, IsIconic, IsZoomed, SW_SHOWMAXIMIZED, SW_SHOWNOACTIVATE,
    SetWindowPlacement, WINDOWPLACEMENT, WPF_ASYNCWINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
};

static WINDOW_MOVE_ACTIVE: AtomicBool = AtomicBool::new(false);

struct WindowMoveGuard;

impl Drop for WindowMoveGuard {
    fn drop(&mut self) {
        WINDOW_MOVE_ACTIVE.store(false, Ordering::Release);
    }
}

fn monitor_info(handle: usize) -> Option<MONITORINFO> {
    if handle == 0 {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: The monitor handle comes from the current display topology and
    // the output structure has the size required by GetMonitorInfoW.
    (unsafe { GetMonitorInfoW(handle as _, &raw mut info) } != 0).then_some(info)
}

/// Move the restored rectangle in workspace coordinates, preserving the
/// window's show state and its logical size across display DPI changes.
fn move_window(window: &PreviewItem, source: &MonitorInfo, target: &MonitorInfo) -> bool {
    if !window.is_current()
        || !win32::is_window_on_monitor(window.hwnd, source.handle)
        || source.handle == target.handle
    {
        return false;
    }
    let Some(target_info) = monitor_info(target.handle) else {
        return false;
    };
    let hwnd = window.hwnd as HWND;
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: placement is a correctly sized output buffer for a validated HWND.
    if unsafe { GetWindowPlacement(hwnd, &raw mut placement) } == 0 {
        return false;
    }
    let normal = placement.rcNormalPosition;
    let width = normal.right.saturating_sub(normal.left);
    let height = normal.bottom.saturating_sub(normal.top);
    let work = target_info.rcWork;
    let work_width = work.right.saturating_sub(work.left);
    let work_height = work.bottom.saturating_sub(work.top);
    if width <= 0
        || height <= 0
        || work_width <= 0
        || work_height <= 0
        || !source.dpi_scale.is_finite()
        || source.dpi_scale <= 0.0
        || !target.dpi_scale.is_finite()
        || target.dpi_scale <= 0.0
    {
        return false;
    }
    let ratio = target.dpi_scale / source.dpi_scale;
    let width = ((width as f32 * ratio).round() as i32).clamp(1, work_width);
    let height = ((height as f32 * ratio).round() as i32).clamp(1, work_height);
    let left = i32::midpoint(work.left, work.right).saturating_sub(width / 2);
    let top = i32::midpoint(work.top, work.bottom).saturating_sub(height / 2);
    // WINDOWPLACEMENT uses workspace coordinates for ordinary top-level
    // windows and screen coordinates for tool windows.
    let tool_window =
        unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOOLWINDOW != 0;
    let (offset_x, offset_y) = if tool_window {
        (0, 0)
    } else {
        (
            work.left - target_info.rcMonitor.left,
            work.top - target_info.rcMonitor.top,
        )
    };
    placement.rcNormalPosition = RECT {
        left: left - offset_x,
        top: top - offset_y,
        right: left + width - offset_x,
        bottom: top + height - offset_y,
    };
    if WINDOW_MOVE_ACTIVE.swap(true, Ordering::AcqRel) {
        return false;
    }
    let guard = WindowMoveGuard;
    let (window_hwnd, pid, target_handle) = (window.hwnd, window.pid, target.handle);
    let worker = std::thread::Builder::new()
        .name("opentaskbar-window-move".into())
        .spawn(move || {
            let _guard = guard;
            let hwnd = window_hwnd as HWND;
            if !tracked_window_is_alive(window_hwnd, pid) {
                return;
            }
            let original_show = placement.showCmd;
            let original_flags = placement.flags;
            let was_special = unsafe { IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 };
            placement.flags |= WPF_ASYNCWINDOWPLACEMENT;
            if was_special {
                // Maximizing before the restored rectangle reaches the target can
                // keep the window on its old display.
                placement.showCmd = SW_SHOWNOACTIVATE as u32;
                placement.flags &= !WPF_RESTORETOMAXIMIZED;
            }
            // SAFETY: the placement is sized and the HWND/PID was checked above.
            if unsafe { SetWindowPlacement(hwnd, &raw const placement) } == 0 {
                opentaskbar_core::log::error("Could not move the selected window to the display");
                return;
            }
            let mut reached = false;
            for _ in 0..40 {
                if !tracked_window_is_alive(window_hwnd, pid) {
                    return;
                }
                // SAFETY: monitor and window queries use the validated HWND.
                if unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) } as usize
                    == target_handle
                {
                    reached = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            if was_special && tracked_window_is_alive(window_hwnd, pid) {
                placement.showCmd = original_show;
                if original_show == SW_SHOWMAXIMIZED as u32 {
                    placement.ptMaxPosition = POINT { x: -1, y: -1 };
                } else {
                    // Preserve the restore-to-maximized flag for minimized windows.
                    placement.flags |= original_flags & WPF_RESTORETOMAXIMIZED;
                }
                // SAFETY: restore the original show state after the move attempt.
                if unsafe { SetWindowPlacement(hwnd, &raw const placement) } == 0 {
                    opentaskbar_core::log::warn("Could not restore the window's show state");
                }
            }
            if reached {
                notify_window_moved();
            } else {
                opentaskbar_core::log::warn("The window did not reach the requested display");
            }
        });
    if worker.is_err() {
        opentaskbar_core::log::error("Could not start the window move worker");
    }
    worker.is_ok()
}

impl DockState {
    /// Returns true once a drop on another dock was recognized, including
    /// cancellation or a window that disappeared while the picker was open.
    pub(crate) fn move_dragged_window_to_dock(&self, idx: usize) -> bool {
        let point = if let Some(point) = super::drag_input::drop_point() {
            point
        } else {
            let mut point = POINT::default();
            // SAFETY: GetCursorPos writes a physical screen point into a local buffer.
            if unsafe { GetCursorPos(&raw mut point) } == 0 {
                return false;
            }
            point
        };
        let Some(dock) = dock_at_screen_point(point, self.hwnd) else {
            return false;
        };
        // SAFETY: MonitorFromWindow accepts a live dock HWND from the registry.
        let target_handle =
            unsafe { MonitorFromWindow(dock as HWND, MONITOR_DEFAULTTONEAREST) } as usize;
        let Some(target) = self.all_monitors.iter().find(|m| m.handle == target_handle) else {
            return true;
        };
        let Some(slot) = self.slots.get(idx) else {
            return true;
        };
        // A mirrored/all-monitor slot may contain live HWNDs owned by several
        // displays. The dragged dock is only the target owner; do not discard
        // source windows merely because they are not on this dock's monitor.
        let windows: Vec<_> = slot
            .windows
            .iter()
            .filter(|window| window.is_current())
            .collect();
        if windows.is_empty() {
            return false;
        }
        let selected = match windows.as_slice() {
            [] => None,
            [window] => Some(*window),
            _ => {
                let entries: Vec<_> = windows
                    .iter()
                    .enumerate()
                    .map(|(index, window)| {
                        let label = if window.title.is_empty() {
                            format!("{} {}", slot.label, index + 1)
                        } else {
                            window.title.clone()
                        };
                        MenuEntry::item(index as u32 + 1, MenuIcon::None, label)
                    })
                    .collect();
                menu::show_popup_menu_at_point(
                    self.hwnd,
                    self.is_dark,
                    &entries,
                    BorderStyle::from_menu_settings(self.is_dark, &self.settings),
                    None,
                    point,
                )
                .and_then(|id| id.checked_sub(1))
                .and_then(|index| windows.get(index as usize).copied())
            }
        };
        if let Some(window) = selected {
            // Resolve the source from the selected HWND itself. This keeps
            // WINDOWPLACEMENT/DPI math correct for a window shown in a
            // mirrored slot but currently living on another display.
            let source_handle =
                unsafe { MonitorFromWindow(window.hwnd as HWND, MONITOR_DEFAULTTONEAREST) }
                    as usize;
            if let Some(source) = self
                .all_monitors
                .iter()
                .find(|monitor| monitor.handle == source_handle)
            {
                let _ = move_window(window, source, target);
            }
        }
        true
    }
}
