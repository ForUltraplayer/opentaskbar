#![allow(clippy::borrow_as_ptr)]
#![allow(clippy::redundant_closure_for_method_calls)]
use std::cell::RefCell;
use std::ffi::OsString;
use std::fs;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use opentaskbar_core::log;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_Programs, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
};
use windows::core::w;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_CANCELLED, GetLastError, RECT, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{
    GetProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_HMONITOR, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    SHELLEXECUTEINFOW_0, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, DispatchMessageW, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE,
    EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MOVESIZESTART, EnumWindows, GA_ROOT,
    GUI_INMOVESIZE, GUITHREADINFO, GW_OWNER, GWL_EXSTYLE, GetAncestor, GetForegroundWindow,
    GetGUIThreadInfo, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId,
    IsIconic, IsWindow, IsWindowVisible, IsZoomed, MSG, MsgWaitForMultipleObjects, OBJID_WINDOW,
    PM_NOREMOVE, PM_REMOVE, PeekMessageW, QS_ALLINPUT, SW_SHOWNORMAL, SWP_ASYNCWINDOWPOS,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, TranslateMessage,
    WINEVENT_OUTOFCONTEXT, WM_USER, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use super::{
    APPS_FOLDER_PREFIX, EXPLORER_AUMID, PKEY_APPUSERMODEL_ID, apps_folder_id, is_apps_folder_app,
    is_packaged_aumid, read_prop_string, resolve_shortcut, resolve_windowsapps_aumid,
};

pub fn launch(target: String) {
    launch_impl(move || target, false, None, None);
}

pub fn launch_elevated(target: String) {
    launch_impl(move || target, true, None, None);
}

pub fn launch_with_args(target: String, args: String) {
    launch_impl(move || target, false, Some(args), None);
}

pub fn launch_app(source: String, window: Option<usize>, elevated: bool) {
    launch_impl(
        move || resolve_app_target(source, window),
        elevated,
        None,
        None,
    );
}

/// Requests a monitor for a new Shell launch. Applications may reuse an existing
/// window or choose their own placement, so this remains a Shell placement hint.
pub fn launch_app_on_monitor(
    source: String,
    window: Option<usize>,
    elevated: bool,
    monitor: crate::monitors::MonitorInfo,
) {
    launch_impl(
        move || resolve_app_target(source, window),
        elevated,
        None,
        Some(monitor),
    );
}

/// Windows Settings URI used when `cleanmgr.exe` is absent (e.g. Server/LTSC SKUs).
pub const STORAGE_SENSE_URI: &str = "ms-settings:storagesense";

/// Resolved launch target for Windows Disk Cleanup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiskCleanupTarget {
    /// Absolute `<SystemDir>\cleanmgr.exe` path paired with validated `/d X`
    /// arguments (or an empty string when no valid drive letter is supplied).
    Cleanmgr(PathBuf, String),
    /// Fallback to `ms-settings:storagesense` when `cleanmgr.exe` is unavailable.
    StorageSenseFallback,
}

/// Validates a Windows drive letter strictly against ASCII `A..=Z`.
/// Normalizes lowercase `a..=z` to uppercase and rejects empty strings,
/// multi-character inputs, path traversal, shell metacharacters, and non-ASCII.
#[must_use]
pub fn validate_drive_letter(input: &str) -> Option<char> {
    let mut chars = input.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    ch.is_ascii_alphabetic().then(|| ch.to_ascii_uppercase())
}

/// Pure target resolution for Disk Cleanup: builds `<system_dir>\cleanmgr.exe`
/// (rejecting missing or relative system directories) and validates the optional
/// drive letter into `/d X`, falling back to `StorageSenseFallback` if
/// `cleanmgr.exe` is not present.
#[must_use]
pub fn resolve_disk_cleanup_target(
    system_dir: Option<&Path>,
    drive_letter: Option<&str>,
    cleanmgr_exists: impl FnOnce(&Path) -> bool,
) -> DiskCleanupTarget {
    let Some(dir) = system_dir.filter(|path| path.is_absolute()) else {
        return DiskCleanupTarget::StorageSenseFallback;
    };
    let exe = dir.join("cleanmgr.exe");
    if !cleanmgr_exists(&exe) {
        return DiskCleanupTarget::StorageSenseFallback;
    }
    let args = drive_letter
        .and_then(validate_drive_letter)
        .map(|letter| format!("/d {letter}"))
        .unwrap_or_default();
    DiskCleanupTarget::Cleanmgr(exe, args)
}

fn system_directory() -> Option<PathBuf> {
    let mut buf = vec![0u16; 260];
    // SAFETY: `buf` is a writable UTF-16 buffer of length `buf.len()`.
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len == 0 {
        return None;
    }
    if len >= buf.len() {
        buf.resize(len + 1, 0);
        // SAFETY: `buf` was resized to hold the required length plus NUL terminator.
        let second = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if second == 0 || second >= buf.len() {
            return None;
        }
        buf.truncate(second);
    } else {
        buf.truncate(len);
    }
    Some(PathBuf::from(OsString::from_wide(&buf)))
}

