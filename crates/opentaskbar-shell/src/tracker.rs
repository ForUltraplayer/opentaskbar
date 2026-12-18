//! Win32 running-window enumeration with DWM cloaked filtering and activation helpers.
#![allow(clippy::borrow_as_ptr)] // windows-rs out-params intentionally take `&mut`/`&` receivers
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)] // best-effort filesystem/registration cleanup
#![allow(clippy::undocumented_unsafe_blocks)] // legacy Win32 wrappers; new unsafe blocks must carry SAFETY comments

use std::collections::HashMap;
use std::mem::size_of;
use std::sync::OnceLock;
use std::sync::mpsc::{self, SyncSender};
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
    AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SetActiveWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GA_ROOT, GA_ROOTOWNER, GUITHREADINFO, GW_OWNER, GWL_EXSTYLE,
    GWL_STYLE, GetAncestor, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindow,
    GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindow, IsWindowVisible, PostMessageW, SW_MINIMIZE, SW_RESTORE, SetForegroundWindow,
    ShowWindow, WM_CLOSE, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_SYSMENU,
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

#[derive(Clone, Debug)]
pub struct RunningWindow {
    pub hwnd: usize,
    pub pid: u32,
    pub title: String,
    /// Image of the hosted app, or of the owner for an ordinary window.
    pub exe_path: String,
    /// Shell or process AppUserModelID, empty when neither provides an identity.
    pub aumid: String,
    pub is_foreground: bool,
}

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

#[derive(Default)]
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
}

struct WindowIdEntry {
    pid: u32,
    aumid: String,
    pass: u64,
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
    /// The AUMID of a window in this pass: its property store, else what an
    /// earlier pass resolved, else the hosting process's AUMID.
    fn resolve_window_aumid(
        &mut self,
        hwnd: usize,
        pid: u32,
        property: Option<String>,
        process: String,
    ) -> String {
        let memo = self
            .window_ids
            .get(&hwnd)
            .map(|entry| (entry.pid, entry.aumid.as_str()));
        let aumid = merge_aumid(property, memo, pid).unwrap_or(process);
        if !aumid.is_empty() {
            let entry = WindowIdEntry {
                pid,
                aumid: aumid.clone(),
                pass: self.pass,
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

fn hosted_process_info(
    hwnd: HWND,
    frame_pid: u32,
    has_com: bool,
    window_id: Option<&str>,
    cache: &mut SnapshotCache,
) -> Option<ProcessInfo> {
    struct Children {
        frame_pid: u32,
        entries: Vec<(bool, u32, HWND)>,
    }

    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: EnumChildWindows calls this synchronously with a live Children.
        unsafe {
            let children = &mut *(lparam as *mut Children);
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != 0 && pid != children.frame_pid {
                children.entries.push((
                    window_has_class(hwnd, "Windows.UI.Core.CoreWindow"),
                    pid,
                    hwnd,
                ));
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
    children.entries.sort_by_key(|&(is_core, _, _)| !is_core);
    let mut seen = std::collections::HashSet::new();
    let mut best = None;
    for (is_core, pid, child_hwnd) in children.entries {
        if !seen.insert(pid) {
            continue;
        }
        let mut info = cached_process_info(cache, pid, child_hwnd).unwrap_or_default();
        if info.aumid.is_empty()
            && has_com
            && let Some(child_id) = window_aumid(child_hwnd)
        {
            info.aumid = child_id;
        }
        let has_aumid = !info.aumid.is_empty();
        if !has_aumid && info.exe_path.is_empty() {
            continue;
        }
        let matches_window = window_id.is_some_and(|id| id.eq_ignore_ascii_case(&info.aumid));
        let rank = (matches_window, has_aumid, is_core);
        if best.as_ref().is_none_or(|(previous, _)| rank > *previous) {
            best = Some((rank, info));
        }
    }
    best.map(|(_, info)| info)
}

fn window_title(hwnd: HWND) -> String {
    // SAFETY: reading window title into buffer.
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if copied <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..copied as usize])
        }
    }
}

fn is_shell_noise(exe_path: &str) -> bool {
    let lower = exe_path.to_lowercase();
    lower.ends_with(r"\textinputhost.exe")
        || lower.ends_with(r"\shellexperiencehost.exe")
        || lower.ends_with(r"\searchhost.exe")
        || lower.ends_with(r"\startmenuexperiencehost.exe")
        || lower.ends_with(r"\lockapp.exe")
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
        // exception) and hidden immersive frames.
        let cloak = cloak_state(hwnd);
        if !crate::window_rules::has_taskbar_button_for_hwnd(hwnd as usize, cloak) {
            return 1;
        }
        let title = window_title(hwnd);
        if title.is_empty() {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == ctx.self_pid {
            return 1;
        }
        let property_id = ctx.has_com.then(|| window_aumid(hwnd)).flatten();
        let owner = cached_process_info(&mut *ctx.cache, pid, hwnd).unwrap_or_default();
        if is_shell_noise(&owner.exe_path) {
            return 1;
        }
        let is_frame = window_has_class(hwnd, "ApplicationFrameWindow")
            || std::path::Path::new(&owner.exe_path)
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case("ApplicationFrameHost.exe"));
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
        let aumid = ctx
            .cache
            .resolve_window_aumid(hwnd as usize, pid, property_id, info.aumid);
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
            title,
            exe_path: info.exe_path,
            aumid,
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
    };
    run_enumeration_pass(&mut session)
}

/// A snapshot request: the worker replies with the enumeration result and then
/// parks again.
struct SnapshotRequest {
    reply: mpsc::Sender<Vec<RunningWindow>>,
    wake: Option<(usize, u32)>,
    /// Oldest enumeration pass this request accepts. `None` always forces a fresh
    /// pass (window creation/activation follow-ups); `Some` lets a periodic scan
    /// reuse a pass another monitor's dock just triggered.
    max_age: Option<Duration>,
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
static SNAPSHOT_QUEUE_FULL_LOGGED: OnceLock<()> = OnceLock::new();

fn snapshot_worker() -> Option<&'static SyncSender<SnapshotRequest>> {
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
        Ok(_) => Some(requests),
        Err(err) => {
            opentaskbar_core::log::warn(format!("Window enumeration worker failed: {err}"));
            None
        }
    }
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
    };
    // The most recent pass, kept so periodic scans from several monitors' docks
    // within `max_age` of each other share one `EnumWindows` + PropertyStore walk.
    let mut last_pass: Option<(Instant, Vec<RunningWindow>)> = None;
    // Parked on `recv()` between requests: no CPU, no stack churn.
    while let Ok(first) = queue.recv() {
        let batch = drain_snapshot_batch(first, &queue);
        let reusable = snapshot_pass_reusable(
            last_pass.as_ref().map(|(taken, _)| *taken),
            Instant::now(),
            batch.iter().map(|request| request.max_age),
        );
        if !reusable {
            let snapshot = run_enumeration_pass(&mut session);
            last_pass = Some((Instant::now(), snapshot));
        }
        let Some((_, snapshot)) = &last_pass else {
            continue;
        };
        for request in batch {
            if request.reply.send(snapshot.clone()).is_ok()
                && let Some((hwnd, message)) = request.wake
            {
                // SAFETY: the message carries no pointers or owned data. If the
                // dock was destroyed, posting fails harmlessly; polling is the fallback.
                let _ = unsafe { PostMessageW(hwnd as HWND, message, 0, 0) };
            }
        }
    }
}

