//! App overlay badges (`ITaskbarList3::SetOverlayIcon`, e.g. Discord's unread count).
//!
//! `ITaskbarList` delivers its calls as `WM_USER + n` messages to the window named by the
//! `TaskbandHWND` property of `Shell_TrayWnd`, normally Explorer's `MSTaskSwWClass` band.
//! While the dock runs, the tap points that property at its own hidden window, records the
//! overlay icons and forwards every call unchanged and synchronously to Explorer's band. The
//! senders keep their icon and shared-memory handles alive for the duration of the call and
//! Explorer resolves those through the sender's process, so Explorer still sees every overlay,
//! progress value and thumbnail button and is complete again when its taskbar comes back.
//!
//! Dropping the tap points the property back at Explorer's band; after a crash the native
//! watchdog (`tools/watchdog/watchdog.c`) does the same. A new Explorer instance announces
//! itself with `TaskbarCreated`, after which the tap installs itself on the new tray.
//!
//! The tap window runs on its own thread, so neither a slow Explorer nor an app's call can
//! stall the dock UI; the dock reads the recorded overlays through a shared store.
//!
//! In Microsoft Store builds (`--features store`), the undocumented `SetPropW(Shell_TrayWnd,
//! "TaskbandHWND", ...)` redirection is compiled out and replaced with a clean no-op handle.
//!
//! While OpenTaskbar runs elevated (or its elevation cannot be confirmed), the tap is not
//! installed at all: `TaskbandHWND` stays on Explorer's band, so a medium-integrity sender can
//! never make the elevated dock relay pointer-shaped operands into Explorer. When the tap does
//! run, only the observed `ITaskbarList` message range (`WM_USER + 50..=87`) is forwarded, and
//! `SetOverlayIcon` additionally requires a live target window in `wParam`.
//!
//! Limitation: an app that created its `ITaskbarList` object before the tap installed keeps
//! sending to the band address it captured at creation time, so the tap never sees those
//! calls. The overlay appears once the app re-creates the object (typically after the app or
//! Explorer restarts). Existing objects cannot be redirected without injecting into the app.

use crate::icon_cache::RawIcon;

/// One app window's current overlay icon. `id` grows with every update, so it identifies
/// the image for surface caching and orders overlays by recency.
#[derive(Clone)]
pub struct OverlayIcon {
    pub id: u64,
    pub icon: RawIcon,
}

#[cfg(feature = "store")]
mod imp {
    use super::OverlayIcon;

    /// No-op handle in Store builds: undocumented `Shell_TrayWnd` `TaskbandHWND` property
    /// redirection is compiled out for Microsoft Store compliance.
    pub struct OverlayIconTap;

    /// Store builds have no overlay observer to stop.
    pub fn request_stop() {}

    impl OverlayIconTap {
        /// Returns a clean no-op handle without installing a `Shell_TrayWnd` property tap.
        pub fn start(_notify: fn()) -> Result<Self, String> {
            opentaskbar_core::log::info("App overlay icon tap disabled in Store build.");
            Ok(Self)
        }
    }

    /// Always returns `None` in Store builds because `TaskbandHWND` tapping is omitted.
    pub fn overlay_for_windows(_hwnds: impl IntoIterator<Item = usize>) -> Option<OverlayIcon> {
        None
    }

    /// Clean no-op in Store builds.
    pub fn forget_window(_hwnd: usize) {}
}

