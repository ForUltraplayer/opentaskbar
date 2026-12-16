//! What the system reports about network connectivity.
//!
//! Background data sources keep their own schedules; this lets the shared HTTP client fail
//! their polls at once instead of resolving and connecting while no interface is up. Only
//! work inside a [`background_scope`] is ever held back, and only while the system reports
//! no connectivity *and* has no route to a public address. Requests the user asked for
//! always go out.
use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::NetworkManagement::IpHelper::GetBestInterface;
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};

use super::win32_helpers::wide;

// `NL_NETWORK_CONNECTIVITY_LEVEL_HINT` values.
const LEVEL_NONE: i32 = 1;
const LEVEL_LOCAL_ACCESS: i32 = 2;
const LEVEL_INTERNET_ACCESS: i32 = 3;
const LEVEL_CONSTRAINED_INTERNET_ACCESS: i32 = 4;

#[repr(C)]
#[derive(Default)]
struct ConnectivityHint {
    level: i32,
    cost: i32,
    approaching_data_limit: u8,
    over_data_limit: u8,
    roaming: u8,
}

type GetHintFn = unsafe extern "system" fn(*mut ConnectivityHint) -> u32;

fn get_hint() -> Option<GetHintFn> {
    static FUNCTION: OnceLock<Option<GetHintFn>> = OnceLock::new();
    *FUNCTION.get_or_init(|| {
        let name = wide("iphlpapi.dll");
        // SAFETY: NUL-terminated name of a system DLL, searched in System32 only. The module
        // stays loaded for the process lifetime because the function pointer is cached.
        let module = unsafe {
            LoadLibraryExW(
                name.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            return None;
        }
        // SAFETY: `module` is loaded and the symbol name is NUL-terminated. The export is
        // absent on older builds, which leaves the check disabled.
        let address =
            unsafe { GetProcAddress(module, c"GetNetworkConnectivityHint".as_ptr().cast()) }?;
        // SAFETY: the signature matches the documented export.
        Some(unsafe {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, GetHintFn>(address)
        })
    })
}

fn level() -> Option<i32> {
    let query = get_hint()?;
    let mut hint = ConnectivityHint::default();
    // SAFETY: `hint` is a writable struct with the documented layout.
    let status = unsafe { query(&raw mut hint) };
    (status == 0).then_some(hint.level)
}

/// How far the machine can currently reach, ordered from no connection (0) to full internet
/// access (3). `None` when the system does not say.
#[must_use]
pub fn reachability() -> Option<u8> {
    rank(level()?)
}

fn rank(level: i32) -> Option<u8> {
    match level {
        LEVEL_NONE => Some(0),
        LEVEL_LOCAL_ACCESS => Some(1),
        LEVEL_CONSTRAINED_INTERNET_ACCESS => Some(2),
        LEVEL_INTERNET_ACCESS => Some(3),
        _ => None,
    }
}

fn has_route_to_internet() -> bool {
    let mut interface = 0u32;
    // Route lookup only, nothing is sent.
    // SAFETY: `interface` is a writable DWORD; the address is passed by value.
    unsafe { GetBestInterface(u32::from_ne_bytes([1, 1, 1, 1]), &raw mut interface) == 0 }
}

/// The connectivity service is absent or wrong on some systems, so its "none" is only
/// believed when the routing table agrees.
fn confirmed_offline(level: Option<i32>, has_route: impl FnOnce() -> bool) -> bool {
    level == Some(LEVEL_NONE) && !has_route()
}

fn is_offline() -> bool {
    confirmed_offline(level(), has_route_to_internet)
}

thread_local! {
    static BACKGROUND: Cell<bool> = const { Cell::new(false) };
}

/// Marks the current thread as doing background polling (or not) until dropped.
#[must_use = "the scope ends when the guard is dropped"]
pub struct BackgroundScope {
    previous: bool,
}

impl Drop for BackgroundScope {
    fn drop(&mut self) {
        BACKGROUND.set(self.previous);
    }
}

pub fn background_scope(background: bool) -> BackgroundScope {
    BackgroundScope {
        previous: BACKGROUND.replace(background),
    }
}

#[must_use]
pub fn is_background() -> bool {
    BACKGROUND.get()
}

/// Carries the calling thread's background marking over to a worker thread's closure.
pub fn inherit<R>(
    work: impl FnOnce() -> R + Send + 'static,
) -> impl FnOnce() -> R + Send + 'static {
    let background = is_background();
    move || {
        let _scope = background_scope(background);
        work()
    }
}

