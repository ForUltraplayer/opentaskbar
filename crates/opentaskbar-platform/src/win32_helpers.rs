//! Small Win32 helpers shared by the platform modules.
#![allow(clippy::ref_as_ptr)]
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]

/// `CreateProcess` flag that suppresses the console window for child processes.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Returns `true` on Windows 11 or newer (version >= 10.0.22000), cached per process.
///
/// Uses the documented `VerifyVersionInfoW` check instead of the undocumented
/// `ntdll!RtlGetVersion`. The embedded application manifest declares the
/// Windows 10/11 supported-OS GUID, so version lying does not apply.
pub fn is_windows_11() -> bool {
    static IS_WIN11: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IS_WIN11.get_or_init(is_at_least_windows_10_build_22000)
}

fn is_at_least_windows_10_build_22000() -> bool {
    use windows_sys::Win32::System::SystemInformation::{
        OSVERSIONINFOEXW, VER_BUILDNUMBER, VER_MAJORVERSION, VER_MINORVERSION, VerSetConditionMask,
        VerifyVersionInfoW,
    };
    /// `VER_GREATER_EQUAL` condition code for `VerSetConditionMask` (the
    /// condition constants are plain `u8` values in the SDK).
    const VER_GREATER_EQUAL: u8 = 3;
    let mut info: OSVERSIONINFOEXW = unsafe { std::mem::zeroed() };
    info.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOEXW>() as u32;
    info.dwMajorVersion = 10;
    info.dwMinorVersion = 0;
    info.dwBuildNumber = 22000;
    // SAFETY: pure bit packing of the condition mask; no pointers involved.
    let mut mask: u64 = unsafe { VerSetConditionMask(0, VER_MAJORVERSION, VER_GREATER_EQUAL) };
    // SAFETY: same pure bit packing as above.
    mask = unsafe { VerSetConditionMask(mask, VER_MINORVERSION, VER_GREATER_EQUAL) };
    // SAFETY: same pure bit packing as above.
    mask = unsafe { VerSetConditionMask(mask, VER_BUILDNUMBER, VER_GREATER_EQUAL) };
    // SAFETY: `info` is a fully initialised OSVERSIONINFOEXW that outlives the call.
    unsafe {
        VerifyVersionInfoW(
            &raw mut info,
            VER_MAJORVERSION | VER_MINORVERSION | VER_BUILDNUMBER,
            mask,
        ) != 0
    }
}

/// Null-terminated UTF-16 buffer for Win32/WinHTTP APIs.
pub use opentaskbar_core::wide;

/// SID of the calling process's user, independent of environment variables.
pub(crate) fn current_user_sid() -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    // SAFETY: every call below is paired with its documented ownership rule —
    // the token is closed once, the SID string is LocalFree'd exactly once,
    // and the token buffer outlives the SID read.
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) == 0 {
            return None;
        }
        let result = (|| {
            let mut needed = 0u32;
            let _ = GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &raw mut needed);
            if needed == 0 {
                return None;
            }
            let mut buffer = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
            if GetTokenInformation(
                token,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                needed,
                &raw mut needed,
            ) == 0
            {
                return None;
            }
            let user = &*(buffer.as_ptr().cast::<TOKEN_USER>());
            let mut sid_string: windows_sys::core::PWSTR = std::ptr::null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &raw mut sid_string) == 0 {
                return None;
            }
            let mut len = 0usize;
            while *sid_string.add(len) != 0 {
                len += 1;
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(sid_string, len));
            let _ = LocalFree(sid_string.cast());
            Some(text)
        })();
        let _ = CloseHandle(token);
        result
    }
}

/// Result of querying the current process token's elevation.
///
/// `Unknown` is a real failure state (token open or query failed), not a
/// synonym for `NotElevated`: privileged work must treat it as untrusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessElevation {
    Elevated,
    NotElevated,
    Unknown,
}

/// Returns the elevation of the current process token.
///
/// This is the single authoritative elevation check for the workspace: an
/// elevated OpenTaskbar instance is a security boundary, and user-writable
/// configuration must not be trusted with its token. The result is cached
/// because a process token's elevation cannot change during the process
/// lifetime.
pub fn process_elevation() -> ProcessElevation {
    static ELEVATION: std::sync::OnceLock<ProcessElevation> = std::sync::OnceLock::new();
    *ELEVATION.get_or_init(query_process_elevation)
}

