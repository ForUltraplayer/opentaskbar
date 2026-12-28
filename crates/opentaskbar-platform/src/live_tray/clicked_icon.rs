//! Position of the notification icon that was clicked last.
//!
//! Many apps place their window or menu next to their icon and ask for its position with
//! `Shell_NotifyIconGetRect` as soon as they receive a click. Explorer fails that request for
//! every icon while its taskbar is hidden, and such an app then opens nothing. The icon the
//! user clicked is in the Dock, so the Dock knows the position.

use std::sync::{Mutex, PoisonError};

use windows_sys::Win32::Foundation::POINT;

use super::super::{
    LiveTrayIcon, ParsedTrayEvent, SHELL_TRAY_SIGNATURE, format_guid_bytes, pack_point_wparam,
    read_u32_le,
};

/// Signature, corner, structure size, padding, window, icon ID and GUID. The window handle has
/// 32 bits for every sender.
const REQUEST_BYTES: usize = 40;
/// Half the width of the icon cell reported around a click.
const HALF_SIZE: i32 = 12;

pub(super) struct ClickedIcon {
    hwnd: usize,
    uid: u32,
    guid: Option<String>,
    point: POINT,
}

static LAST: Mutex<Option<ClickedIcon>> = Mutex::new(None);

impl ClickedIcon {
    pub(super) fn new(icon: &LiveTrayIcon, point: POINT) -> Self {
        Self {
            hwnd: icon.hwnd,
            uid: icon.uid,
            guid: icon.guid.clone(),
            point,
        }
    }

    /// Apps name an icon by GUID or by window and icon ID. Icons with different GUIDs can share
    /// the window and the ID, so a GUID decides alone.
    pub(super) fn is(&self, hwnd: u32, uid: u32, guid: Option<&str>) -> bool {
        if guid.is_some() {
            return self.guid.as_deref() == guid;
        }
        (self.hwnd as u32, self.uid) == (hwnd, uid)
    }

    /// Matches a `NIM_DELETE` event against this icon without letting a non-GUID
    /// delete evict a GUID-based icon (or vice versa) that merely shares `(hwnd, uid)`.
    pub(super) fn matches_delete(&self, event: &ParsedTrayEvent) -> bool {
        match (self.guid.as_deref(), event.guid.as_deref()) {
            (Some(known), Some(deleted)) => known.eq_ignore_ascii_case(deleted),
            (None, None) => (self.hwnd, self.uid) == (event.hwnd, event.uid),
            _ => false,
        }
    }

    /// Answers one request, packed like Explorer does. The top left (1) and the bottom right (2)
    /// corner are asked for separately. `None` for another icon or an unknown request.
    pub(super) fn corner(&self, request: &[u8]) -> Option<usize> {
        if request.len() < REQUEST_BYTES
            || read_u32_le(request, 0)? != SHELL_TRAY_SIGNATURE
            || read_u32_le(request, 8)? != REQUEST_BYTES as u32
        {
            return None;
        }
        let (hwnd, uid) = (read_u32_le(request, 16)?, read_u32_le(request, 20)?);
        if !self.is(
            hwnd,
            uid,
            format_guid_bytes(&request[24..REQUEST_BYTES]).as_deref(),
        ) {
            return None;
        }
        let offset = match read_u32_le(request, 4)? {
            1 => -HALF_SIZE,
            2 => HALF_SIZE,
            _ => return None,
        };
        Some(pack_point_wparam(POINT {
            x: self.point.x.saturating_add(offset),
            y: self.point.y.saturating_add(offset),
        }))
    }
}

/// Call before the click is delivered: the app may ask at once.
pub fn remember_click(icon: &LiveTrayIcon, point: POINT) {
    *LAST.lock().unwrap_or_else(PoisonError::into_inner) = Some(ClickedIcon::new(icon, point));
}

/// An icon that its app removed has no position anymore.
pub(super) fn forget(event: &ParsedTrayEvent) {
    LAST.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take_if(|icon| icon.matches_delete(event));
}

/// The answer for a request that Explorer refused.
pub(super) fn corner(request: &[u8]) -> Option<usize> {
    LAST.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()?
        .corner(request)
}