#[cfg(not(feature = "store"))]
mod imp {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::mem::size_of;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};
    use std::thread::JoinHandle;

    use opentaskbar_core::wide;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    #[cfg(test)]
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_APP;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow,
        DispatchMessageW, EnumChildWindows, GetClassNameW, GetMessageW, GetPropW,
        GetWindowThreadProcessId, IsChild, IsWindow, KillTimer, MSG, MSGFLT_ALLOW, PostMessageW,
        PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SMTO_ABORTIFHUNG,
        SendMessageTimeoutW, SetPropW, SetTimer, WM_CLOSE, WM_DESTROY, WM_NULL, WM_TIMER, WM_USER,
        WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    use super::OverlayIcon;
    use crate::icon_cache::{RawIcon, hicon_to_bgra};
    use crate::win32_helpers::{ProcessElevation, process_elevation};

    const TASKBAND_PROP: &str = "TaskbandHWND";
    const TASKBAND_CLASS: &str = "MSTaskSwWClass";
    const TAP_CLASS: &str = "OpenTaskbarOverlayIconTap";
    const REINSTALL_TIMER: usize = 1;
    const REINSTALL_ATTEMPTS: u8 = 10;
    /// `ITaskbarList3::SetOverlayIcon`: `wParam` = app window, `lParam` = `HICON` (0 clears).
    pub(super) const MSG_SET_OVERLAY_ICON: u32 = WM_USER + 79;
    #[cfg(test)]
    pub(super) const TEST_WM_USER: u32 = WM_USER;
    #[cfg(test)]
    pub(super) const TEST_WM_APP: u32 = WM_APP;
    /// `ITaskbarList` messages actually observed from Explorer interactions span
    /// `WM_USER + 50..=87`. Nothing outside that observed set is forwarded.
    const TASKBAR_LIST_MESSAGES: std::ops::RangeInclusive<u32> = WM_USER + 50..=WM_USER + 87;
    /// Bounds how long a forwarded call may wait on Explorer's band.
    const FORWARD_TIMEOUT_MS: u32 = 500;

    /// Overlay icons by app window. Bounded by the live windows that set one: entries leave
    /// when the app clears its overlay or its window is destroyed.
    #[derive(Default)]
    pub(super) struct OverlayStore {
        icons: HashMap<usize, OverlayIcon>,
        last_id: u64,
    }

    impl OverlayStore {
        /// Sets (`Some`) or clears (`None`) the overlay of `hwnd`; true when anything changed.
        pub(super) fn set(&mut self, hwnd: usize, icon: Option<RawIcon>) -> bool {
            match icon {
                Some(icon) => {
                    self.last_id += 1;
                    self.icons.insert(
                        hwnd,
                        OverlayIcon {
                            id: self.last_id,
                            icon,
                        },
                    );
                    true
                }
                None => self.icons.remove(&hwnd).is_some(),
            }
        }

        /// Drops overlays of windows `is_live` rejects; true when anything was removed.
        pub(super) fn retain_live(&mut self, mut is_live: impl FnMut(usize) -> bool) -> bool {
            let before = self.icons.len();
            self.icons.retain(|&hwnd, _| is_live(hwnd));
            self.icons.len() != before
        }

        /// The most recently set overlay among `hwnds` (one dock icon may group several windows).
        pub(super) fn latest_for(
            &self,
            hwnds: impl IntoIterator<Item = usize>,
        ) -> Option<&OverlayIcon> {
            hwnds
                .into_iter()
                .filter_map(|hwnd| self.icons.get(&hwnd))
                .max_by_key(|overlay| overlay.id)
        }
    }

    /// The overlay change a forwarded `ITaskbarList` message carries, if any:
    /// `(app window, icon handle)` with a zero handle meaning "clear".
    pub(super) fn overlay_change(
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<(usize, isize)> {
        (msg == MSG_SET_OVERLAY_ICON && wparam != 0).then_some((wparam, lparam))
    }

    /// `ITaskbarList` uses the private `WM_USER` range of Explorer's band class.
    /// Kept inclusive of `WM_USER` itself for the long-standing range contract;
    /// only [`is_forwardable_taskbar_message`] decides what is relayed.
    pub(super) fn is_taskbar_list_message(msg: u32) -> bool {
        (WM_USER..=*TASKBAR_LIST_MESSAGES.end()).contains(&msg)
    }

    /// Only the observed `ITaskbarList` call range is forwarded to Explorer.
    fn is_forwardable_taskbar_message(msg: u32) -> bool {
        TASKBAR_LIST_MESSAGES.contains(&msg)
    }

    /// `SetOverlayIcon` carries a live app window in `wParam`; reject a spoofed
    /// or stale target instead of relaying pointer-shaped operands.
    fn overlay_target_is_window(wparam: WPARAM) -> bool {
        // SAFETY: `IsWindow` only validates a handle value.
        wparam != 0 && unsafe { IsWindow(wparam as HWND) } != 0
    }

    /// The tray the tap is installed on and Explorer's band it forwards to.
    #[derive(Clone, Copy)]
    struct Installation {
        tray: opentaskbar_shell::native_tray::TaskbarLease,
        band: HWND,
    }

    /// Tap-thread state.
    struct TapState {
        tap: HWND,
        taskbar_created_msg: u32,
        installation: Option<Installation>,
        reinstall_attempts: u8,
    }

    thread_local! {
        static TAP: RefCell<Option<TapState>> = const { RefCell::new(None) };
    }

    /// Overlays shared between the tap thread (writer) and the dock UI thread (reader).
    #[derive(Default)]
    struct Shared {
        store: OverlayStore,
        /// Asks the dock to repaint; `None` while no tap runs.
        notify: Option<fn()>,
        lifecycle: Weak<TapLifecycle>,
    }

    static SHARED: LazyLock<Mutex<Shared>> = LazyLock::new(Mutex::default);

    fn shared() -> std::sync::MutexGuard<'static, Shared> {
        SHARED.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Window handle and stop flag shared with the tap thread after `start`
    /// returned, so the handshake never blocks the dock's pre-loop.
    #[derive(Default)]
    pub(super) struct TapLifecycle {
        hwnd: AtomicUsize,
        stop: AtomicBool,
    }

    impl TapLifecycle {
        pub(super) fn publish(&self, hwnd: usize) -> bool {
            self.hwnd.store(hwnd, Ordering::SeqCst);
            !self.stop.load(Ordering::SeqCst)
        }

        pub(super) fn stop_target(&self) -> usize {
            // Either the worker sees the request at publication, or we see
            // its window. A later drop must never post to a retired handle.
            if self.stop.swap(true, Ordering::SeqCst) {
                return 0;
            }
            self.hwnd.load(Ordering::SeqCst)
        }

        fn request_stop(&self) {
            let hwnd = self.stop_target();
            if hwnd != 0 {
                // SAFETY: wake the tap's message loop. A full queue also
                // wakes the worker, which checks the flag before waiting.
                unsafe { PostMessageW(hwnd as HWND, WM_NULL, 0, 0) };
            }
        }
    }

    /// Return overlay handling to Explorer without joining on the dock thread.
    pub fn request_stop() {
        let lifecycle = shared().lifecycle.upgrade();
        if let Some(lifecycle) = lifecycle {
            lifecycle.request_stop();
        }
    }

    /// Owns the tap thread; dropping it hands `TaskbandHWND` back to Explorer.
    pub struct OverlayIconTap {
        lifecycle: Arc<TapLifecycle>,
        thread: Option<JoinHandle<()>>,
    }

    impl OverlayIconTap {
        /// Starts the tap thread without waiting for its window. `notify` runs
        /// on that thread whenever an overlay appears, changes or disappears;
        /// it must only post a repaint request to the dock. A startup failure
        /// is logged by the thread instead of delaying the dock's pre-loop.
        pub fn start(notify: fn()) -> Result<Self, String> {
            // The tap relays arbitrary pointer-shaped operands from any sender
            // into Explorer. An elevated dock must never be that relay: leave
            // `TaskbandHWND` pointing at Explorer and do nothing. `Unknown`
            // elevation is treated the same as elevated.
            if process_elevation() != ProcessElevation::NotElevated {
                opentaskbar_core::log::warn(
                    "Overlay icon tap disabled while OpenTaskbar runs elevated \
                     (or elevation is unknown); ITaskbarList messages stay with Explorer.",
                );
                return Ok(Self {
                    lifecycle: Arc::default(),
                    thread: None,
                });
            }
            let lifecycle = Arc::new(TapLifecycle::default());
            {
                let mut shared = shared();
                shared.notify = Some(notify);
                shared.lifecycle = Arc::downgrade(&lifecycle);
            }
            let tap_lifecycle = Arc::clone(&lifecycle);
            let thread = std::thread::Builder::new()
                .name("opentaskbar-overlay-tap".into())
                .spawn(move || run_tap(&tap_lifecycle))
                .map_err(|err| {
                    shared().notify = None;
                    format!("starting the overlay icon tap thread failed: {err}")
                })?;
            Ok(Self {
                lifecycle,
                thread: Some(thread),
            })
        }
    }

    impl Drop for OverlayIconTap {
        fn drop(&mut self) {
            shared().notify = None;
            self.lifecycle.request_stop();
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
            let hwnd = self.lifecycle.hwnd.load(Ordering::SeqCst);
            if hwnd != 0 {
                // The worker exited without handing the property back.
                uninstall_stale(hwnd);
            }
            *shared() = Shared::default();
        }
    }

    /// Creates the tap window and pumps its messages until stopped.
    fn run_tap(lifecycle: &TapLifecycle) {
        if lifecycle.stop.load(Ordering::SeqCst) {
            return;
        }
        let class_name = wide(TAP_CLASS);
        // SAFETY: plain window class/creation calls; the class name buffer outlives both calls
        // and `tap_wnd_proc` matches `WNDPROC`. Re-registering an existing class fails
        // harmlessly and `CreateWindowExW` then uses the earlier registration.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(tap_wnd_proc),
                hInstance: instance,
                lpszClassName: class_name.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassExW(&raw const class);
            // A hidden top-level window (not message-only) so it receives the
            // `TaskbarCreated` broadcast after an Explorer restart.
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class_name.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            opentaskbar_core::log::warn(format!(
                "App overlay badges unavailable: creating the overlay icon tap window failed: {}",
                std::io::Error::last_os_error()
            ));
            return;
        }
        for msg in TASKBAR_LIST_MESSAGES {
            // SAFETY: `hwnd` is our live window. Without this an elevated dock would make
            // every normal app's `ITaskbarList` call fail (UIPI).
            unsafe {
                ChangeWindowMessageFilterEx(hwnd, msg, MSGFLT_ALLOW, std::ptr::null_mut());
            }
        }
        let taskbar_created = wide("TaskbarCreated");
        // SAFETY: NUL-terminated name buffer.
        let taskbar_created_msg = unsafe { RegisterWindowMessageW(taskbar_created.as_ptr()) };
        if !lifecycle.publish(hwnd as usize) {
            // The dock already fell back while the window was being created.
            // SAFETY: this thread owns the window and has installed no tap.
            unsafe { DestroyWindow(hwnd) };
            lifecycle.hwnd.store(0, Ordering::SeqCst);
            return;
        }
        let installation = install(hwnd);
        if installation.is_none() {
            opentaskbar_core::log::warn(
                "Overlay icons unavailable until Explorer's taskbar band appears.",
            );
        }
        TAP.with(|tap| {
            *tap.borrow_mut() = Some(TapState {
                tap: hwnd,
                taskbar_created_msg,
                installation,
                reinstall_attempts: 0,
            });
        });
        if installation.is_none() {
            schedule_reinstall(hwnd);
        }
        // SAFETY: standard message loop for this thread's window.
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while !lifecycle.stop.load(Ordering::SeqCst)
                && GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0
            {
                DispatchMessageW(&raw const msg);
            }
        }
        // The loop can also end without `WM_CLOSE` (WM_QUIT or a get-message
        // error); always hand the property back before this thread exits.
        close_tap(hwnd);
        lifecycle.hwnd.store(0, Ordering::SeqCst);
        update_store(|store| store.retain_live(|_| false));
    }

    /// Hands the property back and destroys the tap window (tap thread only).
    fn close_tap(hwnd: HWND) {
        let state = TAP.with(|tap| tap.borrow_mut().take());
        if let Some(installation) = state.and_then(|state| state.installation) {
            uninstall(hwnd, installation);
        }
        uninstall_stale(hwnd as usize);
        // SAFETY: the window belongs to this thread and is destroyed exactly once.
        unsafe {
            DestroyWindow(hwnd);
        }
    }

    /// The most recent overlay set by any of `hwnds`, or `None` without a running tap.
    pub fn overlay_for_windows(hwnds: impl IntoIterator<Item = usize>) -> Option<OverlayIcon> {
        shared().store.latest_for(hwnds).cloned()
    }

    /// Forgets the overlay of a destroyed window (Explorer drops it with the button).
    pub fn forget_window(hwnd: usize) {
        update_store(|store| store.set(hwnd, None));
    }

    /// Applies `change` to the store and notifies the dock when it changed something.
    fn update_store(change: impl FnOnce(&mut OverlayStore) -> bool) {
        let notify = {
            let mut shared = shared();
            let changed = change(&mut shared.store);
            shared.notify.filter(|_| changed)
        };
        // Called after the lock is released: the callback may read the store.
        if let Some(notify) = notify {
            notify();
        }
    }

    fn record_overlay(target: usize, hicon: isize) {
        // Convert now: the sender may destroy the icon as soon as its call returns.
        let icon = (hicon != 0)
            .then(|| hicon_to_bgra(hicon as windows_sys::Win32::UI::WindowsAndMessaging::HICON))
            .flatten();
        update_store(|store| {
            // SAFETY: `IsWindow` only validates a handle value.
            let pruned = store.retain_live(|hwnd| unsafe { IsWindow(hwnd as HWND) } != 0);
            store.set(target, icon) | pruned
        });
    }

    fn class_name_of(hwnd: HWND) -> String {
        let mut buf = [0u16; 64];
        // SAFETY: the buffer length is passed alongside the pointer.
        let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        String::from_utf16_lossy(&buf[..usize::try_from(len).unwrap_or(0)])
    }

    struct BandSearch {
        tray: opentaskbar_shell::native_tray::TaskbarLease,
        found: HWND,
    }

    fn valid_band(tray: opentaskbar_shell::native_tray::TaskbarLease, hwnd: HWND) -> bool {
        let mut pid = 0;
        // SAFETY: these queries tolerate a destroyed window handle.
        tray.is_valid_primary()
            && unsafe {
                IsChild(tray.hwnd as HWND, hwnd) != 0
                    && GetWindowThreadProcessId(hwnd, &raw mut pid) != 0
            }
            && pid == tray.pid
            && class_name_of(hwnd) == TASKBAND_CLASS
    }

    unsafe extern "system" fn find_band_proc(hwnd: HWND, found: LPARAM) -> i32 {
        // SAFETY: the synchronous enumeration owns this search for its duration.
        let search = unsafe { &mut *(found as *mut BandSearch) };
        if !valid_band(search.tray, hwnd) {
            return 1;
        }
        search.found = hwnd;
        0
    }

    /// Explorer's own band under `tray`, found by class rather than read from the property,
    /// which may still name a tap window left behind by a crashed dock.
    fn find_band(tray: opentaskbar_shell::native_tray::TaskbarLease) -> Option<HWND> {
        let mut search = BandSearch {
            tray,
            found: std::ptr::null_mut(),
        };
        // SAFETY: the callback only writes through the pointer to `found`, which outlives the call.
        unsafe {
            EnumChildWindows(
                tray.hwnd as HWND,
                Some(find_band_proc),
                (&raw mut search) as LPARAM,
            );
        }
        valid_band(tray, search.found).then_some(search.found)
    }

    fn install(tap: HWND) -> Option<Installation> {
        let prop = wide(TASKBAND_PROP);
        // Always target Explorer's real taskbar, never an OpenTaskbar-owned tray host.
        let lease = opentaskbar_shell::native_tray::find()?;
        let tray = lease.hwnd as HWND;
        // SAFETY: NUL-terminated property name; the tray was validated by `native_tray::find()`.
        unsafe {
            let band = find_band(lease)?;
            let current = GetPropW(tray, prop.as_ptr());
            // A property left behind by a crashed dock names a destroyed tap
            // window; only a *live* foreign owner may block installation (the
            // watchdog's restore makes the same dead-vs-live distinction).
            let foreign_live =
                !current.is_null() && current != band && current != tap && IsWindow(current) != 0;
            if !lease.is_valid_primary() || foreign_live {
                return None;
            }
            (SetPropW(tray, prop.as_ptr(), tap) != 0).then_some(Installation { tray: lease, band })
        }
    }

    fn uninstall(tap: HWND, installation: Installation) {
        let prop = wide(TASKBAND_PROP);
        // SAFETY: NUL-terminated property name; handles are only validated or compared. The
        // property is only handed back while it still names this tap, so a newer owner keeps it.
        unsafe {
            if installation.tray.is_valid_primary()
                && GetPropW(installation.tray.hwnd as HWND, prop.as_ptr()) == tap
                && let Some(band) = find_band(installation.tray)
            {
                SetPropW(installation.tray.hwnd as HWND, prop.as_ptr(), band);
            }
        }
    }

    /// Hands `TaskbandHWND` back without the tap thread's state, for the drop path
    /// where the thread already exited. Only restores a property still naming `tap`.
    fn uninstall_stale(tap: usize) {
        let prop = wide(TASKBAND_PROP);
        let Some(lease) = opentaskbar_shell::native_tray::find() else {
            return;
        };
        let tray = lease.hwnd as HWND;
        // SAFETY: the property is restored only while it still names our tap, and `tray`
        // was validated by `native_tray::find()`.
        unsafe {
            if GetPropW(tray, prop.as_ptr()) != tap as HWND {
                return;
            }
            if let Some(band) = find_band(lease) {
                SetPropW(tray, prop.as_ptr(), band);
            }
        }
    }

    fn forward(msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let installation =
            TAP.with(|tap| tap.borrow().as_ref().and_then(|state| state.installation));
        let Some(installation) = installation.filter(|entry| valid_band(entry.tray, entry.band))
        else {
            return 0;
        };
        let mut result = 0usize;
        // SAFETY: synchronous forward of the caller's own arguments; the caller keeps every
        // handle it passed alive until this returns. A hung Explorer aborts the call.
        unsafe {
            SendMessageTimeoutW(
                installation.band,
                msg,
                wparam,
                lparam,
                SMTO_ABORTIFHUNG,
                FORWARD_TIMEOUT_MS,
                &raw mut result,
            );
        }
        result as LRESULT
    }

    /// Re-installs on the tray of a restarted Explorer.
    fn reinstall() {
        let Some(tap) = TAP.with(|tap| tap.borrow().as_ref().map(|state| state.tap)) else {
            return;
        };
        if let Some(installation) = install(tap) {
            TAP.with(|state| {
                if let Some(state) = state.borrow_mut().as_mut() {
                    if let Some(previous) = state.installation
                        && previous.tray.hwnd != installation.tray.hwnd
                    {
                        uninstall(tap, previous);
                    }
                    state.installation = Some(installation);
                    state.reinstall_attempts = 0;
                }
            });
            // SAFETY: this timer belongs to the tap window on this thread.
            unsafe {
                KillTimer(tap, REINSTALL_TIMER);
            }
        } else {
            schedule_reinstall(tap);
        }
    }

    fn schedule_reinstall(tap: HWND) {
        let scheduled = TAP.with(|tap| {
            if let Some(state) = tap.borrow_mut().as_mut()
                && state.reinstall_attempts < REINSTALL_ATTEMPTS
            {
                state.reinstall_attempts += 1;
                return true;
            }
            false
        });
        // SAFETY: the timer is bounded and owned by the tap window.
        unsafe {
            if scheduled {
                SetTimer(tap, REINSTALL_TIMER, 500, None);
            } else {
                KillTimer(tap, REINSTALL_TIMER);
            }
        }
    }

    unsafe extern "system" fn tap_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let taskbar_created_msg = TAP.with(|tap| {
            tap.borrow()
                .as_ref()
                .map_or(0, |state| state.taskbar_created_msg)
        });
        if msg != 0 && msg == taskbar_created_msg {
            TAP.with(|tap| {
                if let Some(state) = tap.borrow_mut().as_mut() {
                    state.reinstall_attempts = 0;
                }
            });
            reinstall();
            return 0;
        }
        match msg {
            WM_TIMER if wparam == REINSTALL_TIMER => {
                reinstall();
                return 0;
            }
            WM_CLOSE | WM_DESTROY => {
                // SAFETY: ends this thread's message loop.
                unsafe { PostQuitMessage(0) };
                return 0;
            }
            _ => {}
        }
        if !is_taskbar_list_message(msg) {
            // SAFETY: default handling for our own window.
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        if !is_forwardable_taskbar_message(msg) {
            return 0;
        }
        if msg == MSG_SET_OVERLAY_ICON && !overlay_target_is_window(wparam) {
            return 0;
        }
        if let Some((target, hicon)) = overlay_change(msg, wparam, lparam) {
            record_overlay(target, hicon);
        }
        forward(msg, wparam, lparam)
    }
}

pub use imp::{OverlayIconTap, forget_window, overlay_for_windows, request_stop};

#[cfg(all(test, not(feature = "store")))]
use imp::{
    MSG_SET_OVERLAY_ICON, OverlayStore, TEST_WM_APP as WM_APP, TEST_WM_USER as WM_USER,
    is_taskbar_list_message, overlay_change,
};

#[cfg(test)]
#[path = "../tests/unit/taskbar_overlay_tests.rs"]
mod tests;