fn query_process_elevation() -> ProcessElevation {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut token = std::ptr::null_mut();
    // SAFETY: read-only elevation query against the current process token; the
    // token is closed exactly once below.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) == 0
            || token.is_null()
        {
            return ProcessElevation::Unknown;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut returned = 0u32;
        // SAFETY: `elevation` is a correctly sized TOKEN_ELEVATION and outlives
        // the call; `returned` is a valid out-parameter.
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut elevation).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &raw mut returned,
        );
        let _ = CloseHandle(token);
        if ok == 0 {
            ProcessElevation::Unknown
        } else if elevation.TokenIsElevated != 0 {
            ProcessElevation::Elevated
        } else {
            ProcessElevation::NotElevated
        }
    }
}

/// Half-open hit test (`[left, right) x [top, bottom)`) for Win32 `RECT`s.
#[inline]
pub fn pt_in_rect(r: &windows_sys::Win32::Foundation::RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// Sets a `u32` DWM window attribute on `hwnd`, returning whether `DwmSetWindowAttribute` succeeded.
#[allow(clippy::not_unsafe_ptr_arg_deref)] // `HWND` is an opaque Win32 handle, not a Rust pointer.
pub fn set_dwm_u32(hwnd: windows_sys::Win32::Foundation::HWND, attr: i32, value: u32) -> bool {
    unsafe {
        windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
            hwnd,
            attr as u32,
            (&value as *const u32).cast(),
            size_of::<u32>() as u32,
        ) == 0
    }
}

/// Reads an `HKCU` `REG_DWORD` registry value, returning `None` when missing or not 4 bytes.
pub fn read_hkcu_dword(subkey: &str, value_name: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    };
    let path = wide(subkey);
    let name = wide(value_name);
    let mut key = std::ptr::null_mut();
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return None;
        }
        let mut value: u32 = 0;
        let mut len = size_of::<u32>() as u32;
        let status = RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut len,
        );
        RegCloseKey(key);
        (status == 0 && len == size_of::<u32>() as u32).then_some(value)
    }
}

/// 32-bit-safe `SetWindowLongPtrW`.
///
/// `windows-sys` aliases `SetWindowLongPtrW` to `SetWindowLongW` on x86, whose
/// third argument is `i32` instead of `isize`. Routing every call through this
/// helper keeps the same source compiling for both release architectures.
#[allow(clippy::not_unsafe_ptr_arg_deref)] // `HWND` is an opaque Win32 handle, not a Rust pointer.
pub fn set_window_long_ptr(
    hwnd: windows_sys::Win32::Foundation::HWND,
    index: windows_sys::Win32::UI::WindowsAndMessaging::WINDOW_LONG_PTR_INDEX,
    value: isize,
) -> isize {
    #[cfg(target_pointer_width = "64")]
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(hwnd, index, value)
    }
    #[cfg(target_pointer_width = "32")]
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SetWindowLongW(hwnd, index, value as i32)
            as isize
    }
}

/// Turns one `WM_CHAR` code unit into a character.
///
/// Characters outside the BMP (most emoji) arrive as two messages: the high surrogate is kept
/// in `pending` and joined with the low one. A half without its partner is dropped.
pub fn decode_wm_char(pending: &mut Option<u16>, code_unit: u32) -> Option<char> {
    let unit = u16::try_from(code_unit).ok()?;
    let high = pending.take();
    match unit {
        0xD800..=0xDBFF => {
            *pending = Some(unit);
            None
        }
        0xDC00..=0xDFFF => char::decode_utf16([high?, unit]).next()?.ok(),
        _ => char::from_u32(code_unit),
    }
}

