//! Win32 running-window enumeration with DWM cloaked filtering and activation helpers.
#![allow(clippy::borrow_as_ptr)] // windows-rs out-params intentionally take `&mut`/`&` receivers
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)] // best-effort filesystem/registration cleanup
#![allow(clippy::undocumented_unsafe_blocks)] // legacy Win32 wrappers; new unsafe blocks must carry SAFETY comments

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND as WinHwnd, PROPERTYKEY, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::UI::Shell::IVirtualDesktopManager;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::core::GUID;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, QueryFullProcessImageNameW,
    TerminateProcess,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, FindWindowExW, GA_ROOTOWNER, GW_OWNER, GWL_EXSTYLE, GWL_STYLE,
    GetAncestor, GetClassNameW, GetForegroundWindow, GetWindow, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, PostMessageW, SC_MINIMIZE, SC_RESTORE, SMTO_ABORTIFHUNG, SMTO_BLOCK,
    SMTO_ERRORONEXIT, SW_MINIMIZE, SW_RESTORE, SendMessageTimeoutW, SetForegroundWindow,
    ShowWindowAsync, WM_CLOSE, WM_SYSCOMMAND, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_SYSMENU,
};
use windows_sys::core::BOOL;

// `GetApplicationUserModelId` lives in `Win32_Storage_Packaging_Appx`, which is
// not enabled for this crate's windows-sys feature set. Declaring the kernel32
// entry point here keeps the AUMID lookup self-contained without widening the
// workspace dependency surface.
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const MAX_AUMID_UTF16_UNITS: u32 = 4096;

#[link(name = "kernel32")]
unsafe extern "system" {
    /// With a null/short buffer this returns ERROR_INSUFFICIENT_BUFFER and
    /// writes the required UTF-16 length (including the terminator).
    fn GetApplicationUserModelId(
        hprocess: HANDLE,
        applicationusermodelidlength: *mut u32,
        applicationusermodelid: *mut u16,
    ) -> u32;
}

enum VirtualDesktopCache {
    Uninitialized,
    Unavailable,
    Ready(IVirtualDesktopManager),
}

thread_local! {
    /// The desktop manager is apartment-bound, so each calling thread has its own proxy.
    static VIRTUAL_DESKTOP_MANAGER: std::cell::RefCell<VirtualDesktopCache> =
        const { std::cell::RefCell::new(VirtualDesktopCache::Uninitialized) };
}

/// Releases the calling thread's cached `IVirtualDesktopManager` COM proxy.
///
/// Must be called before `CoUninitialize()` and process exit so the apartment-bound
/// COM proxy is never released from a TLS destructor during `LdrShutdownProcess`.
pub fn release_thread_resources() {
    VIRTUAL_DESKTOP_MANAGER.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            *guard = VirtualDesktopCache::Uninitialized;
        }
    });
}

#[cfg(test)]
pub(crate) fn has_cached_virtual_desktop_manager() -> bool {
    VIRTUAL_DESKTOP_MANAGER
        .with(|cell| !matches!(*cell.borrow(), VirtualDesktopCache::Uninitialized))
}

/// True when `hwnd` belongs to the active virtual desktop. Reader-friendly fallback:
/// if the COM manager is unavailable (older Windows / no COM), keep the window visible.
pub fn is_on_current_desktop(hwnd: usize) -> bool {
    current_desktop_membership(hwnd).unwrap_or(true)
}

/// One memoized [`is_on_current_desktop`] answer.
struct DesktopMembership {
    generation: u64,
    /// Whether the window was part of the worker snapshot when the answer was
    /// stored; a flip of that state may mean it moved between desktops.
    present: bool,
    at: Instant,
    on_current: bool,
}

/// Lifetime of one membership answer. Desktop switches and snapshot changes
/// invalidate explicitly; the TTL only bounds a failed or missed query.
const DESKTOP_MEMBERSHIP_TTL: Duration = Duration::from_secs(10);
/// Upper bound on cached HWNDs so a long session cannot grow the map forever.
const DESKTOP_MEMBERSHIP_CAPACITY: usize = 512;

/// Bumped when the active virtual desktop changes, so every thread-local
/// membership cache re-queries on next use.
static DESKTOP_GENERATION: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static DESKTOP_MEMBERSHIP: RefCell<HashMap<(usize, u32), DesktopMembership>> =
        RefCell::new(HashMap::new());
}

/// The user switched virtual desktops (`EVENT_SYSTEM_DESKTOPSWITCH`): answers
/// cached for the previous desktop no longer describe the window set.
pub fn invalidate_virtual_desktop_membership() {
    DESKTOP_GENERATION.fetch_add(1, Ordering::Relaxed);
}

fn desktop_membership_is_fresh(
    entry: &DesktopMembership,
    generation: u64,
    present: bool,
    now: Instant,
) -> bool {
    entry.generation == generation
        && entry.present == present
        && now.saturating_duration_since(entry.at) < DESKTOP_MEMBERSHIP_TTL
}

/// [`is_on_current_desktop`] memoized per HWND for the calling thread.
///
/// `in_snapshot` states whether the latest worker enumeration contains the
/// window. The worker snapshot is the only signal that the window set changed,
/// so a flip of that state (a window appearing or disappearing) drops the
/// cached answer: the window may have been moved between virtual desktops,
/// which is otherwise only announced by [`invalidate_virtual_desktop_membership`].
pub fn is_on_current_desktop_cached(hwnd: usize, pid: u32, in_snapshot: bool) -> bool {
    let generation = DESKTOP_GENERATION.load(Ordering::Relaxed);
    let now = Instant::now();
    let key = (hwnd, pid);
    let cached = DESKTOP_MEMBERSHIP.with(|cell| {
        let map = cell.borrow();
        map.get(&key)
            .filter(|entry| desktop_membership_is_fresh(entry, generation, in_snapshot, now))
            .map(|entry| entry.on_current)
    });
    if let Some(on_current) = cached {
        return on_current;
    }
    let on_current = is_on_current_desktop(hwnd);
    DESKTOP_MEMBERSHIP.with(|cell| {
        let mut map = cell.borrow_mut();
        if map.len() >= DESKTOP_MEMBERSHIP_CAPACITY {
            map.clear();
        }
        map.insert(
            key,
            DesktopMembership {
                generation,
                present: in_snapshot,
                at: now,
                on_current,
            },
        );
    });
    on_current
}

/// Keep a failed desktop query distinct from a confirmed current desktop.
fn current_desktop_membership(hwnd: usize) -> Option<bool> {
    // Clone the COM interface out of the `RefCell` before making the out-of-proc STA
    // RPC call, which can pump inbound messages and re-enter this thread.
    let manager = VIRTUAL_DESKTOP_MANAGER.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return None;
        };
        if matches!(*guard, VirtualDesktopCache::Uninitialized) {
            // CLSID_VirtualDesktopManager (not exported by the windows crate).
            let clsid = GUID::from_u128(0xaa509086_5ca9_4c25_8f95_589d3c07b48a);
            // SAFETY: COM is initialized by the dock before window enumeration.
            *guard = match unsafe {
                CoCreateInstance::<_, IVirtualDesktopManager>(&clsid, None, CLSCTX_ALL)
            } {
                Ok(mgr) => VirtualDesktopCache::Ready(mgr),
                Err(_) => VirtualDesktopCache::Unavailable,
            };
        }
        match &*guard {
            VirtualDesktopCache::Ready(mgr) => Some(mgr.clone()),
            VirtualDesktopCache::Uninitialized | VirtualDesktopCache::Unavailable => None,
        }
    });
    let manager = manager?;
    // SAFETY: `hwnd` is a live top-level window handle from EnumWindows.
    unsafe { manager.IsWindowOnCurrentVirtualDesktop(WinHwnd(hwnd as *mut core::ffi::c_void)) }
        .ok()
        .map(windows::core::BOOL::as_bool)
}