/// Non-blocking snapshot: hands the request to the persistent enumeration thread
/// and delivers the result through `tx`. Callers (e.g. the dock's 800 ms
/// refresh) must never block the UI thread on `OpenProcess`/DWM/COM calls.
/// The synchronous [`enumerate_windows`] API is kept for callers that already
/// run off the UI thread. Always answered by a fresh enumeration pass.
pub fn enumerate_windows_async(tx: mpsc::Sender<Vec<RunningWindow>>) {
    let _ = queue_snapshot(SnapshotRequest {
        reply: tx,
        wake: None,
        max_age: None,
    });
}

/// Like `enumerate_windows_async`, but wakes the dock after delivering the reply.
/// The message is only a wake-up signal; the receiver owns the snapshot.
///
/// `max_age: None` forces a fresh pass; `Some(age)` accepts a pass taken at most
/// `age` ago (for example by another monitor's dock on the same refresh tick).
pub fn enumerate_windows_async_and_notify(
    tx: mpsc::Sender<Vec<RunningWindow>>,
    hwnd: usize,
    message: u32,
    max_age: Option<Duration>,
) -> bool {
    queue_snapshot(SnapshotRequest {
        reply: tx,
        wake: Some((hwnd, message)),
        max_age,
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
    struct Search {
        pid: u32,
        hwnd: Option<usize>,
    }

    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: EnumWindows invokes this callback synchronously while Search is alive.
        unsafe {
            let search = &mut *(lparam as *mut Search);
            let mut owner_pid = 0;
            GetWindowThreadProcessId(hwnd, &mut owner_pid);
            if owner_pid != search.pid
                || GetWindowTextLengthW(hwnd) == 0
                || !has_app_window_style(hwnd)
                || is_cloaked(hwnd)
            {
                return 1;
            }
            if IsWindowVisible(hwnd) != 0 {
                search.hwnd = Some(hwnd as usize);
                return 0;
            }
            // Hidden fallback: only real frame windows. Framework helper windows
            // (Qt's `QTrayIconMessageWindow`, GDI+ hook windows, Steam's VGUI
            // popups) are titled and ownerless too, but showing one surfaces a
            // blank frame.
            if GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_SYSMENU != 0
                && !window_has_class(hwnd, STEAM_VGUI_HELPER_CLASS)
            {
                search.hwnd.get_or_insert(hwnd as usize);
            }
            1
        }
    }

    let mut search = Search { pid, hwnd: None };
    // SAFETY: The local Search outlives every synchronous callback.
    unsafe { EnumWindows(Some(visit), std::ptr::from_mut(&mut search) as LPARAM) };
    search.hwnd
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

/// Activates and restores a specific window within Windows foreground restrictions.
pub fn activate_window(hwnd_val: usize) {
    if hwnd_val == 0 {
        return;
    }
    let hwnd = hwnd_val as HWND;
    // SAFETY: standard Win32 activation calls on a live window handle.
    unsafe {
        if IsWindow(hwnd) == 0 {
            return;
        }
        let before = gui_input_state();
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        let initial_set = SetForegroundWindow(hwnd) != 0;
        let foreground = GetForegroundWindow();
        let after_set = gui_input_state();
        let target_foreground = foreground == hwnd
            || (!foreground.is_null() && GetAncestor(foreground, GA_ROOTOWNER) == hwnd);
        let mut attached = None;
        let mut previous_focus = None;
        // A foreground window can still have no keyboard focus. Preserve an
        // existing focused control, including controls in an owned dialog.
        if target_foreground
            && let Some(state) = after_set
            && !focus_in_window(state.focus, foreground)
        {
            let current_thread = GetCurrentThreadId();
            let target_thread = state.thread;
            let joined = target_thread != 0
                && target_thread != current_thread
                && AttachThreadInput(current_thread, target_thread, 1) != 0;
            attached = Some(joined);
            if (target_thread == current_thread || joined) && GetForegroundWindow() == foreground {
                // Recheck after joining because input state is shared while attached.
                if let Some(info) = gui_input_state()
                    && info.thread == target_thread
                    && !focus_in_window(info.focus, foreground)
                {
                    let active = if focus_in_window(info.active, foreground) {
                        info.active
                    } else {
                        let _ = SetActiveWindow(foreground);
                        foreground as usize
                    };
                    if GetForegroundWindow() == foreground
                        && gui_input_state().is_some_and(|s| {
                            s.thread == target_thread && !focus_in_window(s.focus, foreground)
                        })
                    {
                        previous_focus = Some(SetFocus(active as HWND) as usize);
                    }
                }
            }
            if joined {
                let _ = AttachThreadInput(current_thread, target_thread, 0);
            }
        }
        let final_fg = GetForegroundWindow();
        log_activation_result(
            hwnd_val,
            initial_set,
            before,
            after_set,
            gui_input_state(),
            attached,
            previous_focus,
        );
        if !target_foreground {
            opentaskbar_core::log::warn(format!(
                "activate_window could not foreground {hwnd_val:#x} (fg={:#x}).",
                final_fg as usize
            ));
        }
    }
}

/// A click may outlive its window snapshot. Verify ownership immediately before activation.
pub fn activate_window_verified(hwnd: usize, pid: u32) -> bool {
    if !identity_matches(hwnd, pid) {
        return false;
    }
    activate_window(hwnd);
    // SAFETY: these queries accept a window that may have been destroyed.
    unsafe {
        let foreground = GetForegroundWindow();
        foreground as usize == hwnd
            || (!foreground.is_null() && GetAncestor(foreground, GA_ROOTOWNER) as usize == hwnd)
    }
}

#[derive(Clone, Copy)]
struct GuiInputState {
    foreground: usize,
    thread: u32,
    active: usize,
    focus: usize,
    capture: usize,
}

fn gui_input_state() -> Option<GuiInputState> {
    // SAFETY: the initialized structure has the documented size and lives
    // through the call. Windows may return transient handles during activation.
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.is_null() {
            return None;
        }
        let thread = GetWindowThreadProcessId(foreground, std::ptr::null_mut());
        if thread == 0 {
            return None;
        }
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(thread, &mut info) == 0 || GetForegroundWindow() != foreground {
            return None;
        }
        Some(GuiInputState {
            foreground: foreground as usize,
            thread,
            active: info.hwndActive as usize,
            focus: info.hwndFocus as usize,
            capture: info.hwndCapture as usize,
        })
    }
}

fn focus_in_window(window: usize, foreground: HWND) -> bool {
    // SAFETY: GetAncestor validates the queried handle.
    window != 0
        && (window == foreground as usize
            || unsafe { GetAncestor(window as HWND, GA_ROOT) == foreground })
}

fn log_activation_result(
    hwnd: usize,
    set: bool,
    before: Option<GuiInputState>,
    after_set: Option<GuiInputState>,
    after: Option<GuiInputState>,
    attached: Option<bool>,
    previous_focus: Option<usize>,
) {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *TRACE.get_or_init(|| {
        std::env::var("OPENTASKBAR_INPUT_TRACE").is_ok_and(|value| {
            let value = value.trim();
            !value.is_empty() && value != "0"
        })
    }) {
        let describe = |state: Option<GuiInputState>| {
            state.map_or_else(
                || "unavailable".to_owned(),
                |s| {
                    format!(
                        "fg={:#x},thread={},active={:#x},focus={:#x},capture={:#x}",
                        s.foreground, s.thread, s.active, s.focus, s.capture
                    )
                },
            )
        };
        opentaskbar_core::log::event(
            "WindowActivation",
            &[
                ("hwnd", format!("{hwnd:#x}")),
                ("set_foreground", set.to_string()),
                ("before", describe(before)),
                ("after_set", describe(after_set)),
                ("after", describe(after)),
                ("attach", format!("{attached:?}")),
                ("previous_focus", format!("{previous_focus:?}")),
            ],
        );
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

/// Terminates the captured process only when the HWND still belongs to it and its image path
/// still matches the app represented by the dock button.
pub fn terminate_window_process_verified(hwnd_val: usize, pid: u32, expected_exe: &str) {
    if !identity_matches(hwnd_val, pid) {
        return;
    }
    if expected_exe.is_empty()
        || !process_image_path(pid).is_some_and(|path| path.eq_ignore_ascii_case(expected_exe))
    {
        return;
    }
    // SAFETY: verified PID; only this process handle is opened and closed.
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !handle.is_null() {
            let _ = TerminateProcess(handle, 1);
            CloseHandle(handle);
        }
    }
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

/// Cycles or toggles activation for a group of windows belonging to one app, dropping windows
/// whose HWND was recycled into a different process since the snapshot was captured.
/// Returns `true` if a live window was activated/toggled, or `false` if all HWNDs were stale
/// (so the caller can launch a fresh instance instead of doing nothing, fixing issue #173).
/// `last_foreground` stands in for a NULL foreground (see [`toggle_foreground`]);
/// pass 0 when no such history exists.
pub fn activate_or_toggle_verified(windows: &[(usize, u32)], last_foreground: usize) -> bool {
    let live: Vec<usize> = windows
        .iter()
        .filter(|(hwnd, pid)| {
            let handle = *hwnd as HWND;
            identity_matches(*hwnd, *pid)
                && unsafe { IsWindow(handle) != 0 && IsWindowVisible(handle) != 0 }
        })
        .map(|(hwnd, _)| *hwnd)
        .collect();
    if live.is_empty() {
        return false;
    }
    let live_fg = unsafe { GetForegroundWindow() as usize };
    let external_live_fg = if live_fg != 0 {
        let mut fg_pid = 0u32;
        // SAFETY: Win32 validates the handle and writes into a local PID.
        let thread = unsafe { GetWindowThreadProcessId(live_fg as HWND, &raw mut fg_pid) };
        if thread != 0 && fg_pid == std::process::id() {
            0
        } else {
            live_fg
        }
    } else {
        0
    };
    let fg = toggle_foreground(external_live_fg, last_foreground);
    if live.len() == 1 {
        let hwnd = live[0] as HWND;
        let fg_root_owner = if fg != 0 {
            // SAFETY: Win32 validates the handle and returns a window handle or null.
            unsafe { GetAncestor(fg as HWND, GA_ROOTOWNER) as usize }
        } else {
            0
        };
        if (fg == live[0] || fg_root_owner == live[0]) && unsafe { IsIconic(hwnd) } == 0 {
            unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
        } else {
            activate_window(live[0]);
        }
        return true;
    }
    cycle_windows(&live, true);
    true
}

#[cfg(test)]
#[path = "../tests/unit/tracker_tests.rs"]
mod tests;