/// Requests a window's standard accessibility close action. Call from a worker
/// thread, since an out-of-process UI Automation provider can take time to respond.
pub fn close_window_via_uia(hwnd: usize, pid: u32) -> bool {
    use windows::Win32::Foundation::HWND as WinHwnd;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationWindowPattern,
        UIA_WindowPatternId,
    };
    use windows::core::Interface;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

    let matches_window = || {
        let mut current_pid = 0;
        // SAFETY: the handle is queried only and current_pid is a valid out pointer.
        unsafe { GetWindowThreadProcessId(hwnd as _, &mut current_pid) };
        current_pid == pid
    };
    if hwnd == 0 || pid == 0 || pid == std::process::id() || !matches_window() {
        return false;
    }
    let Some(_apartment) = crate::com::ComApartment::mta() else {
        return false;
    };
    // SAFETY: COM is initialized on this thread and all interface references
    // remain on it, with the target HWND and PID checked before dispatch.
    unsafe {
        let Ok(automation) =
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
        else {
            return false;
        };
        let Ok(automation2) = automation.cast::<IUIAutomation2>() else {
            return false;
        };
        if automation2.SetConnectionTimeout(1_500).is_err()
            || automation2.SetTransactionTimeout(1_500).is_err()
        {
            return false;
        }
        let Ok(element) = automation.ElementFromHandle(WinHwnd(hwnd as *mut _)) else {
            return false;
        };
        if element
            .CurrentProcessId()
            .ok()
            .and_then(|id| u32::try_from(id).ok())
            != Some(pid)
        {
            return false;
        }
        let Ok(pattern) = element
            .GetCurrentPattern(UIA_WindowPatternId)
            .and_then(|pattern| pattern.cast::<IUIAutomationWindowPattern>())
        else {
            return false;
        };
        matches_window() && pattern.Close().is_ok()
    }
}

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DwmSetWindowAttribute,
};
use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows_sys::Win32::System::Threading::GetCurrentProcess;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

/// `DWMWINDOWCORNERPREFERENCE` value that disables Win11 corner rounding.
const DWMWCP_DONOTROUND: u32 = 1;
/// `DWMWA_COLOR_NONE` sentinel clearing the DWM border color.
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
use windows_sys::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN, SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST,
    SystemParametersInfoW,
};
use windows_sys::core::BOOL;

pub fn client_area_animations_enabled() -> bool {
    let mut enabled: BOOL = 1;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL to the supplied pointer.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut BOOL).cast(),
            0,
        )
    };
    enabled != 0
}

/// Full caret-blink cycle from the Windows accessibility setting, or `None` when the
/// user disabled caret blinking (`GetCaretBlinkTime` returns 0 / INFINITE).
pub fn caret_blink_period() -> Option<std::time::Duration> {
    // SAFETY: GetCaretBlinkTime has no arguments and only reads the current user profile.
    let half_period_ms =
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetCaretBlinkTime() };
    if half_period_ms == 0 || half_period_ms == u32::MAX {
        None
    } else {
        Some(std::time::Duration::from_millis(
            u64::from(half_period_ms) * 2,
        ))
    }
}

/// Whether the system Forced Colors (High Contrast) mode is active. Atmospheric chip
/// styling, island skies and flyout washes step aside for the system palette while it
/// is on. `SystemParametersInfoW` is a cheap in-process read, so no caching is needed.
pub fn forced_colors_enabled() -> bool {
    use windows_sys::Win32::UI::Accessibility::HIGHCONTRASTW;
    let mut hc: HIGHCONTRASTW = unsafe { std::mem::zeroed() };
    hc.cbSize = std::mem::size_of::<HIGHCONTRASTW>() as u32;
    // SAFETY: SPI_GETHIGHCONTRAST writes the supplied HIGHCONTRASTW struct.
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            (&mut hc as *mut HIGHCONTRASTW).cast(),
            0,
        )
    };
    hc.dwFlags & 0x0000_0001 != 0
}

/// Whether this session is shown over Remote Desktop.
pub fn is_remote_session() -> bool {
    // SAFETY: SM_REMOTESESSION is a read-only system metric with no pointer arguments.
    unsafe { GetSystemMetrics(windows_sys::Win32::UI::WindowsAndMessaging::SM_REMOTESESSION) != 0 }
}

/// Opaque text/background pair selected by the current Windows contrast theme.
/// RGB color tuple `(r, g, b)` (same representation as `opentaskbar_design::Rgb`).
pub type Rgb = (u8, u8, u8);

pub fn forced_window_colors() -> Option<(Rgb, Rgb)> {
    use windows_sys::Win32::Graphics::Gdi::{COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor};
    if !forced_colors_enabled() {
        return None;
    }
    let rgb = |index| {
        // SAFETY: both callers supply valid system color indices, with no pointer arguments.
        let [r, g, b, _] = unsafe { GetSysColor(index) }.to_le_bytes();
        (r, g, b)
    };
    Some((rgb(COLOR_WINDOWTEXT), rgb(COLOR_WINDOW)))
}