/// One enumerated top-level window. The identity strings are immutable
/// [`Arc<str>`] handles: every projection, snapshot and stage shares the same
/// text, and a clone only bumps a reference count instead of copying it.
#[derive(Clone, Debug)]
pub struct RunningWindow {
    pub hwnd: usize,
    pub pid: u32,
    pub title: Arc<str>,
    /// Image of the hosted app, or of the owner for an ordinary window.
    pub exe_path: Arc<str>,
    /// Shell or process AppUserModelID, empty when neither provides an identity.
    pub aumid: Arc<str>,
    pub is_foreground: bool,
}

/// One immutable enumeration pass, shared by every dock and pipeline stage that
/// consumes it. Cloning the handle never copies a window or its text; a stage
/// that needs to mutate projects the list into its own buffer first.
pub type WindowSnapshot = Arc<Vec<RunningWindow>>;

/// Raw `DWMWA_CLOAKED` value (0 when the query failed). Kept separate from the
/// boolean helper so the `CLOAKED_SHELL` virtual-desktop exception survives.
fn cloak_state(hwnd: HWND) -> u32 {
    let mut cloaked: u32 = 0;
    // SAFETY: querying DWMWA_CLOAKED into a local u32.
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            std::ptr::from_mut(&mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    if hr == 0 { cloaked } else { 0 }
}

fn is_cloaked(hwnd: HWND) -> bool {
    cloak_state(hwnd) != 0
}

fn has_app_window_style(hwnd: HWND) -> bool {
    // SAFETY: The HWND is supplied by EnumWindows on the caller's thread.
    let (style, owner) = unsafe {
        (
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
            GetWindow(hwnd, GW_OWNER),
        )
    };
    style & WS_EX_NOACTIVATE == 0
        && ((style & WS_EX_TOOLWINDOW == 0 && owner.is_null()) || style & WS_EX_APPWINDOW != 0)
}

/// AppUserModelID of a packaged process via `GetApplicationUserModelId`.
/// Classic Win32 processes (and handles we cannot query) return an empty
/// string, matching the `GetProcessPackagedAppId` fallback behaviour.
fn process_aumid(handle: HANDLE) -> String {
    // SAFETY: null buffer with a length out-parameter is the documented
    // "query required size" call; it writes length and returns
    // ERROR_INSUFFICIENT_BUFFER.
    let mut length = 0u32;
    let status = unsafe { GetApplicationUserModelId(handle, &mut length, std::ptr::null_mut()) };
    if status != ERROR_INSUFFICIENT_BUFFER || length == 0 || length > MAX_AUMID_UTF16_UNITS {
        return String::new();
    }
    let mut buffer = vec![0u16; length as usize];
    // SAFETY: writable buffer of exactly the reported length, owned for the call.
    let status = unsafe { GetApplicationUserModelId(handle, &mut length, buffer.as_mut_ptr()) };
    if status != 0 || length == 0 {
        return String::new();
    }
    let end = (length as usize).min(buffer.len());
    let mut chars = &buffer[..end];
    while chars.last() == Some(&0) {
        chars = &chars[..chars.len() - 1];
    }
    String::from_utf16_lossy(chars)
}

#[derive(Clone, Debug, Default)]
struct ProcessInfo {
    exe_path: String,
    aumid: String,
}

/// Opens one limited-query handle and reads both the image path and the
/// packaged AUMID, so enumeration pays for only one `OpenProcess` per window.
fn process_info(pid: u32) -> Option<ProcessInfo> {
    // SAFETY: limited query handle closed before returning.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        let aumid = process_aumid(handle);
        CloseHandle(handle);
        Some(ProcessInfo {
            exe_path: if ok != 0 {
                String::from_utf16_lossy(&buf[..len as usize])
            } else {
                String::new()
            },
            aumid,
        })
    }
}

