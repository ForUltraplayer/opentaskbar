//! Hover activation during OLE drags. All state belongs to the dock UI thread.

use super::{DockState, TIMER_DRAG_HOVER};
use opentaskbar_shell::tracker::{self, WindowIntent};
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, KillTimer, SPI_GETMOUSEHOVERTIME, SetTimer, SystemParametersInfoW,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Window { hwnd: usize, pid: u32 },
    Group { first_hwnd: usize, pid: u32 },
}

fn slot_target(first: Option<(usize, u32)>, count: usize) -> Option<Target> {
    let (hwnd, pid) = first?;
    match count {
        0 => None,
        1 => Some(Target::Window { hwnd, pid }),
        _ => Some(Target::Group {
            first_hwnd: hwnd,
            pid,
        }),
    }
}

fn delay_ms() -> u32 {
    let mut delay = 0u32;
    // SAFETY: the action writes a DWORD into the supplied local variable.
    if unsafe { SystemParametersInfoW(SPI_GETMOUSEHOVERTIME, 0, (&raw mut delay).cast(), 0) } == 0 {
        return 400;
    }
    delay.max(1)
}

impl DockState {
    fn drag_target(&self, point: POINT, preview: bool) -> Option<(Target, Option<usize>)> {
        if self.is_suspended() || self.drag.is_some() {
            return None;
        }
        if preview {
            let popup = self.preview.as_deref()?.try_borrow().ok()?;
            let item = popup.drag_hover_item(point.x, point.y)?;
            return Some((
                Target::Window {
                    hwnd: item.hwnd,
                    pid: item.pid,
                },
                None,
            ));
        }
        let mut local = point;
        // SAFETY: the dock owns this HWND and the point is local storage.
        if unsafe { ScreenToClient(self.hwnd as HWND, &raw mut local) } == 0 {
            return None;
        }
        let idx = self.app_slot_at(local.x as f32 / self.dpi, local.y as f32 / self.dpi)?;
        let windows = &self.slots.get(idx)?.windows;
        let target = slot_target(
            windows.first().map(|first| (first.hwnd, first.pid)),
            windows.len(),
        )?;
        Some((target, Some(idx)))
    }

    pub(crate) fn update_drag_hover(&mut self, point: POINT, preview: bool) {
        let target = self.drag_target(point, preview).map(|(target, _)| target);
        if target == self.drag_hover {
            return;
        }
        self.cancel_drag_hover();
        if let Some(target) = target {
            super::external_drop::set_hover_only(self.hwnd, true);
            // SAFETY: the timer is owned by the dock HWND and killed on leave or teardown.
            if unsafe { SetTimer(self.hwnd as HWND, TIMER_DRAG_HOVER, delay_ms(), None) } != 0 {
                self.drag_hover = Some(target);
            }
        }
    }

    pub(crate) fn cancel_drag_hover(&mut self) {
        self.drag_hover = None;
        super::external_drop::set_hover_only(self.hwnd, false);
        unsafe {
            KillTimer(self.hwnd as HWND, TIMER_DRAG_HOVER);
        }
    }

    pub(crate) fn finish_drag_hover(&mut self) {
        unsafe {
            KillTimer(self.hwnd as HWND, TIMER_DRAG_HOVER);
        }
        let Some(target) = self.drag_hover else {
            return;
        };
        let mut point = POINT::default();
        if unsafe { GetCursorPos(&raw mut point) } == 0 {
            self.cancel_drag_hover();
            return;
        }
        let resolved = self
            .drag_target(point, true)
            .or_else(|| self.drag_target(point, false));
        let Some((current, slot)) = resolved.filter(|(current, _)| *current == target) else {
            self.cancel_drag_hover();
            return;
        };
        match current {
            Target::Window { hwnd, pid } => {
                tracker::execute_window_intent(WindowIntent::Activate { hwnd, pid });
            }
            Target::Group { .. } => {
                if let Some(idx) = slot {
                    self.show_preview_for_slot_with_policy(idx, true);
                }
            }
        }
        // Keep the target until leave so subsequent DragOver calls do not repeat activation.
    }
}

#[cfg(test)]
mod tests {
    use super::{Target, slot_target};

    #[test]
    fn running_window_count_selects_activation_or_preview() {
        assert_eq!(slot_target(None, 0), None);
        assert_eq!(slot_target(Some((10, 42)), 0), None);
        assert_eq!(
            slot_target(Some((10, 42)), 1),
            Some(Target::Window { hwnd: 10, pid: 42 })
        );
        assert_eq!(
            slot_target(Some((10, 42)), 2),
            Some(Target::Group {
                first_hwnd: 10,
                pid: 42
            })
        );
    }

    #[test]
    fn recycled_handles_do_not_match_pending_targets() {
        assert_ne!(
            slot_target(Some((10, 42)), 1),
            slot_target(Some((10, 43)), 1)
        );
    }
}
