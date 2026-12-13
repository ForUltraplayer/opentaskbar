//! Real `Shell_NotifyIcon` hosting for dock-pinned background apps.
//!
//! Unlike `TrayHost` this does **not** hide Explorer's `Shell_TrayWnd` — doing so from
//! a second process is fragile and can remove the whole system tray. Instead it hosts a
//! second icon for apps the user explicitly pinned to the dock, using our own hidden
//! message-only window and callback messages. Clicking that icon opens/focuses the app.
//!
//! The hosted set is *reconciled*, not static: pin/unpin changes add or remove individual
//! icons while the host thread keeps running, icons are refreshed after `TaskbarCreated`,
//! and icons whose target process has exited are deleted on the host thread's liveness
//! timer. Every Win32 call stays on the host thread; callers only update shared desired
//! state and post a message, so the dock UI thread never blocks.
// Legacy Win32/DirectComposition/GPUI FFI glue; new unsafe blocks must carry SAFETY comments.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![cfg(windows)]

use std::collections::HashSet;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, HWND_MESSAGE, IDI_APPLICATION, IMAGE_ICON, LR_SHARED, LoadIconW, LoadImageW,
    MSG, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SM_CXSMICON,
    SM_CYSMICON, SetTimer, TranslateMessage, WM_APP, WM_DESTROY, WM_LBUTTONUP, WM_TIMER, WM_USER,
    WNDCLASSEXW,
};

const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETVERSION: u32 = 4;
const NIF_MESSAGE: u32 = 0x1;
const NIF_ICON: u32 = 0x2;
const NIF_TIP: u32 = 0x4;
/// Shell notification events delivered in LOWORD(lParam) under version 4.
const NIN_SELECT: u32 = 0x400;
const NIN_KEYSELECT: u32 = 0x401;
/// Vista+ callback message format (event + icon id packed into LPARAM).
const NOTIFYICON_VERSION_4: u32 = 4;
const TRAY_MESSAGE: u32 = WM_APP + 0x60;
const RECONCILE_MESSAGE: u32 = WM_APP + 0x61;
const STOP_MESSAGE: u32 = WM_USER + 0x71;
const HOST_TIMER_ID: usize = 0x71;
const HOST_RECONCILE_INTERVAL_MS: u32 = 2_000;
const MAX_HOSTED_ICONS: usize = 16;

#[link(name = "shell32")]
unsafe extern "system" {
    fn Shell_NotifyIconW(message: u32, data: *const NotifyIconDataW) -> i32;
    fn ExtractIconW(instance: HANDLE, path: *const u16, index: u32) -> HANDLE;
}

/// Process snapshot (kernel32) used to detect that a targeted app exited.
#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

/// `PROCESS_QUERY_LIMITED_INFORMATION`: enough for `QueryFullProcessImageNameW`
/// on processes owned by other users/integrity levels in most cases.
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> HANDLE;
    fn Process32FirstW(snapshot: HANDLE, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: HANDLE, entry: *mut ProcessEntry32W) -> i32;
    fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> HANDLE;
    fn QueryFullProcessImageNameW(
        process: HANDLE,
        flags: u32,
        exe_file_name: *mut u16,
        size: *mut u32,
    ) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct NotifyIconDataW {
    cb_size: u32,
    hwnd: HWND,
    u_id: u32,
    u_flags: u32,
    u_callback_message: u32,
    h_icon: HANDLE,
    sz_tip: [u16; 128],
    dw_state: u32,
    dw_state_mask: u32,
    sz_info: [u16; 256],
    u_version: u32,
    sz_info_title: [u16; 64],
    dw_info_flags: u32,
    guid_item: Guid,
    h_balloon_icon: HANDLE,
}

impl Default for NotifyIconDataW {
    fn default() -> Self {
        // SAFETY: all fields are plain integers / handles / fixed arrays.
        unsafe { std::mem::zeroed() }
    }
}

#[derive(Clone)]
struct HostedIcon {
    id: u32,
    executable_path: String,
    icon: HANDLE,
    owns_icon: bool,
}

static HOST_HWND: AtomicUsize = AtomicUsize::new(0);
static HOST_STOP: AtomicBool = AtomicBool::new(false);
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
static HOST_JOIN: OnceLock<Mutex<Option<JoinHandle<()>>>> = OnceLock::new();
static DESIRED: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

use crate::win32_helpers::wide;