fn process_image_path(pid: u32) -> Option<String> {
    process_info(pid)
        .map(|info| info.exe_path)
        .filter(|path| !path.is_empty())
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: reading the owner PID of an arbitrary handle; the value is only compared.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

/// Steady-state snapshots arrive every ~750 ms, so the cache only has to cover
/// the windows on screen; the bound is a safety valve, not a hot path.
const PID_CACHE_CAPACITY: usize = 256;

/// Process facts remembered between enumeration passes.
#[derive(Clone, Debug)]
struct CachedPidInfo {
    exe_path: String,
    aumid: String,
    /// Window the facts were read from. While that handle still belongs to
    /// `pid` the process instance cannot have been recycled, so a cached entry
    /// is proven fresh with one `GetWindowThreadProcessId` instead of
    /// `OpenProcess` + `QueryFullProcessImageNameW` + `GetApplicationUserModelId`.
    anchor: usize,
}

struct PidCacheEntry {
    info: CachedPidInfo,
    /// Enumeration pass that last observed this PID.
    last_pass: u64,
    /// Monotonic use counter; only used to pick the eviction victim.
    last_used: u64,
}

/// Per-thread cache of `OpenProcess`/image-path/AUMID results, kept across
/// snapshot passes so an unchanged desktop costs no process queries at all.
struct SnapshotCache {
    capacity: usize,
    pass: u64,
    tick: u64,
    entries: HashMap<u32, PidCacheEntry>,
    /// Last resolved window AUMIDs, so a failed property read keeps identity.
    window_ids: HashMap<usize, WindowIdEntry>,
    /// Hosted-app facts per application frame, validated before reuse.
    frames: HashMap<usize, FrameHostEntry>,
}

/// Passes a window's property-store AUMID is trusted before it is read again.
/// A changed owner or title invalidates it immediately; this only bounds how
/// long an identity upgrade that changes neither can go unnoticed.
const AUMID_REREAD_PASSES: u64 = 8;

struct WindowIdEntry {
    pid: u32,
    aumid: String,
    /// Pass in which the property store was last read successfully (0 = never).
    /// A fresh entry lets later passes skip the COM read entirely.
    property_read: u64,
    pass: u64,
    /// Title digest when the property store last answered successfully.
    title_hash: u64,
    /// Pass of the last successful property-store read; `None` keeps retrying.
    read_pass: Option<u64>,
}

fn title_digest(title: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    title.hash(&mut hash);
    hash.finish()
}

/// A fresh read wins; otherwise the remembered AUMID stands, as long as the
/// window is still owned by the process it was read from.
fn merge_aumid(fresh: Option<String>, memo: Option<(u32, &str)>, live_pid: u32) -> Option<String> {
    fresh.or_else(|| {
        memo.filter(|&(pid, _)| pid == live_pid)
            .map(|(_, aumid)| aumid.to_owned())
    })
}

impl SnapshotCache {
    /// Whether this window's property store need not be read again: the memo
    /// was read successfully for the same owner and title recently.
    fn window_aumid_is_fresh(&self, hwnd: usize, pid: u32, title_hash: u64) -> bool {
        self.window_ids.get(&hwnd).is_some_and(|entry| {
            entry.pid == pid
                && !entry.aumid.is_empty()
                && entry.title_hash == title_hash
                && entry
                    .read_pass
                    .is_some_and(|read| self.pass.wrapping_sub(read) < AUMID_REREAD_PASSES)
        })
    }

    /// The AUMID of a window in this pass: its property store, else what an
    /// earlier pass resolved, else the hosting process's AUMID.
    ///
    /// `title_hash` and `property_resolved` (the property store actually
    /// answered) keep the memo's freshness record current.
    fn resolve_window_aumid(
        &mut self,
        hwnd: usize,
        pid: u32,
        property: Option<String>,
        process: String,
        title_hash: u64,
        property_resolved: bool,
    ) -> String {
        let previous = self.window_ids.get(&hwnd);
        let memo = previous.map(|entry| (entry.pid, entry.aumid.as_str()));
        let property_read = if property.is_some() {
            self.pass
        } else {
            previous.map_or(0, |entry| entry.property_read)
        };
        let aumid = merge_aumid(property, memo, pid).unwrap_or(process);
        if !aumid.is_empty() {
            let (title_hash, read_pass) = match self.window_ids.get(&hwnd) {
                Some(entry) if entry.pid == pid => (
                    if property_resolved {
                        title_hash
                    } else {
                        entry.title_hash
                    },
                    if property_resolved {
                        Some(self.pass)
                    } else {
                        entry.read_pass
                    },
                ),
                _ => (title_hash, property_resolved.then_some(self.pass)),
            };
            let entry = WindowIdEntry {
                pid,
                aumid: aumid.clone(),
                property_read,
                pass: self.pass,
                title_hash,
                read_pass,
            };
            self.window_ids.insert(hwnd, entry);
        }
        aumid
    }

    fn new() -> Self {
        Self::with_capacity(PID_CACHE_CAPACITY)
    }

    fn with_capacity(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            pass: 0,
            tick: 0,
            entries: HashMap::new(),
            window_ids: HashMap::new(),
            frames: HashMap::new(),
        }
    }

    /// Opens a pass. Ends in [`Self::end_pass`], which evicts every PID the pass
    /// did not observe (exited or recycled processes leave immediately).
    fn begin_pass(&mut self) {
        self.pass = self.pass.wrapping_add(1);
    }

    fn end_pass(&mut self) {
        let pass = self.pass;
        self.entries.retain(|_, entry| entry.last_pass == pass);
        self.window_ids.retain(|_, entry| entry.pass == pass);
        self.frames.retain(|_, entry| entry.pass == pass);
    }

    /// Cached facts for `pid`. `anchor_alive` must be `true` only when the
    /// entry's anchor window was re-checked as owned by that same process.
    fn lookup_pid(&mut self, pid: u32, anchor_alive: bool) -> Option<CachedPidInfo> {
        if !anchor_alive {
            return None;
        }
        self.tick = self.tick.wrapping_add(1);
        let (pass, tick) = (self.pass, self.tick);
        let entry = self.entries.get_mut(&pid)?;
        entry.last_pass = pass;
        entry.last_used = tick;
        Some(entry.info.clone())
    }

    fn store_pid(&mut self, pid: u32, info: CachedPidInfo) {
        self.tick = self.tick.wrapping_add(1);
        if !self.entries.contains_key(&pid) && self.entries.len() >= self.capacity {
            self.evict_stale_pid();
            if self.entries.len() >= self.capacity {
                // Every entry is live in this pass: stay uncached for now
                // instead of shadowing a PID the pass is still reading.
                return;
            }
        }
        let (pass, tick) = (self.pass, self.tick);
        self.entries.insert(
            pid,
            PidCacheEntry {
                info,
                last_pass: pass,
                last_used: tick,
            },
        );
    }

    /// Drops the least recently used PID this pass did not observe, which is the
    /// only entry safe to discard while a pass is running.
    fn evict_stale_pid(&mut self) {
        let pass = self.pass;
        let victim = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.last_pass != pass)
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(pid, _)| *pid);
        if let Some(pid) = victim {
            self.entries.remove(&pid);
        }
    }

    fn anchor_for_pid(&self, pid: u32) -> Option<usize> {
        self.entries
            .get(&pid)
            .map(|entry| entry.info.anchor)
            .filter(|&anchor| anchor != 0)
    }

    #[cfg(test)]
    fn pid_count(&self) -> usize {
        self.entries.len()
    }

    /// The hosted app remembered for `frame`, if the children it was derived
    /// from still exist under the same owners.
    fn reusable_frame_host(
        &mut self,
        frame: usize,
        frame_pid: u32,
        has_com: bool,
        window_id: Option<&str>,
    ) -> Option<ProcessInfo> {
        let pass = self.pass;
        let entry = self.frames.get_mut(&frame)?;
        let reusable = frame_host_is_reusable(
            entry,
            frame_pid,
            has_com,
            window_id,
            |child| window_pid(child as HWND),
            || {
                let class = opentaskbar_core::wide(CORE_WINDOW_CLASS);
                // SAFETY: `frame` is a live top-level window from EnumWindows and
                // `class` is a NUL-terminated buffer alive for the call.
                unsafe {
                    FindWindowExW(
                        frame as HWND,
                        std::ptr::null_mut(),
                        class.as_ptr(),
                        std::ptr::null(),
                    ) as usize
                }
            },
        );
        if !reusable {
            return None;
        }
        entry.pass = pass;
        Some(entry.info.clone())
    }

    fn store_frame_host(&mut self, frame: usize, mut entry: FrameHostEntry) {
        entry.pass = self.pass;
        self.frames.insert(frame, entry);
    }
}

/// Facts for `pid`, answered from the pass cache whenever its anchor window is
/// still owned by that process, and re-queried with a single `OpenProcess`
/// otherwise.
fn cached_process_info(cache: &mut SnapshotCache, pid: u32, anchor: HWND) -> Option<ProcessInfo> {
    let anchor_alive = cache
        .anchor_for_pid(pid)
        .is_some_and(|cached_anchor| window_pid(cached_anchor as HWND) == pid);
    if let Some(cached) = cache.lookup_pid(pid, anchor_alive) {
        return Some(ProcessInfo {
            exe_path: cached.exe_path,
            aumid: cached.aumid,
        });
    }
    let info = process_info(pid)?;
    cache.store_pid(
        pid,
        CachedPidInfo {
            exe_path: info.exe_path.clone(),
            aumid: info.aumid.clone(),
            anchor: anchor as usize,
        },
    );
    Some(info)
}

struct EnumerationApartment(bool);

impl Drop for EnumerationApartment {
    fn drop(&mut self) {
        // The enumeration worker may have queried a shell-cloaked Settings frame.
        release_thread_resources();
        if self.0 {
            // SAFETY: balances this thread's successful CoInitializeEx, including S_FALSE.
            unsafe { CoUninitialize() };
        }
    }
}

fn window_aumid(hwnd: HWND) -> Option<String> {
    const KEY: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
        pid: 5,
    };
    // SAFETY: the enumeration thread has a COM apartment. Both allocations are
    // released here, including when string conversion fails.
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(WinHwnd(hwnd)).ok()?;
        let mut value = store.GetValue(&KEY).ok()?;
        let text = PropVariantToStringAlloc(&value).ok().and_then(|text| {
            let string = text.to_string().ok();
            CoTaskMemFree(Some(text.0.cast()));
            string
        });
        let _ = PropVariantClear(&mut value);
        text.map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty())
    }
}

