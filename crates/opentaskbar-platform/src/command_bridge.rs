//! External command IPC bridge (`WM_COPYDATA`) and CLI stdout writer.
//!
//! Delivers validated `ExternalCommand` payloads from a secondary `OpenTaskBar.exe`
//! invocation (`opentaskbar://...` or `--command <cmd>`) to the running dock receiver
//! window with a bounded 1500 ms `SendMessageTimeoutW` timeout and unique `dwData` magic.

use std::ffi::c_void;
use std::io::Write as _;

use opentaskbar_core::external_command::{
    COPYDATA_MAGIC, DOCK_COMMAND_WINDOW_CLASS, ExternalCommand, MAX_COMMAND_BYTES,
    parse_external_command,
};
use opentaskbar_core::wide;
use windows_sys::Win32::Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, SMTO_ABORTIFHUNG, SMTO_NORMAL, SendMessageTimeoutW, WM_COPYDATA,
};

/// Timeout for delivering a forwarded command to the running dock window.
const SEND_TIMEOUT_MS: u32 = 1500;
const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
const STD_OUTPUT_HANDLE: u32 = 0xFFFF_FFF5; // (DWORD)-11

#[link(name = "kernel32")]
unsafe extern "system" {
    fn AttachConsole(dw_process_id: u32) -> i32;
    fn GetStdHandle(n_std_handle: u32) -> HANDLE;
}

/// Win32 `COPYDATASTRUCT` layout matching the Windows SDK ABI.
#[repr(C)]
pub(crate) struct CopyDataStruct {
    pub(crate) tag: usize,
    pub(crate) size: u32,
    pub(crate) payload: *const c_void,
}

fn send_copydata_to_hwnd(hwnd: HWND, cds: &CopyDataStruct) -> bool {
    let mut result: usize = 0;
    // SAFETY: `cds` and its payload remain alive for the entire synchronous `SendMessageTimeoutW`
    // call; `SMTO_ABORTIFHUNG` + 1500 ms prevents hanging on an unresponsive window.
    let sent = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            0,
            std::ptr::addr_of!(*cds) as LPARAM,
            SMTO_ABORTIFHUNG | SMTO_NORMAL,
            SEND_TIMEOUT_MS,
            &raw mut result,
        )
    };
    sent != 0 && result != 0
}

/// Returns `true` when `command` should be delivered to every monitor's dock window so
/// multi-monitor visibility stays synchronized.
#[must_use]
const fn is_all_docks_command(command: &ExternalCommand) -> bool {
    matches!(
        command,
        ExternalCommand::ShowDock | ExternalCommand::HideDock | ExternalCommand::ToggleDock
    )
}

/// Delivers a validated [`ExternalCommand`] to the running OpenTaskBar dock window(s) via
/// `WM_COPYDATA` with a 1500 ms timeout. Returns `true` when at least one running dock accepted it.
#[must_use]
pub fn send_command_to_running_dock(command: &ExternalCommand) -> bool {
    let payload = command.to_wire_payload();
    let bytes = payload.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_COMMAND_BYTES {
        return false;
    }
    let cds = CopyDataStruct {
        tag: COPYDATA_MAGIC,
        size: bytes.len() as u32,
        payload: bytes.as_ptr().cast(),
    };
    let class = wide(DOCK_COMMAND_WINDOW_CLASS);

    if is_all_docks_command(command) {
        let mut any_accepted = false;
        let mut cursor: HWND = std::ptr::null_mut();
        for _ in 0..32 {
            // SAFETY: top-level window enumeration by null-terminated UTF-16 class name.
            let next = unsafe {
                FindWindowExW(
                    std::ptr::null_mut(),
                    cursor,
                    class.as_ptr(),
                    std::ptr::null(),
                )
            };
            if next.is_null() {
                break;
            }
            if send_copydata_to_hwnd(next, &cds) {
                any_accepted = true;
            }
            cursor = next;
        }
        return any_accepted;
    }

    // Prefer the primary monitor's dock window deterministically; fall back to any dock HWND.
    let primary_title = wide("OpenTaskBar");
    // SAFETY: both `class` and `primary_title` are null-terminated UTF-16 buffers.
    let mut hwnd = unsafe { FindWindowW(class.as_ptr(), primary_title.as_ptr()) };
    if hwnd.is_null() {
        // SAFETY: `class` is null-terminated UTF-16; a null title matches any window of that class.
        hwnd = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
    }
    if hwnd.is_null() {
        return false;
    }
    send_copydata_to_hwnd(hwnd, &cds)
}