/// Launches Windows Disk Cleanup (`<SystemDir>\cleanmgr.exe /d X`) without shell
/// interpretation or forced elevation, falling back to `ms-settings:storagesense`
/// when `cleanmgr.exe` is not installed.
pub fn launch_disk_cleanup(drive_letter: Option<char>) {
    let mut letter_buf = [0u8; 4];
    let letter_str: Option<&str> = match drive_letter {
        Some(ch) => Some(ch.encode_utf8(&mut letter_buf)),
        None => None,
    };
    let sys_dir = system_directory();
    match resolve_disk_cleanup_target(sys_dir.as_deref(), letter_str, Path::is_file) {
        DiskCleanupTarget::Cleanmgr(exe, args) => {
            let target = exe.to_string_lossy().into_owned();
            if args.is_empty() {
                launch(target);
            } else {
                launch_with_args(target, args);
            }
        }
        DiskCleanupTarget::StorageSenseFallback => {
            launch(STORAGE_SENSE_URI.to_owned());
        }
    }
}

fn resolve_app_target(source: String, window: Option<usize>) -> String {
    if let Some(id) = apps_folder_id(&source) {
        return format!("{APPS_FOLDER_PREFIX}{id}");
    }

    let path = Path::new(&source);
    let extension = path.extension().and_then(|ext| ext.to_str());
    let is_shortcut = extension.is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"));
    let shortcut = is_shortcut.then(|| resolve_shortcut(&source));
    let executable = if let Some(meta) = &shortcut {
        meta.target_exe.as_deref()
    } else {
        extension
            .filter(|ext| ext.eq_ignore_ascii_case("exe"))
            .map(|_| source.as_str())
    };

    let packaged_id = shortcut
        .as_ref()
        .and_then(|meta| {
            meta.aumid.as_deref().filter(|id| {
                is_packaged_aumid(id)
                    || (!meta.has_arguments && id.eq_ignore_ascii_case(EXPLORER_AUMID))
            })
        })
        .map(str::to_owned)
        .or_else(|| {
            if is_shortcut {
                return None;
            }
            if !source.trim().is_empty() && executable.is_none() {
                return None;
            }
            let hwnd = HWND(window? as *mut _);
            // SAFETY: This worker has initialized COM and the shell validates the borrowed HWND.
            unsafe {
                let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
                read_prop_string(&store, &PKEY_APPUSERMODEL_ID).filter(|id| is_apps_folder_app(id))
            }
        })
        .or_else(|| executable.and_then(resolve_windowsapps_aumid));
    if let Some(id) = packaged_id {
        return format!("{APPS_FOLDER_PREFIX}{id}");
    }

    // An argument-bearing shortcut only works with its arguments: Squirrel apps
    // such as Discord pin `Update.exe --processStart Discord.exe`, and the bare
    // `Update.exe` exits without opening anything. The shell launches the `.lnk`
    // itself with its arguments and working directory (browser profiles included).
    if shortcut.as_ref().is_some_and(|meta| meta.has_arguments) {
        return source;
    }
    if let Some(exe) = executable
        && is_helper(Path::new(exe))
    {
        // A helper is never an app on its own: map it back to the real launcher
        // (Steam-style ancestor exe / Start-menu shortcut) when we can, and
        // otherwise refuse instead of ShellExecute'ing a blank helper window.
        return match helper_launch_result(Path::new(exe), resolve_helper_target(Path::new(exe))) {
            Ok(target) => target,
            Err(reason) => {
                log::warn(reason);
                String::new()
            }
        };
    }
    // A shortcut whose AUMID is not a packaged app still has a perfectly valid
    // resolved target. Launch that instead of handing the `.lnk` path to the
    // shell, which can fail when the shortcut's target was moved or points at a
    // hosted/frame app.
    if let Some(exe) = executable.filter(|exe| !is_helper(Path::new(exe))) {
        return exe.to_owned();
    }
    source
}

/// Pure decision for a detected helper: a resolved launcher wins; an unresolved
/// helper is rejected with a reason instead of being launched by the shell.
fn helper_launch_result(exe: &Path, resolved: Option<PathBuf>) -> Result<String, String> {
    match resolved {
        Some(target) => Ok(target.to_string_lossy().into_owned()),
        None => Err(format!(
            "Refusing to launch unresolved helper executable: {}",
            exe.display()
        )),
    }
}

/// Pure helper-name test. Deliberately token/suffix based rather than a bare
/// substring match: `helper` in `HelpSelector.exe` or `cef` in `Cefalo.exe`
/// must not turn a normal app into a "helper".
#[must_use]
fn is_helper_name(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    const EXACT: &[&str] = &[
        "helper",
        "helpers",
        "crashhandler",
        "crashpad",
        "crashpadhandler",
        "crashpad_handler",
        "chrome_crashpad_handler",
        "gpu-process",
        "gpu_process",
        "utility",
        "renderer",
        "zygote",
        "subprocess",
        "webhelper",
        "steamwebhelper",
        "widevinecdmadapter",
    ];
    if EXACT.contains(&stem) {
        return true;
    }
    if [
        "helper",
        "helpers",
        "subprocess",
        "crashhandler",
        "webhelper",
    ]
    .iter()
    .any(|suffix| stem.ends_with(suffix))
    {
        return true;
    }
    // Chromium builds prefix helper binaries with a versioned `cef` marker.
    if let Some(rest) = stem.strip_prefix("cef")
        && (rest.is_empty() || !rest.as_bytes()[0].is_ascii_alphabetic())
    {
        return true;
    }
    stem.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|token| {
            matches!(
                token,
                "cef" | "crashpad" | "subprocess" | "zygote" | "helper" | "crashhandler"
            )
        })
}