fn window_has_class(hwnd: HWND, expected: &str) -> bool {
    let mut buf = [0u16; 64];
    // SAFETY: bounded buffer and a borrowed window handle.
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    len > 0
        && buf[..len as usize]
            .iter()
            .copied()
            .eq(expected.encode_utf16())
}

const CORE_WINDOW_CLASS: &str = "Windows.UI.Core.CoreWindow";

/// One descendant window observed under an application frame and the process
/// that owned it when the frame's hosted app was resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FrameChild {
    is_core: bool,
    pid: u32,
    hwnd: usize,
}

/// A hosted app resolved for an application frame in an earlier pass.
///
/// A frame can start hosting another app without its own HWND changing, so the
/// frame handle alone is not a key: the entry is reused only while every child
/// it was derived from still exists with the same owner and the frame's first
/// `CoreWindow` is unchanged.
struct FrameHostEntry {
    frame_pid: u32,
    has_com: bool,
    window_id: Option<String>,
    children: Vec<FrameChild>,
    info: ProcessInfo,
    /// Enumeration pass that last observed this frame.
    pass: u64,
}

/// Whether a resolved frame-hosting entry still describes the live children.
///
/// `child_owner` returns the current owner PID of a child handle (0 once it is
/// destroyed) and `first_core_window` the frame's first direct `CoreWindow`
/// child. Both are injected so the decision is testable without real windows.
fn frame_host_is_reusable(
    entry: &FrameHostEntry,
    frame_pid: u32,
    has_com: bool,
    window_id: Option<&str>,
    mut child_owner: impl FnMut(usize) -> u32,
    mut first_core_window: impl FnMut() -> usize,
) -> bool {
    if entry.frame_pid != frame_pid
        || entry.has_com != has_com
        || entry.window_id.as_deref() != window_id
    {
        return false;
    }
    // Unresolved frames are never remembered, so every entry has children.
    if !entry
        .children
        .iter()
        .all(|child| child_owner(child.hwnd) == child.pid)
    {
        return false;
    }
    let core = first_core_window();
    if core == 0 {
        entry.children.iter().all(|child| !child.is_core)
    } else {
        entry
            .children
            .iter()
            .any(|child| child.is_core && child.hwnd == core)
    }
}

fn hosted_process_info(
    hwnd: HWND,
    frame_pid: u32,
    has_com: bool,
    window_id: Option<&str>,
    cache: &mut SnapshotCache,
) -> Option<ProcessInfo> {
    if let Some(info) = cache.reusable_frame_host(hwnd as usize, frame_pid, has_com, window_id) {
        return Some(info);
    }
    struct Children {
        frame_pid: u32,
        entries: Vec<FrameChild>,
    }

    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: EnumChildWindows calls this synchronously with a live Children.
        unsafe {
            let children = &mut *(lparam as *mut Children);
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != 0 && pid != children.frame_pid {
                children.entries.push(FrameChild {
                    is_core: window_has_class(hwnd, CORE_WINDOW_CLASS),
                    pid,
                    hwnd: hwnd as usize,
                });
            }
        }
        1
    }

    let mut children = Children {
        frame_pid,
        entries: Vec::new(),
    };
    // SAFETY: the callback state lives until enumeration returns.
    unsafe {
        EnumChildWindows(
            hwnd,
            Some(visit),
            std::ptr::from_mut(&mut children) as LPARAM,
        );
    }
    children.entries.sort_by_key(|child| !child.is_core);
    let mut seen = std::collections::HashSet::new();
    let mut best = None;
    for child in &children.entries {
        if !seen.insert(child.pid) {
            continue;
        }
        let mut info =
            cached_process_info(cache, child.pid, child.hwnd as HWND).unwrap_or_default();
        if info.aumid.is_empty()
            && has_com
            && let Some(child_id) = window_aumid(child.hwnd as HWND)
        {
            info.aumid = child_id;
        }
        let has_aumid = !info.aumid.is_empty();
        if !has_aumid && info.exe_path.is_empty() {
            continue;
        }
        let matches_window = window_id.is_some_and(|id| id.eq_ignore_ascii_case(&info.aumid));
        let rank = (matches_window, has_aumid, child.is_core);
        if best.as_ref().is_none_or(|(previous, _)| rank > *previous) {
            best = Some((rank, info));
        }
    }
    let info = best.map(|(_, info)| info);
    if let Some(resolved) = &info {
        cache.store_frame_host(
            hwnd as usize,
            FrameHostEntry {
                frame_pid,
                has_com,
                window_id: window_id.map(str::to_owned),
                children: children.entries,
                info: resolved.clone(),
                pass: 0,
            },
        );
    }
    info
}

/// Resolve a single foreground event without enumerating windows or reading
/// titles. Packaged frames use the same child ranking as a dock snapshot.
#[must_use]
pub fn foreground_executable(window: usize) -> Option<String> {
    let hwnd = window as HWND;
    let pid = window_pid(hwnd);
    if pid == 0 || pid == std::process::id() {
        return None;
    }
    let path = process_image_path(pid)?;
    if is_application_frame(hwnd, &path) {
        let info = hosted_process_info(hwnd, pid, false, None, &mut SnapshotCache::new())?;
        return (!info.exe_path.is_empty()).then_some(info.exe_path);
    }
    Some(path)
}

fn is_application_frame(hwnd: HWND, path: &str) -> bool {
    window_has_class(hwnd, "ApplicationFrameWindow") || is_frame_host_path(path)
}

/// Frame check when the class was already read this pass (no second query).
fn is_frame_class(class: &str, path: &str) -> bool {
    class.eq_ignore_ascii_case("ApplicationFrameWindow") || is_frame_host_path(path)
}

fn is_frame_host_path(path: &str) -> bool {
    std::path::Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("ApplicationFrameHost.exe"))
}

fn window_title(hwnd: HWND, buf: &mut Vec<u16>) -> String {
    // SAFETY: reading window title into buffer.
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        buf.clear();
        buf.resize((len + 1) as usize, 0);
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if copied <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..copied as usize])
        }
    }
}