/// Validates and parses an incoming `WM_COPYDATA` `lParam` carrying an external command.
/// Returns `None` when the magic tag does not match or the payload fails strict validation.
///
/// # Safety
/// `lparam` must be either `0` or a valid pointer to a readable `CopyDataStruct` whose
/// `payload` points to at least `size` readable bytes (as guaranteed by Win32 for the
/// synchronous duration of a `WM_COPYDATA` message).
#[must_use]
pub unsafe fn parse_copydata_command(lparam: LPARAM) -> Option<ExternalCommand> {
    if lparam == 0 {
        return None;
    }
    // SAFETY: caller upholds the Win32 `WM_COPYDATA` validity contract for `lparam`.
    let cds = unsafe { &*(lparam as *const CopyDataStruct) };
    parse_copydata_struct(cds)
}

fn parse_copydata_struct(cds: &CopyDataStruct) -> Option<ExternalCommand> {
    if cds.tag != COPYDATA_MAGIC || cds.payload.is_null() {
        return None;
    }
    let len = cds.size as usize;
    if len == 0 || len > MAX_COMMAND_BYTES {
        return None;
    }
    // SAFETY: `cds.payload` holds `len` readable bytes for the duration of `WM_COPYDATA`.
    let bytes = unsafe { std::slice::from_raw_parts(cds.payload.cast::<u8>(), len) };
    let text = std::str::from_utf8(bytes).ok()?;
    parse_external_command(text).ok()
}

/// Writes CLI output (such as `--list-commands` JSON) to stdout cleanly from a
/// `windows_subsystem = "windows"` executable, attaching to the parent console when
/// stdout is not already redirected to a pipe or file.
pub fn write_cli_stdout(content: &str) {
    // SAFETY: read-only std-handle probe followed by optional best-effort console attach.
    unsafe {
        let handle = GetStdHandle(STD_OUTPUT_HANDLE);
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(content.as_bytes());
    if !content.ends_with('\n') {
        let _ = stdout.write_all(b"\n");
    }
    let _ = stdout.flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_core::external_command::SettingsSection;

    #[test]
    fn parses_valid_copydata_payload() {
        let cmd = ExternalCommand::OpenSettings {
            section: Some(SettingsSection::Widgets),
        };
        let wire = cmd.to_wire_payload();
        let cds = CopyDataStruct {
            tag: COPYDATA_MAGIC,
            size: wire.len() as u32,
            payload: wire.as_ptr().cast(),
        };
        assert_eq!(parse_copydata_struct(&cds), Some(cmd));
    }

    #[test]
    fn rejects_invalid_copydata_packets() {
        let valid = b"toggle-dock";
        // Wrong magic tag (e.g. SHELLTRAYDATA dwData == 1)
        let wrong_magic = CopyDataStruct {
            tag: 1,
            size: valid.len() as u32,
            payload: valid.as_ptr().cast(),
        };
        assert_eq!(parse_copydata_struct(&wrong_magic), None);

        // Null pointer or zero size
        let null_ptr = CopyDataStruct {
            tag: COPYDATA_MAGIC,
            size: 4,
            payload: std::ptr::null(),
        };
        assert_eq!(parse_copydata_struct(&null_ptr), None);

        let empty = CopyDataStruct {
            tag: COPYDATA_MAGIC,
            size: 0,
            payload: valid.as_ptr().cast(),
        };
        assert_eq!(parse_copydata_struct(&empty), None);

        // Oversized payload
        let huge = vec![b'a'; MAX_COMMAND_BYTES + 1];
        let oversized = CopyDataStruct {
            tag: COPYDATA_MAGIC,
            size: huge.len() as u32,
            payload: huge.as_ptr().cast(),
        };
        assert_eq!(parse_copydata_struct(&oversized), None);

        // Invalid UTF-8
        let bad_utf8: [u8; 3] = [0xFF, 0xFE, 0xFD];
        let invalid_utf8 = CopyDataStruct {
            tag: COPYDATA_MAGIC,
            size: bad_utf8.len() as u32,
            payload: bad_utf8.as_ptr().cast(),
        };
        assert_eq!(parse_copydata_struct(&invalid_utf8), None);

        // Unknown / disallowed command
        let bad_cmd = b"rm -rf /";
        let disallowed = CopyDataStruct {
            tag: COPYDATA_MAGIC,
            size: bad_cmd.len() as u32,
            payload: bad_cmd.as_ptr().cast(),
        };
        assert_eq!(parse_copydata_struct(&disallowed), None);

        // Null lParam
        // SAFETY: `0` is explicitly accepted as a null pointer by `parse_copydata_command`.
        assert_eq!(unsafe { parse_copydata_command(0) }, None);
    }
}