/// Spawns a worker that keeps the calling thread's background marking.
pub trait SpawnInherited {
    fn spawn_inherited(
        self,
        work: impl FnOnce() + Send + 'static,
    ) -> std::io::Result<std::thread::JoinHandle<()>>;
}

impl SpawnInherited for std::thread::Builder {
    fn spawn_inherited(
        self,
        work: impl FnOnce() + Send + 'static,
    ) -> std::io::Result<std::thread::JoinHandle<()>> {
        self.spawn(inherit(work))
    }
}

fn is_loopback(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

fn should_block(host: &str, background: bool, offline: impl FnOnce() -> bool) -> bool {
    background && !is_loopback(host) && offline()
}

/// Whether a request to `host` should fail without touching the network. Logged once per
/// offline episode.
pub(crate) fn blocks(host: &str) -> bool {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let background = is_background();
    let blocked = should_block(host, background, is_offline);
    if blocked {
        if !LOGGED.swap(true, Ordering::Relaxed) {
            opentaskbar_core::log::warn(
                "No network connectivity or route: background requests are paused",
            );
        }
    } else if background && !is_loopback(host) {
        LOGGED.store(false, Ordering::Relaxed);
    }
    blocked
}

#[cfg(test)]
mod tests {
    use super::{background_scope, confirmed_offline, inherit, is_background, rank, should_block};

    #[test]
    fn only_background_requests_to_remote_hosts_are_blocked_while_offline() {
        for host in ["api.example.com", "203.0.113.7", "2001:db8::1"] {
            assert!(should_block(host, true, || true), "{host}");
            assert!(!should_block(host, true, || false), "{host}");
            assert!(
                !should_block(host, false, || panic!("user requests never ask")),
                "{host}"
            );
        }
        for host in ["localhost", "LOCALHOST", "127.0.0.1", "::1", "[::1]"] {
            assert!(
                !should_block(host, true, || panic!("loopback never asks")),
                "{host}"
            );
        }
    }

    #[test]
    fn an_hour_of_background_attempts_opens_no_connection_while_offline() {
        // One attempt every 30 s from each of eight network widgets.
        let opened = (0..8 * 120)
            .filter(|_| !should_block("api.example.com", true, || true))
            .count();
        assert_eq!(opened, 0);
    }

    #[test]
    fn a_none_hint_needs_the_routing_table_to_agree() {
        assert!(confirmed_offline(Some(1), || false));
        assert!(!confirmed_offline(Some(1), || true));
        for level in [None, Some(0), Some(2), Some(3), Some(4), Some(5)] {
            assert!(
                !confirmed_offline(level, || panic!("only a none hint is confirmed")),
                "{level:?}"
            );
        }
    }

    #[test]
    fn reachability_orders_the_levels() {
        assert_eq!([1, 2, 4, 3].map(rank), [Some(0), Some(1), Some(2), Some(3)]);
        assert_eq!([0, 5].map(rank), [None, None]);
    }

    #[test]
    fn worker_threads_inherit_the_background_marking() {
        assert!(!is_background());
        let user_work = inherit(is_background);
        let poll_work = {
            let _scope = background_scope(true);
            inherit(is_background)
        };
        assert!(!is_background());
        assert!(std::thread::spawn(poll_work).join().unwrap());
        let _scope = background_scope(true);
        assert!(!std::thread::spawn(user_work).join().unwrap());
    }
}
