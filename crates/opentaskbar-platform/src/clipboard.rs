//! Common Win32 clipboard text writer shared by every channel.
//!
//! Replaces the former per-call-site `powershell.exe Set-Clipboard` child
//! processes: one documented in-process implementation with bounded open
//! retries, correct `GlobalAlloc` ownership transfer, and no console window.

use windows_sys::Win32::Foundation::{GlobalFree, HANDLE};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};

/// `CF_UNICODETEXT` clipboard format.
const CF_UNICODETEXT: u32 = 13;
/// Bounded `OpenClipboard` retries: another process may hold the clipboard
/// briefly (for example a viewer rendering the previous contents).
/// Kept short on purpose: most callers run on the dock UI thread, so the
/// worst-case wait (~90 ms) stays imperceptible instead of the former
/// ~3 s child-process spawn of the PowerShell fallback.
const OPEN_ATTEMPTS: u32 = 6;
const OPEN_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(15);

/// Copies `text` to the clipboard as `CF_UNICODETEXT`.
///
/// Returns `true` when the system accepted ownership of the payload.
/// On failure every allocation made here is freed locally.
///
/// Callers on a UI thread should prefer [`set_text_async`] when the caller
/// cannot tolerate the bounded retry wait.
#[must_use]
pub fn set_text(text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    for attempt in 0..OPEN_ATTEMPTS {
        // SAFETY: null owner window is valid for a process without a
        // designated clipboard owner window.
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return set_text_locked(&wide, byte_len);
        }
        if attempt + 1 < OPEN_ATTEMPTS {
            std::thread::sleep(OPEN_RETRY_DELAY);
        }
    }
    false
}

/// Spawns `text` onto the clipboard from a short-lived worker thread so the
/// caller's thread never sleeps in the bounded open-retry loop. Returns
/// immediately; failures are silent (best-effort copy actions).
pub fn set_text_async(text: &str) {
    let owned = text.to_owned();
    let _ = std::thread::Builder::new()
        .name("opentaskbar-clipboard".to_owned())
        .spawn(move || {
            let _ = set_text(&owned);
        });
}

/// Clipboard body; the clipboard is already open on entry and is closed
/// exactly once before returning, on every path.
fn set_text_locked(wide: &[u16], byte_len: usize) -> bool {
    // SAFETY: clipboard open; the function closes it on every exit path below.
    unsafe {
        // Allocate and fill first: only empty the clipboard once the new
        // payload is ready to hand over, so an allocation failure leaves
        // the previous clipboard contents intact.
        // SAFETY: GMEM_MOVEABLE block sized for the NUL-terminated payload.
        let hmem: HANDLE = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        let copied = if hmem.is_null() {
            false
        } else {
            // SAFETY: allocation still ours; ownership never transferred.
            let dst = GlobalLock(hmem).cast::<u16>();
            if dst.is_null() {
                // SAFETY: allocation still ours; ownership never transferred.
                GlobalFree(hmem);
                false
            } else {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
                // SAFETY: matching unlock for the successful lock above.
                GlobalUnlock(hmem);
                if EmptyClipboard() == 0 {
                    // SAFETY: failed transfer; freeing our own block is valid.
                    GlobalFree(hmem);
                    false
                } else if SetClipboardData(CF_UNICODETEXT, hmem).is_null() {
                    // Ownership stayed with us on failure.
                    // SAFETY: failed transfer; freeing our own block is valid.
                    GlobalFree(hmem);
                    false
                } else {
                    // The system now owns `hmem`; it must not be freed.
                    true
                }
            }
        };
        // SAFETY: clipboard was opened by the caller and is closed exactly once.
        CloseClipboard();
        copied
    }
}
