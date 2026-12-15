//! Native multi-file picker backed by the modern `IFileOpenDialog` COM API.
//!
//! It keeps dark mode, Acrylic and per-monitor DPI of the rest of the app, unlike
//! the legacy common-dialog controls. Must run on the owning UI thread (or a
//! thread it marshals to), like any blocking modal file dialog.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST,
    FileOpenDialog, IFileDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
};
use windows::core::{Interface, PWSTR};

use crate::com::ComApartment;

/// Shows the native multi-select file picker owned by `owner_hwnd`.
///
/// Selects one or more existing filesystem files. Returns the absolute paths of
/// the chosen files, or an empty `Vec` when the user cancels or the dialog
/// cannot be created.
#[must_use]
pub fn pick_files(owner_hwnd: usize) -> Vec<String> {
    let Some(_com) = ComApartment::sta() else {
        return Vec::new();
    };
    // SAFETY: the class GUID is a static constant; COM returns a live interface
    // guarded by `_com` for the duration of this call.
    let dialog: IFileOpenDialog =
        match unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) } {
            Ok(dialog) => dialog,
            Err(_) => return Vec::new(),
        };
    // `GetOptions`/`SetOptions`/`Show` live on the `IFileDialog` base interface;
    // `GetResults` is on `IFileOpenDialog`. Keep both views of the same object.
    let Ok(base) = dialog.cast::<IFileDialog>() else {
        return Vec::new();
    };
    let options = match unsafe { base.GetOptions() } {
        Ok(options) => options,
        Err(_) => return Vec::new(),
    };
    let options = options
        | FOS_ALLOWMULTISELECT
        | FOS_FILEMUSTEXIST
        | FOS_PATHMUSTEXIST
        | FOS_FORCEFILESYSTEM;
    if unsafe { base.SetOptions(options) }.is_err() {
        return Vec::new();
    }
    let owner = HWND(owner_hwnd as *mut core::ffi::c_void);
    // A cancel returns an error; treat it as an empty selection.
    if unsafe { base.Show(Some(owner)) }.is_err() {
        return Vec::new();
    }
    let results = match unsafe { dialog.GetResults() } {
        Ok(results) => results,
        Err(_) => return Vec::new(),
    };
    let count = unsafe { results.GetCount() }.unwrap_or(0);
    let mut paths = Vec::with_capacity(count as usize);
    for index in 0..count {
        let Ok(item) = (unsafe { results.GetItemAt(index) }) else {
            continue;
        };
        let Ok(path) = (unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }) else {
            continue;
        };
        if let Some(text) = pwstr_to_string(path) {
            paths.push(text);
        }
        // SAFETY: `path` was allocated by the shell for this item; free it exactly once.
        unsafe { CoTaskMemFree(Some(path.0.cast())) };
    }
    paths
}

/// Copies a COM-allocated `PWSTR` into a `String`; the caller frees the original.
fn pwstr_to_string(path: PWSTR) -> Option<String> {
    // SAFETY: `path` is a valid, null-terminated UTF-16 string owned by the caller.
    let text = unsafe { path.to_string() }.ok()?;
    (!text.is_empty()).then_some(text)
}