/// Helper-only directories. `bin` alone is intentionally excluded: plenty of
/// real apps ship their main exe in `bin`, and refusing those would be worse.
#[must_use]
fn is_helper_dir(dir_name: &str) -> bool {
    let dir = dir_name.to_ascii_lowercase();
    dir == "cef"
        || dir.starts_with("cef.")
        || dir.starts_with("cef_")
        || dir == "crashpad"
        || dir == "swiftshader"
}

fn is_helper(exe: &Path) -> bool {
    let file_name = exe
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    is_helper_name(file_name)
        || exe
            .ancestors()
            .skip(1)
            .filter_map(Path::file_name)
            .filter_map(|dir| dir.to_str())
            .any(is_helper_dir)
}

fn resolve_helper_target(exe: &Path) -> Option<PathBuf> {
    let ancestors: Vec<_> = exe
        .ancestors()
        .skip(1)
        .take(6)
        .take_while(|dir| dir.file_name().is_some())
        .collect();
    let launcher = ancestors.iter().find_map(|dir| {
        let mut name = dir.file_name()?.to_os_string();
        name.push(".exe");
        let candidate = dir.join(name);
        (!same_path(&candidate, exe) && candidate.is_file()).then_some(candidate)
    });

    let mut best = None;
    for folder in [FOLDERID_CommonPrograms, FOLDERID_Programs] {
        // SAFETY: The shell allocates this path with the COM task allocator.
        let path = unsafe {
            SHGetKnownFolderPath(&folder, KF_FLAG_DEFAULT, None)
                .ok()
                .and_then(|path| {
                    let value = path.to_string().ok();
                    CoTaskMemFree(Some(path.0.cast()));
                    value
                })
        };
        if let Some(path) = path {
            find_launcher_shortcut(Path::new(&path), &ancestors, launcher.as_deref(), &mut best);
        }
    }
    best.map(|(_, path)| path).or(launcher)
}

fn same_path(left: &Path, right: &Path) -> bool {
    left.to_str()
        .zip(right.to_str())
        .is_some_and(|(left, right)| left.eq_ignore_ascii_case(right))
}

fn find_launcher_shortcut(
    directory: &Path,
    ancestors: &[&Path],
    launcher: Option<&Path>,
    best: &mut Option<((usize, bool), PathBuf)>,
) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() {
            find_launcher_shortcut(&path, ancestors, launcher, best);
            continue;
        }
        if !file_type.is_file()
            || !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        {
            continue;
        }
        let Some(shortcut_path) = path.to_str() else {
            continue;
        };
        let meta = resolve_shortcut(shortcut_path);
        let Some(target) = meta.target_exe.as_deref().map(Path::new) else {
            continue;
        };
        let Some(rank) = shortcut_rank(target, ancestors, launcher, meta.has_arguments) else {
            continue;
        };
        if best.as_ref().is_none_or(|(current, _)| rank < *current) {
            *best = Some((rank, path));
        }
    }
}

fn shortcut_rank(
    target: &Path,
    ancestors: &[&Path],
    launcher: Option<&Path>,
    has_arguments: bool,
) -> Option<(usize, bool)> {
    if let Some(launcher) = launcher {
        return same_path(target, launcher).then_some((0, has_arguments));
    }
    if is_helper(target)
        || !target
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return None;
    }
    let parent = target.parent()?;
    let distance = ancestors
        .iter()
        .skip(1)
        .position(|dir| same_path(dir, parent))?;
    Some((distance, has_arguments))
}

fn launch_impl(
    target: impl FnOnce() -> String + Send + 'static,
    elevated: bool,
    args: Option<String>,
    monitor: Option<crate::monitors::MonitorInfo>,
) {
    let worker = std::thread::Builder::new()
        .name("opentaskbar-launch".into())
        .spawn(move || {
            // This dedicated thread owns the COM apartment; the guard releases
            // it after shell execution (no-op if the thread was already in one).
            let Some(_com) = crate::com::ComApartment::sta() else {
                log::warn("App launch COM initialization failed");
                return;
            };
            let target = target();
            if target.trim().is_empty() {
                // Resolve-to-helper failures are reported by `resolve_app_target`.
                // Never hand an empty/unresolved helper back to the shell.
                log::warn("Launch skipped: no launchable app target could be resolved");
                return;
            }
            if let Err(error) =
                execute_shell_target(&target, elevated, args.as_deref(), monitor.as_ref())
                && error != ERROR_CANCELLED
            {
                log::warn(format!(
                    "Windows Shell could not launch the target (Win32 {error})"
                ));
            }
        });
    if let Err(error) = worker {
        log::warn(format!(
            "App launch worker could not start ({:?})",
            error.kind()
        ));
    }
}

