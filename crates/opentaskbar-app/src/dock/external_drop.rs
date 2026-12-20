//! OLE file drops from Explorer and the desktop.
//!
//! DragAcceptFiles/WM_DROPFILES alone does not reliably receive modern Shell OLE drags.
//! This is an STA-only drop target owned by the dock UI thread. The COM callback never
//! borrows DockState (OLE can pump nested messages); it posts a bounded file snapshot
//! back to the normal dock window procedure instead.
// The `windows` `#[implement]` expansion emits `inline(always)` and reference-to-pointer
// casts in generated code; item-level `#[allow]` attributes are not propagated into it.
#![allow(clippy::inline_always, clippy::ref_as_ptr)]

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};

use windows::Win32::Foundation::{HWND, POINTL};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl,
    RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{Ref, implement};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub(crate) const WM_APP_EXTERNAL_FILE_DROP: u32 = WM_APP + 0x7B;
pub(crate) const WM_APP_DRAG_HOVER_DOCK: u32 = WM_APP + 0x180;
pub(crate) const WM_APP_DRAG_HOVER_PREVIEW: u32 = WM_APP + 0x181;
pub(crate) const WM_APP_DRAG_HOVER_LEAVE: u32 = WM_APP + 0x182;
const MAX_DROP_FILES: u32 = 64;
const MAX_DROP_QUEUE_PER_WINDOW: usize = 4;
const MAX_PATH_CHARS: usize = opentaskbar_core::local_widget_data::MAX_FILE_PATH_CHARS;

pub(crate) struct FileDrop {
    pub files: Vec<String>,
    pub screen_x: i32,
    pub screen_y: i32,
}

static DROPS: LazyLock<Mutex<HashMap<usize, VecDeque<FileDrop>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

thread_local! {
    static HOVER_ONLY_OWNER: Cell<usize> = const { Cell::new(0) };
}

pub(crate) fn set_hover_only(owner: usize, enabled: bool) {
    HOVER_ONLY_OWNER.with(|current| {
        if enabled {
            current.set(owner);
        } else if current.get() == owner {
            current.set(0);
        }
    });
}

fn hover_only(owner: usize) -> bool {
    HOVER_ONLY_OWNER.with(|current| current.get() == owner)
}

fn file_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

fn read_paths(data: &IDataObject) -> windows::core::Result<Vec<String>> {
    // IDataObject owns the STGMEDIUM until ReleaseStgMedium. Never call
    // DragFinish here: that is only for a WM_DROPFILES-owned HDROP.
    let mut medium = unsafe { data.GetData(&file_format()) }?;
    let mut paths = Vec::new();
    if medium.tymed == TYMED_HGLOBAL.0 as u32 {
        let hdrop = HDROP(unsafe { medium.u.hGlobal.0 });
        if !hdrop.0.is_null() {
            let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) }.min(MAX_DROP_FILES);
            for index in 0..count {
                let len = unsafe { DragQueryFileW(hdrop, index, None) } as usize;
                if len == 0 || len > MAX_PATH_CHARS {
                    continue;
                }
                let mut wide = vec![0u16; len + 1];
                let written = unsafe { DragQueryFileW(hdrop, index, Some(&mut wide)) } as usize;
                if written != 0 && written <= len {
                    paths.push(String::from_utf16_lossy(&wide[..written]));
                }
            }
        }
    }
    unsafe { ReleaseStgMedium(&raw mut medium) };
    Ok(paths)
}

fn allowed_effect(mask: DROPEFFECT) -> DROPEFFECT {
    // Advertise COPY for every accepted Shell drop. The dock itself handles
    // any requested file transfer (folder stack / Recycle Bin) explicitly.
    // Returning MOVE for a launcher or an "open file with app" drop could make
    // the drag source delete the original file after our handler returns.
    if (mask & DROPEFFECT_COPY).0 != 0 {
        DROPEFFECT_COPY
    } else {
        DROPEFFECT_NONE
    }
}

fn queue_drop(hwnd: usize, file_drop: FileDrop) -> bool {
    let Ok(mut pending) = DROPS.lock() else {
        return false;
    };
    let queue = pending.entry(hwnd).or_default();
    if queue.len() >= MAX_DROP_QUEUE_PER_WINDOW {
        queue.pop_front();
    }
    queue.push_back(file_drop);
    // SAFETY: the COM drop callback executes on the dock's STA UI thread.
    // The posted handler is the sole consumer of the bounded pending queue.
    let posted = unsafe {
        PostMessageW(
            hwnd as windows_sys::Win32::Foundation::HWND,
            WM_APP_EXTERNAL_FILE_DROP,
            0,
            0,
        )
    } != 0;
    if !posted {
        // Drop only this undeliverable drop; older queued entries may already
        // have a posted message in flight.
        queue.pop_back();
        if queue.is_empty() {
            pending.remove(&hwnd);
        }
    }
    posted
}

pub(crate) fn take_pending(hwnd: usize) -> Vec<FileDrop> {
    DROPS
        .lock()
        .ok()
        .and_then(|mut map| map.remove(&hwnd))
        .map(|items| items.into_iter().collect())
        .unwrap_or_default()
}

#[implement(IDropTarget)]
struct DockDropTarget {
    hwnd: usize,
    owner: usize,
    preview: bool,
    last_point: Cell<Option<(i32, i32)>>,
    accepts_files: Cell<bool>,
}

