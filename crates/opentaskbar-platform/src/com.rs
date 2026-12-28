//! Shared COM apartment guard for the platform modules that call shell/WinRT
//! objects from worker threads.
//!
//! `CoInitializeEx` returns `RPC_E_CHANGED_MODE` when the thread is already in
//! an apartment of a different kind. That is not a failure: the thread can
//! still use COM, but it must **not** call `CoUninitialize` because it does not
//! own that initialization. The guard records exactly that, so every caller
//! balances its own initialization without disturbing a caller's apartment.

use std::marker::PhantomData;
use std::ptr::null;

use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize,
};

const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;

/// Owns a successful COM initialization until dropped. A thread already in an
/// apartment yields a guard with `owns() == false`; dropping it is a no-op.
#[must_use = "dropping the guard immediately would end the apartment"]
#[derive(Debug)]
pub struct ComApartment {
    owns: bool,
    /// Keeps `CoUninitialize` on the exact thread that called `CoInitializeEx`.
    _not_send: PhantomData<*mut ()>,
}

impl ComApartment {
    /// Initializes a single-threaded apartment (needed by `IShellLinkW`,
    /// `ICustomDestinationList` and most shell objects).
    pub fn sta() -> Option<Self> {
        Self::new(COINIT_APARTMENTTHREADED as u32)
    }

    /// Initializes a multi-threaded apartment.
    pub fn mta() -> Option<Self> {
        Self::new(COINIT_MULTITHREADED as u32)
    }

    fn new(mode: u32) -> Option<Self> {
        // SAFETY: no out-pointers; COM apartment state is per-thread and the
        // matching `CoUninitialize` happens in `Drop` only when we own it.
        let hr = unsafe { CoInitializeEx(null(), mode) };
        if hr < 0 && hr != RPC_E_CHANGED_MODE {
            return None;
        }
        Some(Self {
            owns: hr >= 0,
            _not_send: PhantomData,
        })
    }

    /// Whether this guard performed (and will balance) the initialization.
    pub fn owns(&self) -> bool {
        self.owns
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.owns {
            // SAFETY: balances the successful `CoInitializeEx` in `new`.
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/com_tests.rs"]
mod tests;