fn execute_shell_target(
    target: &str,
    elevated: bool,
    args: Option<&str>,
    monitor: Option<&crate::monitors::MonitorInfo>,
) -> Result<(), u32> {
    let monitor_handle = monitor
        .and_then(resolve_launch_monitor)
        .unwrap_or(std::ptr::null_mut());
    let launch_hooks = (!monitor_handle.is_null())
        .then(|| install_launch_window_events(launch_window_identity(target), monitor.cloned()))
        .flatten();
    if let Some(monitor) = monitor {
        log::info(format!(
            "Launch monitor: target=({},{},{},{}) shell_hint={} hooks={}",
            monitor.left,
            monitor.top,
            monitor.right,
            monitor.bottom,
            !monitor_handle.is_null(),
            launch_hooks.is_some()
        ));
    }
    let file: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
    let params = args.map(|args| args.encode_utf16().chain(Some(0)).collect::<Vec<_>>());
    let path = Path::new(target);
    let directory = path
        .parent()
        .filter(|_| {
            path.is_absolute()
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        })
        .map(|parent| {
            parent
                .as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        });
    // Resolve at launch time because display handles can change after a topology event.
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // The worker has no message loop and exits as soon as the shell hands off the launch.
        fMask: SEE_MASK_NOASYNC
            | SEE_MASK_NOCLOSEPROCESS
            | if monitor_handle.is_null() {
                0
            } else {
                SEE_MASK_HMONITOR
            },
        Anonymous: SHELLEXECUTEINFOW_0 {
            hMonitor: monitor_handle,
        },
        lpVerb: if elevated {
            w!("runas").as_ptr()
        } else {
            std::ptr::null()
        },
        lpFile: file.as_ptr(),
        lpParameters: params
            .as_ref()
            .map_or(std::ptr::null(), |value| value.as_ptr()),
        lpDirectory: directory
            .as_ref()
            .map_or(std::ptr::null(), |value| value.as_ptr()),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // SAFETY: All pointers refer to live, null-terminated strings.
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        let error = unsafe { GetLastError() };
        if let Some(hooks) = launch_hooks {
            finish_launch_window_events(hooks);
            LAUNCH_WINDOW_WATCH.with(|slot| *slot.borrow_mut() = None);
        }
        return Err(error);
    }
    if let (Some(monitor), Some(hooks)) = (monitor, launch_hooks) {
        let pid = if info.hProcess.is_null() {
            0
        } else {
            unsafe { GetProcessId(info.hProcess) }
        };
        let has_identity = LAUNCH_WINDOW_WATCH.with(|slot| {
            slot.borrow()
                .as_ref()
                .is_some_and(|watch| watch.identity.is_some())
        });
        if pid != 0 || has_identity {
            LAUNCH_WINDOW_WATCH.with(|slot| {
                if let Some(watch) = slot.borrow_mut().as_mut() {
                    watch.pid = pid;
                    if watch.phase == LaunchWatchPhase::Launching {
                        watch.phase = LaunchWatchPhase::Watching;
                    }
                    for (event_pid, event, hwnd) in std::mem::take(&mut watch.early_events) {
                        if has_identity || event_pid == pid {
                            observe_launch_window(watch, event_pid, event, hwnd);
                        }
                    }
                }
            });
            // Shell may have activated a window before returning, including an
            // existing single-instance window. Reconcile the current foreground.
            let foreground = unsafe { GetForegroundWindow() };
            if !foreground.is_null() {
                unsafe {
                    launch_window_event(
                        std::ptr::null_mut(),
                        EVENT_SYSTEM_FOREGROUND,
                        foreground,
                        OBJID_WINDOW,
                        CHILDID_SELF as i32,
                        0,
                        0,
                    );
                }
            }
            pump_launch_window_events();
            let watch = LAUNCH_WINDOW_WATCH.with(|slot| slot.borrow_mut().take());
            if let Some(watch) = watch {
                let mut result = if watch.phase == LaunchWatchPhase::Placing {
                    "position-requested"
                } else {
                    place_new_process_window(monitor, &watch)
                };
                let events = watch.events;
                let identity_misses = watch.identity_misses;
                let foreground = watch.last_foreground;
                let hwnd = watch.candidate.map_or(0, |(hwnd, _)| hwnd);
                if result == "position-requested" {
                    let candidate = watch.candidate;
                    let mut watch = watch;
                    watch.phase = LaunchWatchPhase::Placing;
                    LAUNCH_WINDOW_WATCH.with(|slot| *slot.borrow_mut() = Some(watch));
                    result = verify_launch_placement(monitor, candidate);
                    LAUNCH_WINDOW_WATCH.with(|slot| *slot.borrow_mut() = None);
                }
                log::info(format!(
                    "Launch monitor: result={result} hwnd={hwnd:#x} foreground={foreground:#x} events={events} identity_misses={identity_misses}"
                ));
            }
            finish_launch_window_events(hooks);
        } else {
            finish_launch_window_events(hooks);
            LAUNCH_WINDOW_WATCH.with(|slot| *slot.borrow_mut() = None);
            log::info("Launch monitor: result=no-process-or-identity");
        }
    }
    if !info.hProcess.is_null() {
        // SAFETY: ShellExecuteExW returned the requested process handle and no
        // other code owns it. The fallback has finished using it above.
        unsafe { CloseHandle(info.hProcess) };
    }
    Ok(())
}

/// Re-resolve the display after topology changes. A disconnected stable ID must
/// never be replaced with whichever display now occupies the old coordinates.
fn resolve_launch_monitor(monitor: &crate::monitors::MonitorInfo) -> Option<HMONITOR> {
    crate::monitors::enumerate_display_monitors()
        .into_iter()
        .find(|current| match monitor.stable_id.as_deref() {
            Some(id) => current
                .stable_id
                .as_deref()
                .is_some_and(|current| current.eq_ignore_ascii_case(id)),
            None => current
                .device_name
                .eq_ignore_ascii_case(&monitor.device_name),
        })
        .map(|current| current.handle as HMONITOR)
        .filter(|handle| !handle.is_null())
}