fn desired_paths() -> Vec<String> {
    DESIRED
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .map(|paths| paths.clone())
        .unwrap_or_default()
}

fn set_desired(icons: &[String]) {
    let normalized = normalize_desired(icons);
    if let Ok(mut paths) = DESIRED.get_or_init(|| Mutex::new(Vec::new())).lock() {
        *paths = normalized;
    }
}

fn post_to_host(message: u32) {
    let hwnd = HOST_HWND.load(Ordering::Acquire);
    if hwnd != 0 {
        // SAFETY: the stored handle belongs to our own host window while nonzero.
        unsafe {
            PostMessageW(hwnd as HWND, message, 0, 0);
        }
    }
}

/// Lowercased executable file name used by liveness matching.
pub(super) fn executable_file_lower(path: &str) -> String {
    std::path::Path::new(path.trim())
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// Trims, deduplicates (case-insensitively) and bounds the desired icon list.
pub(super) fn normalize_desired(icons: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(icons.len().min(MAX_HOSTED_ICONS));
    for path in icons {
        let path = path.trim();
        if path.is_empty()
            || out
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(path))
        {
            continue;
        }
        out.push(path.to_owned());
        if out.len() >= MAX_HOSTED_ICONS {
            break;
        }
    }
    out
}

/// Processes observed in one snapshot, keyed for liveness checks.
///
/// `exact_paths` holds lowercased full executable paths resolved via
/// `QueryFullProcessImageNameW`; `unresolved_names` holds lowercased file
/// names of wanted processes whose full path could not be read (access
/// denied, process exited mid-query). A file-name-only match against an
/// updated/moved app would keep a stale pin alive, so a resolved process
/// with the same file name in a different directory is definitive proof
/// that the pinned path is not the running one (see [`path_is_running`]).
#[derive(Default)]
pub(super) struct RunningProcesses {
    exact_paths: HashSet<String>,
    unresolved_names: HashSet<String>,
}

/// Lowercased full path with `/` normalized to `\`, for exact-path matching.
pub(super) fn executable_path_lower(path: &str) -> String {
    path.trim().replace('/', "\\").to_ascii_lowercase()
}

/// Whether a process running from exactly `path` was observed, falling back
/// to the file-name-only evidence only when no same-named process resolved
/// to a different directory.
pub(super) fn path_is_running(path: &str, running: &RunningProcesses) -> bool {
    if running.exact_paths.contains(&executable_path_lower(path)) {
        return true;
    }
    let file = executable_file_lower(path);
    if file.is_empty() {
        return false;
    }
    if running
        .exact_paths
        .iter()
        .any(|exact| executable_file_lower(exact) == file)
    {
        return false;
    }
    running.unresolved_names.contains(&file)
}

/// Pure reconciliation decision: `(remove, add, update)` executable paths.
/// Only pinned executables with a live process are hosted; an exited process
/// therefore produces a `remove` entry on the next reconcile tick.
pub(super) fn reconcile_plan(
    desired: &[String],
    hosted: &[String],
    running: &RunningProcesses,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let live: Vec<String> = normalize_desired(desired)
        .into_iter()
        .filter(|path| path_is_running(path, running))
        .collect();
    let current = normalize_desired(hosted);
    let remove: Vec<String> = current
        .iter()
        .filter(|path| !live.iter().any(|live| live.eq_ignore_ascii_case(path)))
        .cloned()
        .collect();
    let add: Vec<String> = live
        .iter()
        .filter(|path| !current.iter().any(|old| old.eq_ignore_ascii_case(path)))
        .cloned()
        .collect();
    let update: Vec<String> = live
        .iter()
        .filter(|path| current.iter().any(|old| old.eq_ignore_ascii_case(path)))
        .cloned()
        .collect();
    (remove, add, update)
}

/// Full executable path of one process, read with limited query rights.
/// Returns `None` when the handle or the query fails (access denied,
/// process already exited); callers keep the snapshot file name as a
/// fallback for that case only.
fn full_process_path(process_id: u32) -> Option<String> {
    unsafe {
        // SAFETY: limited-information query handle; closed before returning.
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id);
        if process.is_null() || (process as usize) == usize::MAX {
            return None;
        }
        let mut buffer = vec![0u16; 1024];
        let mut size = buffer.len() as u32;
        // SAFETY: buffer outlives the call and `size` bounds the write.
        let ok = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &raw mut size);
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
        let end = (size as usize).min(buffer.len());
        let text = String::from_utf16_lossy(&buffer[..end]);
        (!text.trim().is_empty()).then_some(text)
    }
}

