//! Native hover tooltip for compact island capsules that hide their label, such as
//! the World Clock flip digits whose city and offset appear only on hover.

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::Controls::{
    ICC_WIN95_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, TOOLTIPS_CLASSW, TTF_ABSOLUTE,
    TTF_TRACK, TTM_ADDTOOLW, TTM_TRACKACTIVATE, TTM_TRACKPOSITION, TTM_UPDATETIPTEXTW,
    TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindowRect, SendMessageW, WS_EX_LAYOUTRTL, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

/// A tracking tooltip owned by one island window.
pub(crate) struct ChipTooltip {
    hwnd: HWND,
    owner: HWND,
    /// NUL-terminated text the tool points at; kept alive while the tool exists.
    text: Vec<u16>,
    shown: bool,
}

impl ChipTooltip {
    /// Creates the hidden tooltip; `None` when Windows refuses the window.
    pub(crate) fn create(owner: usize) -> Option<Self> {
        let owner = owner as HWND;
        let mut text = vec![0_u16];
        // SAFETY: plain Win32 calls; every pointer refers to a live local or field, and
        // the tool text buffer outlives the tool because both live in `Self`.
        unsafe {
            let init = INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_WIN95_CLASSES,
            };
            InitCommonControlsEx(&raw const init);
            let ex_style = WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | if opentaskbar_ui::direction::direction().is_rtl() {
                    WS_EX_LAYOUTRTL
                } else {
                    0
                };
            let hwnd = CreateWindowExW(
                ex_style,
                TOOLTIPS_CLASSW,
                std::ptr::null(),
                WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP,
                0,
                0,
                0,
                0,
                owner,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return None;
            }
            let info = tool_info(owner, &mut text);
            SendMessageW(hwnd, TTM_ADDTOOLW, 0, &raw const info as isize);
            Some(Self {
                hwnd,
                owner,
                text,
                shown: false,
            })
        }
    }

    /// Shows `text` centered horizontally on `center_x`, with its top edge at `top` (screen px).
    pub(crate) fn show(&mut self, text: &str, center_x: i32, top: i32) {
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: the tooltip and owner are live windows; `self.text` stays alive as the
        // tool's text pointer until the next update replaces it.
        unsafe {
            if wide != self.text {
                self.text = wide;
                let info = tool_info(self.owner, &mut self.text);
                SendMessageW(self.hwnd, TTM_UPDATETIPTEXTW, 0, &raw const info as isize);
            }
            let info = tool_info(self.owner, &mut self.text);
            SendMessageW(self.hwnd, TTM_TRACKPOSITION, 0, pack_point(center_x, top));
            if !self.shown {
                SendMessageW(self.hwnd, TTM_TRACKACTIVATE, 1, &raw const info as isize);
                self.shown = true;
            }
            let mut rect = RECT::default();
            if GetWindowRect(self.hwnd, &raw mut rect) != 0 {
                let half = (rect.right - rect.left) / 2;
                SendMessageW(
                    self.hwnd,
                    TTM_TRACKPOSITION,
                    0,
                    pack_point(center_x - half, top),
                );
            }
        }
    }

    pub(crate) fn hide(&mut self) {
        if !self.shown {
            return;
        }
        // SAFETY: the tooltip and owner are live windows.
        unsafe {
            let info = tool_info(self.owner, &mut self.text);
            SendMessageW(self.hwnd, TTM_TRACKACTIVATE, 0, &raw const info as isize);
        }
        self.shown = false;
    }
}

impl Drop for ChipTooltip {
    fn drop(&mut self) {
        // SAFETY: the tooltip window belongs to this struct and is destroyed once.
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

fn tool_info(owner: HWND, text: &mut [u16]) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_TRACK | TTF_ABSOLUTE,
        hwnd: owner,
        uId: 1,
        lpszText: text.as_mut_ptr(),
        ..Default::default()
    }
}

/// `MAKELPARAM(x, y)` for screen coordinates, which may be negative.
fn pack_point(x: i32, y: i32) -> isize {
    let low = u32::from(x as u16);
    let high = u32::from(y as u16) << 16;
    (low | high) as isize
}

#[cfg(test)]
mod tests {
    use super::pack_point;

    #[test]
    fn track_position_packs_signed_screen_coordinates() {
        assert_eq!(pack_point(0x0A, 0x14), (0x14 << 16) | 0x0A);
        let packed = pack_point(-5, 7) as u32;
        assert_eq!(packed as u16 as i16, -5);
        assert_eq!((packed >> 16) as u16 as i16, 7);
    }
}