#[derive(Clone)]
enum LaunchWindowIdentity {
    AppId(String),
    Executable(PathBuf),
}

fn launch_window_identity(target: &str) -> Option<LaunchWindowIdentity> {
    if let Some(id) = apps_folder_id(target) {
        return Some(LaunchWindowIdentity::AppId(id.to_owned()));
    }
    let path = Path::new(target);
    let executable = if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
    {
        resolve_shortcut(target).target_exe.map(PathBuf::from)
    } else {
        Some(path.to_owned())
    }?;
    (executable.is_absolute()
        && executable
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
    .then_some(LaunchWindowIdentity::Executable(executable))
}

fn process_matches_executable(pid: u32, expected: &Path) -> bool {
    // SAFETY: The limited-information handle and writable UTF-16 buffer are
    // owned here and closed before returning.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let mut buffer = vec![0u16; 32768];
        let mut length = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &raw mut length);
        CloseHandle(process);
        ok != 0
            && same_path(
                Path::new(&String::from_utf16_lossy(&buffer[..length as usize])),
                expected,
            )
    }
}

/// Captures top-level HWNDs before a launch so a single-instance application
/// that merely activates an existing window is never moved by the fallback.
fn snapshot_top_level_windows() -> Vec<usize> {
    unsafe extern "system" fn collect(
        hwnd: windows_sys::Win32::Foundation::HWND,
        data: isize,
    ) -> i32 {
        // SAFETY: EnumWindows invokes the callback synchronously while the
        // vector pointer remains valid on the launch worker stack.
        unsafe {
            let windows = &mut *(data as *mut Vec<usize>);
            if IsWindow(hwnd) != 0 {
                windows.push(hwnd as usize);
            }
        }
        1
    }

    let mut windows = Vec::new();
    // SAFETY: `windows` outlives the synchronous enumeration callback.
    unsafe { EnumWindows(Some(collect), std::ptr::from_mut(&mut windows) as isize) };
    windows
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LaunchWatchPhase {
    Launching,
    Watching,
    ExistingActivated,
    UserMoved,
    Placing,
}

#[derive(Clone)]
struct LaunchWindowWatch {
    pid: u32,
    phase: LaunchWatchPhase,
    identity: Option<LaunchWindowIdentity>,
    monitor: Option<crate::monitors::MonitorInfo>,
    baseline: Vec<usize>,
    initial_foreground: usize,
    early_events: Vec<(u32, u32, usize)>,
    candidate: Option<(usize, u32)>,
    events: u32,
    identity_misses: u32,
    last_foreground: usize,
}

fn window_matches_aumid(hwnd: usize, expected: &str) -> bool {
    // Packaged apps may be hosted by a different process than ShellExecute's
    // broker. Match the window's Shell identity before considering placement.
    unsafe {
        let Ok(store): windows::core::Result<IPropertyStore> =
            SHGetPropertyStoreForWindow(HWND(hwnd as *mut _))
        else {
            return false;
        };
        read_prop_string(&store, &PKEY_APPUSERMODEL_ID)
            .is_some_and(|id| id.eq_ignore_ascii_case(expected))
    }
}

thread_local! {
    static LAUNCH_WINDOW_WATCH: RefCell<Option<LaunchWindowWatch>> = const { RefCell::new(None) };
}

unsafe extern "system" fn launch_window_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: windows_sys::Win32::Foundation::HWND,
    object_id: i32,
    child_id: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if hwnd.is_null() || object_id != OBJID_WINDOW || child_id != CHILDID_SELF as i32 {
        return;
    }
    // Location events wake the placement verifier without selecting a new window.
    if event == EVENT_OBJECT_LOCATIONCHANGE {
        return;
    }
    if !matches!(
        event,
        EVENT_OBJECT_SHOW
            | EVENT_OBJECT_NAMECHANGE
            | EVENT_SYSTEM_FOREGROUND
            | EVENT_SYSTEM_MOVESIZESTART
    ) {
        return;
    }
    // Filter unrelated show/name events before querying process or Shell identity.
    if event != EVENT_SYSTEM_MOVESIZESTART && unsafe { GetForegroundWindow() != hwnd } {
        return;
    }
    LAUNCH_WINDOW_WATCH.with(|slot| {
        if let Some(watch) = slot.borrow_mut().as_mut() {
            watch.events = watch.events.saturating_add(1);
            if event != EVENT_SYSTEM_MOVESIZESTART {
                watch.last_foreground = hwnd as usize;
            }
        }
    });
    // Shell property access can pump COM messages. Do not hold the watch's
    // RefCell borrow across it.
    let expected = LAUNCH_WINDOW_WATCH.with(|slot| {
        let slot = slot.borrow();
        let watch = slot.as_ref()?;
        if watch.phase == LaunchWatchPhase::Placing && event != EVENT_SYSTEM_MOVESIZESTART {
            return None;
        }
        (event == EVENT_SYSTEM_FOREGROUND || !watch.baseline.contains(&(hwnd as usize))).then(
            || {
                (
                    watch.identity.clone(),
                    (watch.phase != LaunchWatchPhase::Launching).then_some(watch.pid),
                )
            },
        )
    });
    let Some((expected, launched_pid)) = expected else {
        return;
    };
    let mut pid = 0u32;
    // SAFETY: The event HWND is validated before querying its identity.
    if unsafe { GetWindowThreadProcessId(hwnd, &raw mut pid) } == 0
        || unsafe { GetAncestor(hwnd, GA_ROOT) != hwnd }
        || (event != EVENT_SYSTEM_MOVESIZESTART && unsafe { IsWindowVisible(hwnd) } == 0)
    {
        return;
    }
    let matches = match expected.as_ref() {
        Some(LaunchWindowIdentity::AppId(id)) => window_matches_aumid(hwnd as usize, id),
        Some(LaunchWindowIdentity::Executable(path)) => {
            launched_pid.is_some_and(|launched| launched != 0 && launched == pid)
                || process_matches_executable(pid, path)
        }
        None => true,
    };
    if !matches {
        LAUNCH_WINDOW_WATCH.with(|slot| {
            if let Some(watch) = slot.borrow_mut().as_mut() {
                watch.identity_misses = watch.identity_misses.saturating_add(1);
            }
        });
        return;
    }
    let accepted = LAUNCH_WINDOW_WATCH.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(watch) = slot.as_mut() else {
            return false;
        };
        if (watch.phase != LaunchWatchPhase::Launching
            && watch.identity.is_none()
            && pid != watch.pid)
            || watch.baseline.contains(&(hwnd as usize))
        {
            return false;
        }
        if event != EVENT_SYSTEM_MOVESIZESTART {
            // A show/name event often describes a splash or an unfinished window.
            // Only the actual foreground window can become a placement candidate.
            if unsafe { GetForegroundWindow() != hwnd || IsIconic(hwnd) != 0 } {
                return false;
            }
            let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
            if style & WS_EX_APPWINDOW == 0
                && (style & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0
                    || !unsafe { GetWindow(hwnd, GW_OWNER) }.is_null())
            {
                return false;
            }
        }
        if watch.phase == LaunchWatchPhase::Launching {
            if event == EVENT_SYSTEM_MOVESIZESTART && watch.identity.is_some() {
                watch.phase = LaunchWatchPhase::UserMoved;
                watch.candidate = None;
                return false;
            }
            // ShellExecute can pump messages before returning the process ID.
            if watch.early_events.len() < 64 {
                watch.early_events.push((pid, event, hwnd as usize));
            }
        } else {
            observe_launch_window(watch, pid, event, hwnd as usize);
        }
        true
    });
    if accepted && event != EVENT_SYSTEM_MOVESIZESTART {
        place_warm_window_during_shell_call(hwnd as usize, pid);
    }
}