/// Snapshot of the wanted processes, resolved to full paths where possible.
///
/// Returns `None` when the snapshot itself fails (`CreateToolhelp32Snapshot`
/// / `Process32FirstW`): that is "unknown", not "nothing is running", and
/// the caller must keep the current hosted set untouched for this tick
/// instead of mass-deleting every icon. Only processes whose snapshot file
/// name is in `wanted_names` are opened for their full path, so the common
/// case costs a handful of `OpenProcess` calls, not one per process.
fn running_processes(wanted_names: &HashSet<String>) -> Option<RunningProcesses> {
    let mut running = RunningProcesses::default();
    unsafe {
        // SAFETY: TH32CS_SNAPPROCESS takes no process id and returns a snapshot handle.
        let snapshot = CreateToolhelp32Snapshot(0x0000_0002, 0);
        if snapshot.is_null() || (snapshot as usize) == usize::MAX {
            return None;
        }
        let mut entry: ProcessEntry32W = std::mem::zeroed();
        entry.dw_size = size_of::<ProcessEntry32W>() as u32;
        if Process32FirstW(snapshot, &mut entry) == 0 {
            CloseHandle(snapshot);
            return None;
        }
        loop {
            let end = entry
                .sz_exe_file
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(entry.sz_exe_file.len());
            let name = String::from_utf16_lossy(&entry.sz_exe_file[..end]).to_ascii_lowercase();
            if !name.is_empty() && wanted_names.contains(&name) {
                match full_process_path(entry.th32_process_id) {
                    Some(full) => {
                        running.exact_paths.insert(executable_path_lower(&full));
                    }
                    None => {
                        running.unresolved_names.insert(name);
                    }
                }
            }
            if Process32NextW(snapshot, &mut entry) == 0 {
                break;
            }
        }
        CloseHandle(snapshot);
    }
    Some(running)
}

