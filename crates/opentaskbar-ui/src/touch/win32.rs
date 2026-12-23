//! Win32 glue for `WM_TOUCH`: decode the packed batch into [`TouchEvent`]s.
//!
//! A `WM_TOUCH` message carries the contact count in `wParam`'s loword and an
//! `HTOUCHINPUT` handle in `lParam`. `GetTouchInputInfo` fills one `TOUCHINPUT`
//! per contact: screen pixels x100, system timestamps and per-contact flags.
//! This helper converts each contact into a [`TouchEvent`] in the window's
//! **client DIPs** (the unit [`super::TouchRecognizer`] expects) plus the raw
//! screen pixels so a surface can `SetCursorPos` and keep `GetCursorPos`-based
//! code (dock resize, hover) consistent under touch.

use super::TouchEvent;
use std::mem::size_of;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::Input::Touch::{
    CloseTouchInputHandle, GetTouchInputInfo, HTOUCHINPUT, TOUCHEVENTF_DOWN, TOUCHEVENTF_MOVE,
    TOUCHEVENTF_PALM, TOUCHEVENTF_UP, TOUCHINPUT,
};

/// One decoded contact: the recognizer event, the clock instant to feed it
/// with, and the contact's screen position in pixels.
pub struct DecodedTouch {
    pub event: TouchEvent,
    pub at: Instant,
    pub screen_x: i32,
    pub screen_y: i32,
}

/// `TOUCHINPUT` coordinates are given in hundredths of a pixel. Round to the
/// nearest pixel so negative (left/top) screen coordinates are not truncated
/// toward zero.
#[must_use]
pub(super) fn hundredths_to_px(value: i32) -> i32 {
    (value as f32 / 100.0).round() as i32
}

/// Decodes a `WM_TOUCH` batch. `wparam`'s loword is the contact count,
/// `lparam` is the `HTOUCHINPUT` handle, `dpi` is the surface's scale
/// (client px / dpi = DIPs). Returns an empty vec when the batch is empty or
/// `GetTouchInputInfo` fails.
///
/// # Safety
/// `hwnd` must be a valid window handle owned by the calling thread.
pub unsafe fn decode_wm_touch(
    hwnd: HWND,
    wparam: usize,
    lparam: isize,
    dpi: f32,
) -> Vec<DecodedTouch> {
    let count = (wparam & 0xffff) as u32;
    if count == 0 {
        return Vec::new();
    }
    let mut inputs = vec![TOUCHINPUT::default(); count as usize];
    // SAFETY: `inputs.as_mut_ptr()` is a valid `TOUCHINPUT` array of `count`
    // elements for the duration of the call; `lparam` is the batch handle.
    let ok = unsafe {
        GetTouchInputInfo(
            lparam as HTOUCHINPUT,
            count,
            inputs.as_mut_ptr(),
            size_of::<TOUCHINPUT>() as i32,
        )
    };
    if ok == 0 {
        return Vec::new();
    }
    // SAFETY: the handle came from this same WM_TOUCH batch.
    unsafe { CloseTouchInputHandle(lparam as HTOUCHINPUT) };

    // Anchor the batch clock at "now"; per-contact `dwTime` deltas preserve the
    // real spacing the recognizer needs for flick velocity. If `dwTime` is ever
    // invalid the deltas collapse to 0 and cross-batch timing still works via
    // the per-call `Instant::now()` anchor.
    let base = Instant::now();
    let first_time = inputs.first().map_or(0, |ti| ti.dwTime);
    let mut out = Vec::with_capacity(inputs.len());
    for ti in &inputs {
        if ti.dwFlags & TOUCHEVENTF_PALM != 0 {
            continue;
        }
        let at = base + Duration::from_millis(u64::from(ti.dwTime.saturating_sub(first_time)));
        // TOUCHINPUT coordinates are hundredths of a pixel: round to the
        // nearest pixel so negative (left/top) screen coordinates are not
        // truncated toward zero.
        let screen_x = hundredths_to_px(ti.x);
        let screen_y = hundredths_to_px(ti.y);
        let mut pt = POINT {
            x: screen_x,
            y: screen_y,
        };
        // SAFETY: `pt` is a valid point in `hwnd`'s screen space.
        unsafe { ScreenToClient(hwnd, &raw mut pt) };
        let x = pt.x as f32 / dpi;
        let y = pt.y as f32 / dpi;
        let event = if ti.dwFlags & TOUCHEVENTF_DOWN != 0 {
            TouchEvent::Down { id: ti.dwID, x, y }
        } else if ti.dwFlags & TOUCHEVENTF_MOVE != 0 {
            TouchEvent::Move { id: ti.dwID, x, y }
        } else if ti.dwFlags & TOUCHEVENTF_UP != 0 {
            TouchEvent::Up { id: ti.dwID }
        } else {
            continue;
        };
        out.push(DecodedTouch {
            event,
            at,
            screen_x,
            screen_y,
        });
    }
    out
}