/// Shell can dispatch WinEvents while ShellExecuteEx is still running. A new
/// foreground window in a process with a pre-existing window is a warm launch.
/// Request placement at that point when its Shell identity is already known.
/// The event is asynchronous, so the window may already have been visible.
fn place_warm_window_during_shell_call(hwnd: usize, pid: u32) {
    let snapshot = LAUNCH_WINDOW_WATCH.with(|slot| {
        let slot = slot.borrow();
        let watch = slot.as_ref()?;
        (watch.phase == LaunchWatchPhase::Launching
            && watch.identity.is_some()
            && !watch.baseline.contains(&hwnd))
        .then(|| watch.clone())
    });
    let Some(mut snapshot) = snapshot else {
        return;
    };
    // Only a process already represented in the pre-launch snapshot qualifies.
    // A cold launch continues through the normal Shell completion path.
    if !snapshot.baseline.iter().any(|&existing| {
        let mut owner = 0;
        // SAFETY: Stale HWNDs fail the query without dereferencing application memory.
        unsafe { GetWindowThreadProcessId(existing as _, &raw mut owner) != 0 && owner == pid }
    }) {
        return;
    }
    let armed = LAUNCH_WINDOW_WATCH.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(watch) = slot.as_mut() else {
            return false;
        };
        if watch.phase != LaunchWatchPhase::Launching {
            return false;
        }
        watch.phase = LaunchWatchPhase::Placing;
        watch.candidate = Some((hwnd, pid));
        true
    });
    if !armed {
        return;
    }
    snapshot.phase = LaunchWatchPhase::Watching;
    snapshot.candidate = Some((hwnd, pid));
    // Do not hold the thread-local borrow across Shell or window calls.
    let result = snapshot
        .monitor
        .as_ref()
        .map_or("target-unavailable", |monitor| {
            place_new_process_window(monitor, &snapshot)
        });
    if result == "position-requested" {
        log::info(format!(
            "Launch monitor: warm-placement-during-shell hwnd={hwnd:#x}"
        ));
    } else {
        LAUNCH_WINDOW_WATCH.with(|slot| {
            if let Some(watch) = slot.borrow_mut().as_mut()
                && watch.phase == LaunchWatchPhase::Placing
            {
                watch.phase = LaunchWatchPhase::Launching;
                watch.candidate = None;
            }
        });
    }
}

fn observe_launch_window(watch: &mut LaunchWindowWatch, pid: u32, event: u32, hwnd: usize) {
    if event == EVENT_SYSTEM_MOVESIZESTART {
        // Never override a window that the user or application started moving.
        watch.phase = LaunchWatchPhase::UserMoved;
    } else if unsafe { GetForegroundWindow() as usize } == hwnd {
        if watch.baseline.contains(&hwnd) {
            if hwnd != watch.initial_foreground && watch.phase == LaunchWatchPhase::Watching {
                watch.phase = LaunchWatchPhase::ExistingActivated;
            }
            watch.candidate = None;
        } else if watch.phase == LaunchWatchPhase::Watching {
            watch.candidate = Some((hwnd, pid));
        }
    }
}