fn fill_tip(data: &mut NotifyIconDataW, path: &str) {
    let name = std::path::Path::new(path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .unwrap_or(path);
    let tip = wide(name);
    let copy = tip.len().min(data.sz_tip.len() - 1);
    data.sz_tip[..copy].copy_from_slice(&tip[..copy]);
}

fn notify_data(hwnd: HWND, id: u32, icon: &HostedIcon) -> NotifyIconDataW {
    let mut data = NotifyIconDataW {
        cb_size: size_of::<NotifyIconDataW>() as u32,
        hwnd,
        u_id: id,
        u_flags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        u_callback_message: TRAY_MESSAGE,
        h_icon: icon.icon,
        ..Default::default()
    };
    fill_tip(&mut data, &icon.executable_path);
    data
}

fn set_notify_version(hwnd: HWND, id: u32) {
    let data = NotifyIconDataW {
        cb_size: size_of::<NotifyIconDataW>() as u32,
        hwnd,
        u_id: id,
        u_version: NOTIFYICON_VERSION_4,
        ..Default::default()
    };
    // SAFETY: `data` is a correctly sized NOTIFYICONDATAW on the host thread.
    unsafe {
        Shell_NotifyIconW(NIM_SETVERSION, &data);
    }
}

fn delete_native_icon(hwnd: HWND, id: u32) {
    let data = NotifyIconDataW {
        cb_size: size_of::<NotifyIconDataW>() as u32,
        hwnd,
        u_id: id,
        ..Default::default()
    };
    // SAFETY: `data` is a correctly sized NOTIFYICONDATAW on the host thread.
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

fn register_native_icon(hwnd: HWND, message: u32, icon: &HostedIcon) -> bool {
    let data = notify_data(hwnd, icon.id, icon);
    // SAFETY: `data` is a correctly sized NOTIFYICONDATAW on the host thread.
    let ok = unsafe { Shell_NotifyIconW(message, &data) } != 0;
    if ok {
        set_notify_version(hwnd, icon.id);
    }
    ok
}

/// Extracts an icon from the target executable, falling back to this module's embedded
/// resource ID `1` or the system `IDI_APPLICATION` icon. Returns `(handle, owns_icon)`.
fn resolve_tray_icon(path_wide: &[u16]) -> (HANDLE, bool) {
    unsafe {
        let raw_icon = ExtractIconW(std::ptr::null_mut(), path_wide.as_ptr(), 0);
        // ExtractIconW returns 0 (no icon) or 1 (not an executable/DLL/ICO) on failure.
        if (raw_icon as usize) > 1 {
            return (raw_icon, true);
        }

        let module = GetModuleHandleW(std::ptr::null());
        if !module.is_null() {
            let cx = GetSystemMetrics(SM_CXSMICON);
            let cy = GetSystemMetrics(SM_CYSMICON);
            let embedded = LoadImageW(
                module,
                std::ptr::without_provenance::<u16>(1),
                IMAGE_ICON,
                cx,
                cy,
                LR_SHARED,
            );
            if !embedded.is_null() {
                return (embedded, false);
            }
        }

        let default_icon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        if !default_icon.is_null() {
            return (default_icon, false);
        }

        (std::ptr::null_mut(), false)
    }
}

/// Applies the desired icon set on the host thread (never called from the UI thread).
fn reconcile_on_host_thread(hwnd: HWND) {
    let desired = desired_paths();
    let hosted: Vec<String> = ICONS.with(|icons| {
        icons
            .borrow()
            .iter()
            .map(|icon| icon.executable_path.clone())
            .collect()
    });
    // A failed snapshot means "unknown", never "nothing is running": keep
    // the hosted set untouched this tick rather than deleting every icon.
    let wanted_names: HashSet<String> = desired
        .iter()
        .chain(hosted.iter())
        .map(|path| executable_file_lower(path))
        .filter(|name| !name.is_empty())
        .collect();
    let Some(running) = running_processes(&wanted_names) else {
        return;
    };
    let (remove, add, update) = reconcile_plan(&desired, &hosted, &running);

    ICONS.with(|icons| {
        let mut icons = icons.borrow_mut();
        for path in remove {
            let Some(index) = icons
                .iter()
                .position(|icon| icon.executable_path.eq_ignore_ascii_case(&path))
            else {
                continue;
            };
            let icon = icons.remove(index);
            delete_native_icon(hwnd, icon.id);
            if icon.owns_icon && !icon.icon.is_null() {
                // SAFETY: this handle was returned by ExtractIconW and we own it.
                unsafe { DestroyIcon(icon.icon) };
            }
        }
        for path in add {
            if icons.len() >= MAX_HOSTED_ICONS {
                break;
            }
            let Some(id) =
                (1..=MAX_HOSTED_ICONS as u32).find(|id| !icons.iter().any(|icon| icon.id == *id))
            else {
                break;
            };
            let path_wide = wide(&path);
            let (icon, owns_icon) = resolve_tray_icon(&path_wide);
            let hosted_icon = HostedIcon {
                id,
                executable_path: path.clone(),
                icon,
                owns_icon,
            };
            let mut data = notify_data(hwnd, id, &hosted_icon);
            // A missing icon is still hosted with NIF_MESSAGE | NIF_TIP.
            if icon.is_null() {
                data.u_flags &= !NIF_ICON;
            }
            // SAFETY: `data` is a correctly sized NOTIFYICONDATAW on the host thread.
            if unsafe { Shell_NotifyIconW(NIM_ADD, &data) } != 0 {
                set_notify_version(hwnd, id);
                if let Some(icon) = icons.iter_mut().find(|icon| icon.id == id) {
                    *icon = hosted_icon;
                } else {
                    icons.push(hosted_icon);
                }
            } else if owns_icon && !icon.is_null() {
                // SAFETY: this handle was returned by ExtractIconW and we own it.
                unsafe { DestroyIcon(icon) };
            }
        }
        for path in update {
            if let Some(icon) = icons
                .iter_mut()
                .find(|icon| icon.executable_path.eq_ignore_ascii_case(&path))
            {
                register_native_icon(hwnd, NIM_MODIFY, icon);
            }
        }
    });
}

/// Explorer restarts its tray on `TaskbarCreated`: all icons must be re-added.
fn readd_after_taskbar_created(hwnd: HWND) {
    ICONS.with(|icons| {
        for icon in icons.borrow_mut().iter_mut() {
            register_native_icon(hwnd, NIM_ADD, icon);
        }
    });
}

unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        STOP_MESSAGE => {
            // SAFETY: standard message-loop termination.
            unsafe { PostQuitMessage(0) };
            0
        }
        TRAY_MESSAGE => {
            // NOTIFYICON_VERSION_4: LOWORD(lParam) is the event and HIWORD(lParam) is the
            // icon id; WPARAM holds cursor coordinates, not the id.
            let raw = lparam as usize;
            let event = (raw & 0xffff) as u32;
            let id = ((raw >> 16) & 0xffff) as u32;
            if event == WM_LBUTTONUP || event == NIN_SELECT || event == NIN_KEYSELECT {
                let target = ICONS.with(|icons| {
                    icons
                        .borrow()
                        .iter()
                        .find(|icon| icon.id == id)
                        .map(|icon| icon.executable_path.clone())
                });
                if let Some(path) = target {
                    crate::pins::launch(path);
                }
            }
            0
        }
        RECONCILE_MESSAGE => {
            reconcile_on_host_thread(hwnd);
            0
        }
        WM_TIMER if wparam == HOST_TIMER_ID => {
            reconcile_on_host_thread(hwnd);
            0
        }
        WM_DESTROY => {
            // SAFETY: `hwnd` is the window being destroyed on its own thread.
            unsafe {
                let icons = ICONS.with(|icons| std::mem::take(&mut *icons.borrow_mut()));
                for icon in icons {
                    delete_native_icon(hwnd, icon.id);
                    if icon.owns_icon && !icon.icon.is_null() {
                        DestroyIcon(icon.icon);
                    }
                }
            }
            0
        }
        message if message != 0 && message == TASKBAR_CREATED_MSG.load(Ordering::Acquire) => {
            readd_after_taskbar_created(hwnd);
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

thread_local! {
    static ICONS: std::cell::RefCell<Vec<HostedIcon>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn run() {
    unsafe {
        let class_name = wide("OpenTaskBarTrayIconHost");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(host_wnd_proc),
            hInstance: std::ptr::null_mut(),
            lpszClassName: class_name.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassExW(&wc);
        TASKBAR_CREATED_MSG.store(
            RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            Ordering::Release,
        );
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        if hwnd.is_null() {
            HOST_HWND.store(0, Ordering::Release);
            return;
        }
        HOST_HWND.store(hwnd as usize, Ordering::Release);
        SetTimer(hwnd, HOST_TIMER_ID, HOST_RECONCILE_INTERVAL_MS, None);
        if HOST_STOP.load(Ordering::Acquire) {
            HOST_HWND.store(0, Ordering::Release);
            DestroyWindow(hwnd);
            return;
        }
        reconcile_on_host_thread(hwnd);

        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        HOST_HWND.store(0, Ordering::Release);
        DestroyWindow(hwnd);
    }
}

/// Starts hosting `icons` (executable paths / canonical pin keys).
///
/// The first call spawns the hidden host thread. Later calls only update the
/// desired set and post a reconcile message, so pin changes never restart the
/// host or block the calling UI thread. Returns true when the host is starting
/// or already running.
pub fn start(icons: &[String]) -> bool {
    set_desired(icons);
    HOST_STOP.store(false, Ordering::Release);
    if HOST_HWND.load(Ordering::Acquire) != 0 {
        post_to_host(RECONCILE_MESSAGE);
        return true;
    }
    let Ok(handle) = std::thread::Builder::new()
        .name("ot-tray-icons".to_owned())
        .spawn(run)
    else {
        return false;
    };
    let Some(mut slot) = HOST_JOIN.get_or_init(|| Mutex::new(None)).lock().ok() else {
        return false;
    };
    *slot = Some(handle);
    true
}

/// Reconciles the live hosted icon set against a new set of pin keys.
pub fn reconcile(icons: &[String]) {
    set_desired(icons);
    if HOST_HWND.load(Ordering::Acquire) != 0 {
        post_to_host(RECONCILE_MESSAGE);
    }
}

pub fn stop() {
    HOST_STOP.store(true, Ordering::Release);
    if let Ok(mut paths) = DESIRED.get_or_init(|| Mutex::new(Vec::new())).lock() {
        paths.clear();
    }
    let hwnd = HOST_HWND.load(Ordering::Acquire);
    if hwnd != 0 {
        // SAFETY: the stored handle belongs to the host window while nonzero.
        unsafe {
            PostMessageW(hwnd as HWND, STOP_MESSAGE, 0, 0);
        }
    }
    if let Some(join) = HOST_JOIN
        .get()
        .and_then(|mutex| mutex.lock().ok())
        .and_then(|mut guard| guard.take())
    {
        let _ = join.join();
    }
}

pub fn is_running() -> bool {
    HOST_HWND.load(Ordering::Acquire) != 0
}

#[cfg(test)]
#[path = "../tests/unit/tray_icon_host_tests.rs"]
mod tests;