/// ASCII case-insensitive suffix test without allocating.
fn ends_with_ignore_ascii_case(text: &str, suffix: &str) -> bool {
    text.len() >= suffix.len()
        && text.is_char_boundary(text.len() - suffix.len())
        && text[text.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

fn is_shell_noise(exe_path: &str) -> bool {
    // Executable paths are ASCII in practice, so match the suffix in place.
    // Non-ASCII paths keep the Unicode-aware lowercase comparison (the only
    // case where it can differ from ASCII folding).
    let matches = |suffix: &str| {
        if exe_path.is_ascii() {
            ends_with_ignore_ascii_case(exe_path, suffix)
        } else {
            exe_path.to_lowercase().ends_with(suffix)
        }
    };
    matches(r"\textinputhost.exe")
        || matches(r"\shellexperiencehost.exe")
        || matches(r"\searchhost.exe")
        || matches(r"\startmenuexperiencehost.exe")
        || matches(r"\lockapp.exe")
}

const SETTINGS_AUMID: &str =
    "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";

/// The shell also cloaks Settings frames kept in the background on the active
/// desktop. Preserve minimized windows and the cross-desktop cloak exception.
fn is_background_settings_frame(
    cloak: u32,
    aumid: &str,
    exe_path: &str,
    minimized: impl FnOnce() -> bool,
    on_current_desktop: impl FnOnce() -> Option<bool>,
) -> bool {
    cloak == crate::window_rules::CLOAKED_SHELL
        && (aumid.eq_ignore_ascii_case(SETTINGS_AUMID)
            || (aumid.is_empty()
                && std::path::Path::new(exe_path)
                    .file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("SystemSettings.exe"))))
        && !minimized()
        && on_current_desktop() == Some(true)
}

struct EnumCtx<'a> {
    self_pid: u32,
    has_com: bool,
    foreground: HWND,
    cache: &'a mut SnapshotCache,
    out: &'a mut Vec<RunningWindow>,
    /// Reused UTF-16 title buffer; one window title is read per callback.
    title_buf: &'a mut Vec<u16>,
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` points to `EnumCtx` alive for the duration of `EnumWindows`.
    unsafe {
        let ctx = &mut *(lparam as *mut EnumCtx<'_>);
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        // One authoritative shell-eligibility check: WS_EX owner/tool/noactivate
        // rules, ITaskbarList_Deleted, hidden DWM cloak (with the shell-cloak
        // exception) and hidden immersive frames. The class is read once here
        // and reused by the frame check below.
        let cloak = cloak_state(hwnd);
        let class = crate::window_rules::window_class(hwnd as usize);
        if !crate::window_rules::has_taskbar_button_for_class(hwnd as usize, cloak, &class) {
            return 1;
        }
        let title = window_title(hwnd, ctx.title_buf);
        if title.is_empty() {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == ctx.self_pid {
            return 1;
        }
        let owner = cached_process_info(&mut *ctx.cache, pid, hwnd).unwrap_or_default();
        if is_shell_noise(&owner.exe_path) {
            return 1;
        }
        let is_frame = is_frame_class(&class, &owner.exe_path);
        // The property store is a cross-process COM read. A frame window's
        // identity can be taken over by its hosted app at any moment, so it is
        // read every pass; an ordinary window reuses the memo while its owner
        // and title are unchanged. `resolve_window_aumid` falls back to the
        // memo either way.
        let title_hash = title_digest(&title);
        let property_id = if ctx.has_com
            && (is_frame
                || !ctx
                    .cache
                    .window_aumid_is_fresh(hwnd as usize, pid, title_hash))
        {
            window_aumid(hwnd)
        } else {
            None
        };
        let property_resolved = property_id.is_some();
        let info = if is_frame {
            hosted_process_info(
                hwnd,
                pid,
                ctx.has_com,
                property_id.as_deref(),
                &mut *ctx.cache,
            )
            .unwrap_or_default()
        } else {
            owner
        };
        if is_shell_noise(&info.exe_path) {
            return 1;
        }
        let aumid = ctx.cache.resolve_window_aumid(
            hwnd as usize,
            pid,
            property_id,
            info.aumid,
            title_hash,
            property_resolved,
        );
        if is_frame
            && ctx.has_com
            && is_background_settings_frame(
                cloak,
                &aumid,
                &info.exe_path,
                || IsIconic(hwnd) != 0,
                || current_desktop_membership(hwnd as usize),
            )
        {
            return 1;
        }
        ctx.out.push(RunningWindow {
            hwnd: hwnd as usize,
            pid,
            title: title.into(),
            exe_path: info.exe_path.into(),
            aumid: aumid.into(),
            is_foreground: hwnd == ctx.foreground,
        });
        1
    }
}

/// Per-thread enumeration state reused across passes: whether this thread owns a
/// usable COM apartment, plus the process cache that outlives one snapshot.
struct EnumerationSession {
    has_com: bool,
    cache: SnapshotCache,
    /// UTF-16 scratch for `GetWindowTextW`, reused across windows and passes.
    title_buf: Vec<u16>,
}

fn run_enumeration_pass(session: &mut EnumerationSession) -> Vec<RunningWindow> {
    session.cache.begin_pass();
    let mut out = Vec::with_capacity(24);
    {
        let mut ctx = EnumCtx {
            self_pid: std::process::id(),
            has_com: session.has_com,
            // SAFETY: reading the current foreground window handle.
            foreground: unsafe { GetForegroundWindow() },
            cache: &mut session.cache,
            out: &mut out,
            title_buf: &mut session.title_buf,
        };
        // SAFETY: `EnumWindows` invokes `enum_proc` synchronously on this thread
        // while `ctx` stays alive.
        unsafe {
            EnumWindows(Some(enum_proc), std::ptr::from_mut(&mut ctx) as LPARAM);
        }
    }
    // Evicts every PID this pass did not observe, so exited and recycled PIDs
    // never answer a later snapshot.
    session.cache.end_pass();
    out
}

pub fn enumerate_windows() -> Vec<RunningWindow> {
    // SAFETY: COM initialization is per-thread. A caller's existing MTA can also use COM.
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _apartment = EnumerationApartment(hr.is_ok());
    let mut session = EnumerationSession {
        has_com: hr.is_ok() || hr == RPC_E_CHANGED_MODE,
        cache: SnapshotCache::new(),
        title_buf: Vec::new(),
    };
    run_enumeration_pass(&mut session)
}

/// A snapshot request: the worker replies with the enumeration result and then
/// parks again. `shutdown` is the teardown sentinel: the worker finishes the
/// batch it belongs to and exits instead of parking.
struct SnapshotRequest {
    reply: mpsc::Sender<WindowSnapshot>,
    wake: Option<(usize, u32)>,
    /// Oldest enumeration pass this request accepts. `None` always forces a fresh
    /// pass (window creation/activation follow-ups); `Some` lets a periodic scan
    /// reuse a pass another monitor's dock just triggered.
    max_age: Option<Duration>,
    shutdown: bool,
}

/// Takes every request already queued behind `first`, so docks on several
/// monitors that ask at the same moment share one enumeration pass.
fn drain_snapshot_batch<T>(first: T, queue: &mpsc::Receiver<T>) -> Vec<T> {
    let mut batch = vec![first];
    while let Ok(next) = queue.try_recv() {
        batch.push(next);
    }
    batch
}

/// Whether the previous pass (taken at `last_pass`) satisfies every request in
/// the batch. A single request without a `max_age` forces a fresh pass.
fn snapshot_pass_reusable(
    last_pass: Option<Instant>,
    now: Instant,
    mut max_ages: impl Iterator<Item = Option<Duration>>,
) -> bool {
    let Some(taken) = last_pass else {
        return false;
    };
    let age = now.saturating_duration_since(taken);
    max_ages.all(|max_age| max_age.is_some_and(|limit| age <= limit))
}

/// One in-flight request per dock, plus headroom, so no caller ever blocks.
const SNAPSHOT_QUEUE_DEPTH: usize = 8;

/// Request channel of the single parked enumeration thread, created on the first
/// snapshot and kept for the process lifetime.
static SNAPSHOT_WORKER: OnceLock<SyncSender<SnapshotRequest>> = OnceLock::new();
/// Join handle of the parked enumeration worker, taken by [`stop_snapshot_worker`].
static SNAPSHOT_WORKER_JOIN: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);
/// Set once teardown stopped the worker; later requests fall back to the retry
/// or synchronous path instead of parking a new thread.
static SNAPSHOT_WORKER_STOPPED: AtomicBool = AtomicBool::new(false);
static SNAPSHOT_QUEUE_FULL_LOGGED: OnceLock<()> = OnceLock::new();

fn snapshot_worker() -> Option<&'static SyncSender<SnapshotRequest>> {
    if SNAPSHOT_WORKER_STOPPED.load(Ordering::Acquire) {
        return None;
    }
    if let Some(worker) = SNAPSHOT_WORKER.get() {
        return Some(worker);
    }
    // A failed spawn is not memoized: the next request retries instead of
    // disabling snapshots for the rest of the session.
    let started = spawn_snapshot_worker()?;
    Some(SNAPSHOT_WORKER.get_or_init(|| started))
}

fn spawn_snapshot_worker() -> Option<SyncSender<SnapshotRequest>> {
    let (requests, queue) = mpsc::sync_channel(SNAPSHOT_QUEUE_DEPTH);
    match std::thread::Builder::new()
        .name("opentaskbar-window-enum".into())
        .spawn(move || snapshot_worker_main(queue))
    {
        Ok(handle) => {
            if let Ok(mut slot) = SNAPSHOT_WORKER_JOIN.lock() {
                *slot = Some(handle);
            }
            Some(requests)
        }
        Err(err) => {
            opentaskbar_core::log::warn(format!("Window enumeration worker failed: {err}"));
            None
        }
    }
}

/// The pass a batch receives: the previous one when every request accepts its
/// age, otherwise one fresh enumeration stored for later requests. Every
/// request of the batch gets a clone of the same handle.
fn pass_for_batch(
    last_pass: &mut Option<(Instant, WindowSnapshot)>,
    now: Instant,
    max_ages: impl Iterator<Item = Option<Duration>>,
    enumerate: impl FnOnce() -> Vec<RunningWindow>,
) -> Option<WindowSnapshot> {
    let reusable =
        snapshot_pass_reusable(last_pass.as_ref().map(|(taken, _)| *taken), now, max_ages);
    if !reusable {
        let windows = enumerate();
        *last_pass = Some((Instant::now(), Arc::new(windows)));
    }
    last_pass.as_ref().map(|(_, snapshot)| Arc::clone(snapshot))
}

/// Stops the parked enumeration worker and joins it within `timeout`.
/// Idempotent; afterwards snapshot requests are dropped and callers use their
/// retry or synchronous path. Returns whether the worker exited in time.
pub fn stop_snapshot_worker(timeout: Duration) -> bool {
    SNAPSHOT_WORKER_STOPPED.store(true, Ordering::Release);
    let deadline = Instant::now() + timeout;
    if let Some(worker) = SNAPSHOT_WORKER.get() {
        // The reply receiver is dropped: the sentinel's only effect is to make
        // the worker leave its park after the batch.
        let (reply, _) = mpsc::channel();
        let _queued = opentaskbar_core::threads::send_until_deadline(
            worker,
            SnapshotRequest {
                reply,
                wake: None,
                max_age: None,
                shutdown: true,
            },
            deadline,
        );
    }
    let handle = SNAPSHOT_WORKER_JOIN
        .lock()
        .ok()
        .and_then(|mut slot| slot.take());
    handle.is_none_or(|handle| {
        opentaskbar_core::threads::join_with_deadline(
            handle,
            deadline.saturating_duration_since(Instant::now()),
        )
    })
}

fn snapshot_worker_main(queue: mpsc::Receiver<SnapshotRequest>) {
    // One thread and one COM apartment for every snapshot this process takes;
    // the previous design paid a thread create/destroy plus
    // `CoInitializeEx`/`CoUninitialize` on each ~750 ms refresh.
    // SAFETY: COM initialization is per-thread and balanced by the guard.
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _apartment = EnumerationApartment(hr.is_ok());
    let mut session = EnumerationSession {
        has_com: hr.is_ok() || hr == RPC_E_CHANGED_MODE,
        cache: SnapshotCache::new(),
        title_buf: Vec::new(),
    };
    // The most recent pass, kept so periodic scans from several monitors' docks
    // within `max_age` of each other share one `EnumWindows` + PropertyStore walk.
    let mut last_pass: Option<(Instant, WindowSnapshot)> = None;
    // Parked on `recv()` between requests: no CPU, no stack churn.
    while let Ok(first) = queue.recv() {
        let batch = drain_snapshot_batch(first, &queue);
        let shutdown = batch.iter().any(|request| request.shutdown);
        let pass = pass_for_batch(
            &mut last_pass,
            Instant::now(),
            batch.iter().map(|request| request.max_age),
            || run_enumeration_pass(&mut session),
        );
        let Some(snapshot) = pass else {
            if shutdown {
                break;
            }
            continue;
        };
        for request in batch {
            if request.reply.send(Arc::clone(&snapshot)).is_ok()
                && let Some((hwnd, message)) = request.wake
            {
                // SAFETY: the message carries no pointers or owned data. If the
                // dock was destroyed, posting fails harmlessly; polling is the fallback.
                let _ = unsafe { PostMessageW(hwnd as HWND, message, 0, 0) };
            }
        }
        if shutdown {
            break;
        }
    }
}

/// Non-blocking snapshot: hands the request to the persistent enumeration thread
/// and delivers the result through `tx`. Callers (e.g. the dock's 800 ms
/// refresh) must never block the UI thread on `OpenProcess`/DWM/COM calls.
/// The synchronous [`enumerate_windows`] API is kept for callers that already
/// run off the UI thread. Always answered by a fresh enumeration pass.
pub fn enumerate_windows_async(tx: mpsc::Sender<WindowSnapshot>) {
    let _ = queue_snapshot(SnapshotRequest {
        reply: tx,
        wake: None,
        max_age: None,
        shutdown: false,
    });
}

/// Like `enumerate_windows_async`, but wakes the dock after delivering the reply.
/// The message is only a wake-up signal; the receiver owns the snapshot.
///
/// `max_age: None` forces a fresh pass; `Some(age)` accepts a pass taken at most
/// `age` ago (for example by another monitor's dock on the same refresh tick).
pub fn enumerate_windows_async_and_notify(
    tx: mpsc::Sender<WindowSnapshot>,
    hwnd: usize,
    message: u32,
    max_age: Option<Duration>,
) -> bool {
    queue_snapshot(SnapshotRequest {
        reply: tx,
        wake: Some((hwnd, message)),
        max_age,
        shutdown: false,
    })
}

fn queue_snapshot(request: SnapshotRequest) -> bool {
    let Some(worker) = snapshot_worker() else {
        // Without a worker thread the request is dropped, so the caller's
        // receiver reports `Disconnected` and retries on its next tick.
        return false;
    };
    let queued = worker.try_send(request).is_ok();
    if !queued && SNAPSHOT_QUEUE_FULL_LOGGED.set(()).is_ok() {
        opentaskbar_core::log::debug("Window snapshot request could not be queued; dropping it");
    }
    queued
}

/// Steam keeps hidden, titled VGUI frames around while its real UI (in
/// `steamwebhelper.exe`) is closed to the tray; relaunching Steam reopens it.
const STEAM_VGUI_HELPER_CLASS: &str = "vguiPopupWindow";

/// Finds a visible or hidden application window for an already verified process.
pub fn find_app_window(pid: u32) -> Option<usize> {
    find_app_windows(std::slice::from_ref(&pid))
        .first()
        .copied()
        .filter(|&hwnd| hwnd != 0)
}

/// Resolves several already verified processes in one enumeration pass instead
/// of one full `EnumWindows` walk per process.
///
/// Each entry matches what [`find_app_window`] returns for that pid alone: the
/// first visible eligible window, else the first hidden frame window with a
/// system menu. Unknown pids resolve to `0`.
pub fn find_app_windows(pids: &[u32]) -> Vec<usize> {
    if pids.is_empty() {
        return Vec::new();
    }
    struct Search<'a> {
        wanted: &'a [u32],
        visible: HashMap<u32, usize>,
        hidden: HashMap<u32, usize>,
    }

    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: EnumWindows invokes this callback synchronously while Search is alive.
        unsafe {
            let search = &mut *(lparam as *mut Search);
            let mut owner_pid = 0;
            GetWindowThreadProcessId(hwnd, &mut owner_pid);
            if !search.wanted.contains(&owner_pid)
                || GetWindowTextLengthW(hwnd) == 0
                || !has_app_window_style(hwnd)
                || is_cloaked(hwnd)
            {
                return 1;
            }
            if IsWindowVisible(hwnd) != 0 {
                // Keep the first visible window: `find_app_window` stops there.
                search.visible.entry(owner_pid).or_insert(hwnd as usize);
            } else if GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_SYSMENU != 0
                && !window_has_class(hwnd, STEAM_VGUI_HELPER_CLASS)
            {
                // Hidden fallback: only real frame windows. Framework helper
                // windows (Qt's `QTrayIconMessageWindow`, GDI+ hook windows,
                // Steam's VGUI popups) are titled and ownerless too, but
                // showing one surfaces a blank frame.
                search.hidden.entry(owner_pid).or_insert(hwnd as usize);
            }
            1
        }
    }

    let mut search = Search {
        wanted: pids,
        visible: HashMap::new(),
        hidden: HashMap::new(),
    };
    // SAFETY: The local Search outlives every synchronous callback.
    unsafe { EnumWindows(Some(visit), std::ptr::from_mut(&mut search) as LPARAM) };
    pids.iter()
        .map(|pid| {
            search
                .visible
                .get(pid)
                .or_else(|| search.hidden.get(pid))
                .copied()
                .unwrap_or(0)
        })
        .collect()
}

const SHELL_FLYOUT_EXES: [&str; 5] = [
    "startmenuexperiencehost.exe",
    "searchhost.exe",
    "searchapp.exe",
    "searchui.exe",
    "shellexperiencehost.exe",
];

#[must_use]
fn is_shell_flyout_exe(path: &str) -> bool {
    let name = crate::flyout_writer::exe_file_name(path)
        .trim()
        .to_ascii_lowercase();
    SHELL_FLYOUT_EXES.contains(&name.as_str())
}

fn is_shell_flyout_window(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let mut pid = 0u32;
    // SAFETY: querying the PID of a live foreground window handle.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid != 0 && process_image_path(pid).is_some_and(|path| is_shell_flyout_exe(&path))
}

/// True when the current foreground window belongs to a native Windows shell
/// flyout (Start, Search, or Quick Settings / ShellExperienceHost).
#[must_use]
pub fn is_shell_flyout_foreground() -> bool {
    // SAFETY: read-only foreground window query.
    unsafe { is_shell_flyout_window(GetForegroundWindow()) }
}

/// A successful Win32 request can precede the target thread's activation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Activation {
    Stale,
    Denied,
    Requested,
    Foreground,
}

// Elevated apps can accept system menu commands even when ShowWindowAsync
// is denied. Keep the wait short on the dock's input thread.
const WINDOW_COMMAND_TIMEOUT_MS: u32 = 100;

fn send_window_command(hwnd: HWND, command: u32) -> bool {
    // SAFETY: SC_RESTORE and SC_MINIMIZE have no pointer arguments. The return value reports
    // delivery, not the target's LRESULT (which is normally zero) or focus.
    unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_SYSCOMMAND,
            command as usize,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
            WINDOW_COMMAND_TIMEOUT_MS,
            std::ptr::null_mut(),
        ) != 0
    }
}

/// Fall back once after a rejected minimize. A closing app can hide its
/// window in the tray or destroy it between the two requests.
pub fn minimize_via_system_menu(hwnd: usize, pid: u32) {
    if !identity_matches(hwnd, pid) {
        return;
    }
    let target = hwnd as HWND;
    // SAFETY: the OS validates the handle on each read.
    if unsafe { IsWindowVisible(target) != 0 && IsIconic(target) == 0 }
        && !send_window_command(target, SC_MINIMIZE)
    {
        opentaskbar_core::log::warn(format!("Minimize request declined for {hwnd:#x}."));
    }
}

fn restore_minimized(
    async_accepted: bool,
    mut same_window: impl FnMut() -> bool,
    request_command: impl FnOnce() -> bool,
) -> Result<bool, Activation> {
    if async_accepted {
        return Ok(true);
    }
    if !same_window() {
        return Err(Activation::Stale);
    }
    let sent = request_command();
    // The app can exit while handling WM_SYSCOMMAND. The click was already
    // consumed: returning Stale here would let the dock launch it again.
    if !same_window() {
        return Err(Activation::Denied);
    }
    Ok(sent)
}

fn request_activation(hwnd: HWND, pid: u32) -> Activation {
    // SAFETY: HWNDs are opaque. Never join foreign input queues or replace
    // the focused child selected by the target application's message loop.
    unsafe {
        if hwnd.is_null() || IsWindow(hwnd) == 0 {
            return Activation::Stale;
        }
        let restoring = IsIconic(hwnd) != 0
            && match restore_minimized(
                ShowWindowAsync(hwnd, SW_RESTORE) != 0,
                || identity_matches(hwnd as usize, pid),
                || {
                    IsWindowVisible(hwnd) != 0
                        && IsIconic(hwnd) != 0
                        && send_window_command(hwnd, SC_RESTORE)
                },
            ) {
                Ok(requested) => requested,
                Err(outcome) => return outcome,
            };
        let accepted = SetForegroundWindow(hwnd) != 0;
        let foreground = GetForegroundWindow();
        if foreground == hwnd
            || (!foreground.is_null() && GetAncestor(foreground, GA_ROOTOWNER) == hwnd)
        {
            Activation::Foreground
        } else if accepted || restoring {
            Activation::Requested
        } else {
            opentaskbar_core::log::warn(format!(
                "Foreground request declined for {:#x}.",
                hwnd as usize
            ));
            Activation::Denied
        }
    }
}

pub fn activate_window(hwnd: usize) {
    let hwnd = hwnd as HWND;
    request_activation(hwnd, window_pid(hwnd));
}

/// A click can outlive the window snapshot used to resolve its target.
pub fn activate_window_verified(hwnd: usize, pid: u32) -> Activation {
    if identity_matches(hwnd, pid) {
        request_activation(hwnd as HWND, pid)
    } else {
        Activation::Stale
    }
}

/// Verifies that an HWND still belongs to the process captured in the snapshot. Without this,
/// a handle recycled between the 800 ms tracker refresh and the user's click can target an
/// unrelated application.
fn identity_matches(hwnd_val: usize, pid: u32) -> bool {
    if hwnd_val == 0 || pid == 0 || pid == std::process::id() {
        return false;
    }
    let mut current = 0u32;
    // SAFETY: querying the PID of an arbitrary handle is safe; the result is only compared.
    unsafe { GetWindowThreadProcessId(hwnd_val as HWND, &mut current) };
    current == pid
}

/// Checks whether a captured window still belongs to the expected process.
pub fn window_identity_matches(hwnd_val: usize, pid: u32) -> bool {
    identity_matches(hwnd_val, pid)
}

/// Requests a graceful close only when the HWND still belongs to the captured process.
pub fn close_window_verified(hwnd_val: usize, pid: u32) -> bool {
    request_window_close(hwnd_val, pid).is_ok()
}

#[derive(Debug)]
pub enum WindowCloseRequestError {
    StaleWindow,
    MessageRejected(u32),
}

/// Preserve the Win32 error so callers can distinguish a rejected message
/// (including UIPI access denial) from a stale window identity.
pub fn request_window_close(hwnd_val: usize, pid: u32) -> Result<(), WindowCloseRequestError> {
    if !identity_matches(hwnd_val, pid) {
        return Err(WindowCloseRequestError::StaleWindow);
    }
    // SAFETY: WM_CLOSE has no pointer parameters and is posted asynchronously
    // to the HWND whose process identity was just checked.
    if unsafe { PostMessageW(hwnd_val as HWND, WM_CLOSE, 0, 0) } == 0 {
        // SAFETY: read the thread's error immediately after PostMessageW.
        return Err(WindowCloseRequestError::MessageRejected(unsafe {
            windows_sys::Win32::Foundation::GetLastError()
        }));
    }
    Ok(())
}

fn process_image_path_from_handle(
    handle: windows_sys::Win32::Foundation::HANDLE,
) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: caller provides a live process handle opened with query access.
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) };
    (ok != 0 && len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
}

/// Validates and terminates a process through one retained handle so a PID reuse
/// between the image-path check and `TerminateProcess` cannot hit another process.
fn terminate_verified_with<H>(
    expected_exe: &str,
    identity_ok: impl FnOnce() -> bool,
    open_process: impl FnOnce() -> Option<H>,
    query_exe: impl FnOnce(&H) -> Option<String>,
    terminate: impl FnOnce(&H),
) -> bool {
    if expected_exe.is_empty() || !identity_ok() {
        return false;
    }
    let Some(handle) = open_process() else {
        return false;
    };
    if !query_exe(&handle).is_some_and(|path| path.eq_ignore_ascii_case(expected_exe)) {
        return false;
    }
    terminate(&handle);
    true
}

/// Terminates the captured process only when the HWND still belongs to it and the
/// same retained process handle still matches the expected executable path.
pub fn terminate_window_process_verified(hwnd_val: usize, pid: u32, expected_exe: &str) {
    struct OwnedProcessHandle(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for OwnedProcessHandle {
        fn drop(&mut self) {
            // SAFETY: handle is owned exclusively by this guard and non-null.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    let _ = terminate_verified_with(
        expected_exe,
        || identity_matches(hwnd_val, pid),
        || {
            // SAFETY: requests query + terminate on a single handle so the path check
            // and termination refer to the exact same kernel process object.
            let handle = unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
                    0,
                    pid,
                )
            };
            (!handle.is_null()).then_some(OwnedProcessHandle(handle))
        },
        |handle| process_image_path_from_handle(handle.0),
        |handle| {
            // SAFETY: `handle.0` was just verified to match `expected_exe`.
            unsafe {
                let _ = TerminateProcess(handle.0, 1);
            }
        },
    );
}

/// Requests a graceful close (`WM_CLOSE`) for a specific window.
pub fn close_window(hwnd_val: usize) -> bool {
    if hwnd_val == 0 {
        return false;
    }
    let hwnd = hwnd_val as HWND;
    // SAFETY: asynchronous `WM_CLOSE` message to a live window.
    unsafe { IsWindow(hwnd) != 0 && PostMessageW(hwnd, WM_CLOSE, 0, 0) != 0 }
}

/// Cycles forward or backward through an app's open windows (e.g. mouse wheel on dock icon).
pub fn cycle_windows(hwnds: &[usize], forward: bool) {
    if hwnds.is_empty() {
        return;
    }
    let fg = unsafe { GetForegroundWindow() as usize };
    let next = match hwnds.iter().position(|&h| h == fg) {
        Some(pos) => {
            if forward {
                hwnds[(pos + 1) % hwnds.len()]
            } else {
                hwnds[(pos + hwnds.len() - 1) % hwnds.len()]
            }
        }
        None => hwnds[0],
    };
    activate_window(next);
}

/// The window a dock click treats as active. `GetForegroundWindow` is briefly
/// NULL while activation moves between windows (seen right after restoring a
/// minimized window); the last known foreground app is still the active one then.
#[must_use]
pub const fn toggle_foreground(live: usize, last_known: usize) -> usize {
    if live == 0 { last_known } else { live }
}

/// A resolved user intent, independent of the animation preference.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WindowIntent {
    Activate { hwnd: usize, pid: u32 },
    Minimize { hwnd: usize, pid: u32 },
}

/// Resolve a live target once, using the same ordering for native and animated
/// dock clicks. No allocation is needed for the filtered window group.
pub fn resolve_window_intent(
    windows: &[(usize, u32)],
    last_foreground: usize,
) -> Option<WindowIntent> {
    let live = windows.iter().copied().filter(|&(hwnd, pid)| {
        identity_matches(hwnd, pid) && unsafe { IsWindowVisible(hwnd as HWND) != 0 }
    });
    let mut candidates = live.clone();
    let first = candidates.next()?;
    let live_fg = unsafe { GetForegroundWindow() as usize };
    let mut fg_pid = 0u32;
    if live_fg != 0 {
        // SAFETY: the PID output is local and Win32 validates the handle.
        unsafe { GetWindowThreadProcessId(live_fg as HWND, &raw mut fg_pid) };
    }
    let external = if fg_pid == std::process::id() {
        0
    } else {
        live_fg
    };
    let fg = toggle_foreground(external, last_foreground);
    let root = if fg == 0 {
        0
    } else {
        // SAFETY: Win32 validates the foreground handle.
        unsafe { GetAncestor(fg as HWND, GA_ROOTOWNER) as usize }
    };
    let matches_fg = |hwnd| hwnd == fg || hwnd == root;
    if candidates.next().is_none() {
        let (hwnd, pid) = first;
        return Some(
            if matches_fg(hwnd) && unsafe { IsIconic(hwnd as HWND) == 0 } {
                WindowIntent::Minimize { hwnd, pid }
            } else {
                WindowIntent::Activate { hwnd, pid }
            },
        );
    }
    let mut candidates = live;
    let target = candidates
        .find(|&(hwnd, _)| matches_fg(hwnd))
        .map(|_| candidates.next().unwrap_or(first))
        .unwrap_or(first);
    Some(WindowIntent::Activate {
        hwnd: target.0,
        pid: target.1,
    })
}

/// Execute an already resolved intent without selecting another window.
/// The boolean describes a handled live target, not confirmed foreground.
pub fn execute_window_intent(intent: WindowIntent) -> bool {
    match intent {
        WindowIntent::Activate { hwnd, pid } => {
            activate_window_verified(hwnd, pid) != Activation::Stale
        }
        WindowIntent::Minimize { hwnd, pid } => {
            if !identity_matches(hwnd, pid) {
                return false;
            }
            // SAFETY: the HWND/PID identity was checked immediately above.
            if unsafe { ShowWindowAsync(hwnd as HWND, SW_MINIMIZE) } == 0 {
                minimize_via_system_menu(hwnd, pid);
            }
            // A refused minimize must not turn this click into a new launch.
            true
        }
    }
}

/// Resolve and execute a dock click; false means no live target remains.
pub fn activate_or_toggle_verified(windows: &[(usize, u32)], last_foreground: usize) -> bool {
    resolve_window_intent(windows, last_foreground).is_some_and(execute_window_intent)
}

#[cfg(test)]
#[path = "../tests/unit/tracker_tests.rs"]
mod tests;