impl DockDropTarget {
    fn hover(&self, pt: &POINTL) {
        let point = (pt.x, pt.y);
        if self.last_point.replace(Some(point)) != Some(point) {
            unsafe {
                PostMessageW(
                    self.owner as _,
                    if self.preview {
                        WM_APP_DRAG_HOVER_PREVIEW
                    } else {
                        WM_APP_DRAG_HOVER_DOCK
                    },
                    pt.x as usize,
                    pt.y as isize,
                );
            }
        }
    }

    fn leave(&self) {
        self.last_point.set(None);
        unsafe {
            PostMessageW(self.owner as _, WM_APP_DRAG_HOVER_LEAVE, 0, 0);
        }
    }
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for DockDropTarget_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        // Querying the format avoids copying path data on every drag enter.
        // The actual bounded payload is read only when the user drops.
        self.hover(pt);
        self.accepts_files.set(
            !self.preview
                && data
                    .as_ref()
                    .is_some_and(|data| unsafe { data.QueryGetData(&file_format()) }.is_ok()),
        );
        if !effect.is_null() {
            unsafe {
                *effect = if self.accepts_files.get() {
                    allowed_effect(*effect)
                } else {
                    DROPEFFECT_NONE
                };
            }
        }
        Ok(())
    }

    fn DragOver(
        &self,
        _keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        self.hover(pt);
        if !effect.is_null() {
            unsafe {
                *effect = if self.accepts_files.get() {
                    allowed_effect(*effect)
                } else {
                    DROPEFFECT_NONE
                };
            }
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.leave();
        self.accepts_files.set(false);
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        self.leave();
        if self.preview || !self.accepts_files.replace(false) {
            if !effect.is_null() {
                unsafe {
                    *effect = DROPEFFECT_NONE;
                }
            }
            return Ok(());
        }
        let mut paths = data
            .as_ref()
            .and_then(|data| read_paths(data).ok())
            .unwrap_or_default();
        if hover_only(self.owner) {
            // Preserve launcher pinning while leaving documents for the target app.
            paths.retain(|path| super::messages::hooks::is_pinnable_launcher(path));
        }
        let chosen = if effect.is_null() {
            DROPEFFECT_NONE
        } else {
            unsafe { allowed_effect(*effect) }
        };
        let accepted = !paths.is_empty()
            && chosen != DROPEFFECT_NONE
            && queue_drop(
                self.hwnd,
                FileDrop {
                    files: paths,
                    screen_x: pt.x,
                    screen_y: pt.y,
                },
            );
        if !effect.is_null() {
            unsafe { *effect = if accepted { chosen } else { DROPEFFECT_NONE } };
        }
        self.accepts_files.set(false);
        Ok(())
    }
}

/// Register while the dock STA is alive; retain DragAcceptFiles as a fallback
/// if OLE registration fails. COM holds its own reference until revocation.
pub(crate) fn register(hwnd: usize) -> bool {
    register_target(hwnd, hwnd, false)
}

pub(crate) fn register_preview(hwnd: usize, owner: usize) -> bool {
    register_target(hwnd, owner, true)
}

fn register_target(hwnd: usize, owner: usize, preview: bool) -> bool {
    let target: IDropTarget = DockDropTarget {
        hwnd,
        owner,
        preview,
        last_point: Cell::new(None),
        accepts_files: Cell::new(false),
    }
    .into();
    // SAFETY: the dock thread initializes COM as STA and pumps messages.
    let result = unsafe { RegisterDragDrop(HWND(hwnd as *mut _), &target) };
    if let Err(err) = result {
        opentaskbar_core::log::warn(format!("OLE dock drop registration failed: {err}"));
        return false;
    }
    true
}

/// Revoke before destroying the HWND, and discard any undelivered file drops.
pub(crate) fn unregister(hwnd: usize) {
    set_hover_only(hwnd, false);
    let _ = unsafe { RevokeDragDrop(HWND(hwnd as *mut _)) };
    if let Ok(mut drops) = DROPS.lock() {
        drops.remove(&hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::{allowed_effect, register, register_preview, unregister};
    use windows::Win32::System::Ole::{
        DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE,
    };

    #[test]
    fn drop_effect_never_advertises_a_destructive_move() {
        assert_eq!(allowed_effect(DROPEFFECT_COPY), DROPEFFECT_COPY);
        assert_eq!(
            allowed_effect(DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0)),
            DROPEFFECT_COPY
        );
        assert_eq!(allowed_effect(DROPEFFECT_MOVE), DROPEFFECT_NONE);
        assert_eq!(allowed_effect(DROPEFFECT_LINK), DROPEFFECT_NONE);
        assert_eq!(allowed_effect(DROPEFFECT_NONE), DROPEFFECT_NONE);
    }

    #[test]
    fn ole_target_can_be_revoked_and_registered_as_preview() {
        use std::ptr::null_mut;
        use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_POPUP,
        };

        // A hidden, test-owned window keeps this check independent of the running dock.
        assert!(unsafe { OleInitialize(None) }.is_ok());
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                opentaskbar_core::wide("STATIC").as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                null_mut(),
                std::ptr::null(),
            )
        };
        let (dock, preview) = if hwnd.is_null() {
            (false, false)
        } else {
            let dock = register(hwnd as usize);
            if dock {
                unregister(hwnd as usize);
            }
            let preview = register_preview(hwnd as usize, hwnd as usize);
            if preview {
                unregister(hwnd as usize);
            }
            unsafe {
                DestroyWindow(hwnd);
            }
            (dock, preview)
        };
        unsafe {
            OleUninitialize();
        }
        assert!(
            dock && preview,
            "OLE registration failed for the test window"
        );
    }
}