fn install_launch_window_events(
    identity: Option<LaunchWindowIdentity>,
    monitor: Option<crate::monitors::MonitorInfo>,
) -> Option<[HWINEVENTHOOK; 4]> {
    let baseline = snapshot_top_level_windows();
    let initial_foreground = unsafe { GetForegroundWindow() as usize };
    let mut message = MSG::default();
    // Force a message queue before registering out-of-context WinEvent hooks.
    unsafe {
        PeekMessageW(
            &raw mut message,
            std::ptr::null_mut(),
            WM_USER,
            WM_USER,
            PM_NOREMOVE,
        );
    }
    let show_hook = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_SHOW,
            std::ptr::null_mut(),
            Some(launch_window_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    let move_hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_MOVESIZESTART,
            EVENT_SYSTEM_MOVESIZESTART,
            std::ptr::null_mut(),
            Some(launch_window_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    let name_hook = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_NAMECHANGE,
            EVENT_OBJECT_NAMECHANGE,
            std::ptr::null_mut(),
            Some(launch_window_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    let foreground_hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            std::ptr::null_mut(),
            Some(launch_window_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    let hooks = [show_hook, move_hook, name_hook, foreground_hook];
    if hooks.iter().any(|hook| hook.is_null()) {
        for hook in hooks.into_iter().filter(|hook| !hook.is_null()) {
            unsafe { UnhookWinEvent(hook) };
        }
        log::debug("Launch monitor fallback could not install WinEvent hooks.");
        return None;
    }

    LAUNCH_WINDOW_WATCH.with(|slot| {
        *slot.borrow_mut() = Some(LaunchWindowWatch {
            pid: 0,
            phase: LaunchWatchPhase::Launching,
            identity,
            monitor,
            baseline,
            initial_foreground,
            early_events: Vec::new(),
            candidate: None,
            events: 0,
            identity_misses: 0,
            last_foreground: 0,
        });
    });
    Some(hooks)
}

fn finish_launch_window_events(hooks: [HWINEVENTHOOK; 4]) {
    for hook in hooks {
        unsafe { UnhookWinEvent(hook) };
    }
}

fn pump_launch_window_events() {
    let mut message = MSG::default();
    // Brokered activation can outlive the process handle returned by Shell.
    // The wait is event driven and stops immediately on a matching window.
    let timeout_ms = 5_000;
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    let pending = || {
        LAUNCH_WINDOW_WATCH.with(|slot| {
            slot.borrow().as_ref().is_some_and(|watch| {
                watch.candidate.is_none() && watch.phase == LaunchWatchPhase::Watching
            })
        })
    };
    while pending() {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        let remaining_ms = remaining.as_millis().min(u128::from(u32::MAX)) as u32;
        if remaining_ms == 0 {
            break;
        }
        let result =
            unsafe { MsgWaitForMultipleObjects(0, std::ptr::null(), 0, remaining_ms, QS_ALLINPUT) };
        if result == WAIT_TIMEOUT {
            break;
        }
        if result != WAIT_OBJECT_0 {
            break;
        }
        while unsafe { PeekMessageW(&raw mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0
        {
            unsafe {
                TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
            }
            if !pending() {
                break;
            }
        }
    }
}

/// An asynchronous position request can succeed before the window moves.
/// Observe the result while the launch hooks are still installed.
fn verify_launch_placement(
    monitor: &crate::monitors::MonitorInfo,
    candidate: Option<(usize, u32)>,
) -> &'static str {
    let Some((hwnd, pid)) = candidate else {
        return "no-matching-foreground";
    };
    let Some(target) = resolve_launch_monitor(monitor) else {
        return "target-disconnected";
    };
    // Subscribe only to the candidate process while verifying its move.
    let location_hook = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_LOCATIONCHANGE,
            EVENT_OBJECT_LOCATIONCHANGE,
            std::ptr::null_mut(),
            Some(launch_window_event),
            pid,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    if location_hook.is_null() {
        return if unsafe { MonitorFromWindow(hwnd as _, MONITOR_DEFAULTTONULL) } == target {
            "placement-verified"
        } else {
            "placement-hook-unavailable"
        };
    }
    let result = wait_for_launch_placement(hwnd, pid, target);
    unsafe { UnhookWinEvent(location_hook) };
    result
}

fn wait_for_launch_placement(hwnd: usize, pid: u32, target: HMONITOR) -> &'static str {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    let mut message = MSG::default();
    loop {
        if LAUNCH_WINDOW_WATCH.with(|slot| {
            slot.borrow()
                .as_ref()
                .is_some_and(|watch| watch.phase == LaunchWatchPhase::UserMoved)
        }) {
            return "user-moved";
        }
        let mut current_pid = 0;
        if unsafe { GetWindowThreadProcessId(hwnd as _, &raw mut current_pid) } == 0
            || current_pid != pid
        {
            return "window-destroyed";
        }
        if unsafe { MonitorFromWindow(hwnd as _, MONITOR_DEFAULTTONULL) } == target {
            return "placement-verified";
        }
        if unsafe { GetForegroundWindow() } != hwnd as _ {
            return "foreground-changed";
        }
        let remaining = deadline
            .saturating_duration_since(std::time::Instant::now())
            .as_millis() as u32;
        if remaining == 0 {
            return "placement-unverified";
        }
        let result =
            unsafe { MsgWaitForMultipleObjects(0, std::ptr::null(), 0, remaining, QS_ALLINPUT) };
        if result == WAIT_TIMEOUT {
            return "placement-unverified";
        }
        if result != WAIT_OBJECT_0 {
            return "placement-wait-failed";
        }
        while unsafe { PeekMessageW(&raw mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0
        {
            unsafe {
                TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
            }
        }
    }
}

/// Moves only a newly observed top-level window matching the launched process
/// or Shell identity. Existing HWNDs and windows moved by the user are skipped.
fn place_new_process_window(
    monitor: &crate::monitors::MonitorInfo,
    watch: &LaunchWindowWatch,
) -> &'static str {
    if watch.phase == LaunchWatchPhase::UserMoved {
        return "user-moved";
    }
    if watch.phase == LaunchWatchPhase::ExistingActivated {
        return "existing-window-activated";
    }
    let Some((hwnd, pid)) = watch.candidate else {
        return "no-matching-foreground";
    };
    let identity_matches = match watch.identity.as_ref() {
        Some(LaunchWindowIdentity::AppId(id)) => window_matches_aumid(hwnd, id),
        Some(LaunchWindowIdentity::Executable(path)) => {
            (watch.pid != 0 && watch.pid == pid) || process_matches_executable(pid, path)
        }
        None => true,
    };
    if !identity_matches {
        return "identity-changed";
    }
    let mut current_pid = 0u32;
    // SAFETY: the hook supplied this HWND, but it may have been destroyed or
    // recycled after the callback, so revalidate its current owner.
    let thread = unsafe { GetWindowThreadProcessId(hwnd as _, &raw mut current_pid) };
    if thread == 0
        || current_pid != pid
        || watch.baseline.contains(&hwnd)
        || unsafe {
            IsWindow(hwnd as _) == 0
                || IsWindowVisible(hwnd as _) == 0
                || GetForegroundWindow() != hwnd as _
        }
    {
        return "window-no-longer-foreground";
    }
    let Some(target) = resolve_launch_monitor(monitor) else {
        return "target-disconnected";
    };
    let current = unsafe { MonitorFromWindow(hwnd as _, MONITOR_DEFAULTTONULL) };
    if current == target {
        return "already-on-target";
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(target, &raw mut info) } == 0 {
        return "target-info-unavailable";
    }
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd as _, &raw mut rect) } == 0 {
        return "window-rect-unavailable";
    }
    let width = rect.right.saturating_sub(rect.left);
    let height = rect.bottom.saturating_sub(rect.top);
    if width <= 0 || height <= 0 {
        return "empty-window";
    }
    let work_width = info.rcWork.right.saturating_sub(info.rcWork.left);
    let work_height = info.rcWork.bottom.saturating_sub(info.rcWork.top);
    let mut left = info.rcWork.left + (work_width.saturating_sub(width).max(0) / 2);
    let mut top = info.rcWork.top + (work_height.saturating_sub(height).max(0) / 2);
    let mut width = width;
    let mut height = height;
    let maximized = unsafe { IsZoomed(hwnd as _) } != 0;
    log::info(format!(
        "Launch monitor: hwnd={hwnd:#x} current_monitor={:#x} target_monitor={:#x} maximized={maximized}",
        current as usize, target as usize
    ));
    if maximized {
        let mut source = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if current.is_null() || unsafe { GetMonitorInfoW(current, &raw mut source) } == 0 {
            return "source-info-unavailable";
        }
        // Preserve the maximized frame's borders relative to the work area.
        left = info
            .rcWork
            .left
            .saturating_add(rect.left.saturating_sub(source.rcWork.left));
        top = info
            .rcWork
            .top
            .saturating_add(rect.top.saturating_sub(source.rcWork.top));
        width = work_width
            .saturating_add(width.saturating_sub(source.rcWork.right - source.rcWork.left));
        height = work_height
            .saturating_add(height.saturating_sub(source.rcWork.bottom - source.rcWork.top));
        if width <= 0 || height <= 0 {
            return "empty-target-frame";
        }
    }
    // The HWND and foreground ownership are checked again immediately before
    // the asynchronous position request. A move gesture always wins.
    let mut gui = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetGUIThreadInfo(thread, &raw mut gui) } == 0 || gui.flags & GUI_INMOVESIZE != 0 {
        return "move-state-unavailable-or-active";
    }
    let mut verified_pid = 0;
    if unsafe {
        GetWindowThreadProcessId(hwnd as _, &raw mut verified_pid) == 0
            || verified_pid != pid
            || IsWindow(hwnd as _) == 0
            || GetForegroundWindow() != hwnd as _
    } {
        return "window-changed";
    }
    let moved = unsafe {
        SetWindowPos(
            hwnd as _,
            std::ptr::null_mut(),
            left,
            top,
            if maximized { width } else { 0 },
            if maximized { height } else { 0 },
            (if maximized { 0 } else { SWP_NOSIZE })
                | SWP_NOZORDER
                | SWP_NOACTIVATE
                | SWP_ASYNCWINDOWPOS,
        )
    };
    if moved == 0 {
        let error = unsafe { GetLastError() };
        log::warn(format!(
            "Launch monitor: position request failed (Win32 {error})"
        ));
        return "position-request-failed";
    }
    "position-requested"
}

#[cfg(test)]
#[path = "../../tests/unit/pins/launch_tests.rs"]
mod tests;