pub fn extract_dropped_files(hdrop_val: usize) -> Vec<String> {
    extract_dropped_files_bounded(hdrop_val, usize::MAX)
}

/// Extracts at most `max_files` paths from a `WM_DROPFILES` handle and releases it.
pub fn extract_dropped_files_bounded(hdrop_val: usize, max_files: usize) -> Vec<String> {
    let hdrop = hdrop_val as HDROP;
    if hdrop.is_null() {
        return Vec::new();
    }
    let mut out = Vec::new();
    // SAFETY: querying dropped file count and paths before calling `DragFinish`.
    unsafe {
        let count = DragQueryFileW(hdrop, u32::MAX, std::ptr::null_mut(), 0);
        let count_limit = max_files.min(u32::MAX as usize) as u32;
        for i in 0..count.min(count_limit) {
            let len = DragQueryFileW(hdrop, i, std::ptr::null_mut(), 0);
            if len > 0 && len as usize <= opentaskbar_core::local_widget_data::MAX_FILE_PATH_CHARS {
                let mut buf = vec![0u16; (len + 1) as usize];
                let copied = DragQueryFileW(hdrop, i, buf.as_mut_ptr(), buf.len() as u32);
                if copied > 0 {
                    out.push(String::from_utf16_lossy(&buf[..copied as usize]));
                }
            }
        }
        DragFinish(hdrop);
    }
    out
}

pub fn dpi_scale(hwnd: usize) -> f32 {
    if hwnd == 0 {
        return 1.0;
    }
    // SAFETY: querying DPI for our own live window.
    let dpi = unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd as HWND) };
    if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
}

pub fn primary_screen_px() -> (i32, i32) {
    // SAFETY: querying primary monitor physical dimensions.
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

pub fn is_shift_down() -> bool {
    unsafe { (GetKeyState(i32::from(VK_SHIFT)) as u16 & 0x8000) != 0 }
}

pub fn is_ctrl_down() -> bool {
    unsafe { (GetKeyState(i32::from(VK_CONTROL)) as u16 & 0x8000) != 0 }
}

pub fn configure_native_dock_hwnd(hwnd_val: usize) {
    if hwnd_val == 0 {
        return;
    }
    let hwnd = hwnd_val as HWND;
    // SAFETY: `hwnd` is a live top-level window owned by the current thread.
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as usize;
        let next = (ex & !(WS_EX_APPWINDOW as usize)) | (WS_EX_TOOLWINDOW | WS_EX_TOPMOST) as usize;
        set_window_long_ptr(hwnd, GWL_EXSTYLE, next as isize);

        // Enable Windows 11 HostBackdropBrush sampling on transparent WS_EX_NOREDIRECTIONBITMAP
        // dock/island windows without setting DWMWA_SYSTEMBACKDROP_TYPE (which causes a giant
        // rectangular gray backdrop) and without DWMNCRP_DISABLED (which blocks HostBackdropBrush).
        const DWMWA_USE_HOSTBACKDROPBRUSH: u32 = 17;
        let use_host_backdrop: u32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_HOSTBACKDROPBRUSH,
            (&use_host_backdrop as *const u32).cast(),
            size_of::<u32>() as u32,
        );
        let margins = windows_sys::Win32::UI::Controls::MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = windows_sys::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea(hwnd, &margins);

        let corner = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&corner as *const u32).cast(),
            size_of::<u32>() as u32,
        );

        let border_none = DWMWA_COLOR_NONE;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            (&border_none as *const u32).cast(),
            size_of::<u32>() as u32,
        );

        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

pub fn reposition_dock_window(hwnd: usize, x: i32, y: i32, w: i32, h: i32) {
    if hwnd == 0 || w <= 0 || h <= 0 {
        return;
    }
    // SAFETY: moving/resizing our own dock window without changing Z-order or stealing focus.
    unsafe {
        SetWindowPos(
            hwnd as HWND,
            std::ptr::null_mut(),
            x,
            y,
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

pub fn trim_working_set() {
    // SAFETY: pseudo handle for current process.
    unsafe {
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
    }
}

#[cfg(test)]
#[path = "../tests/unit/win32_helpers_tests.rs"]
mod tests;
