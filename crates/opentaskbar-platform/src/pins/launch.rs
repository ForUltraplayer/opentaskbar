#![allow(clippy::borrow_as_ptr)]
#![allow(clippy::redundant_closure_for_method_calls)]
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
use windows_sys::Win32::Foundation::{ERROR_CANCELLED, GetLastError, POINT};
use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_HMONITOR, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHELLEXECUTEINFOW_0, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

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
    monitor_point: (i32, i32),
) {
    launch_impl(
        move || resolve_app_target(source, window),
        elevated,
        None,
        Some(monitor_point),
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
    monitor_point: Option<(i32, i32)>,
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
                execute_shell_target(&target, elevated, args.as_deref(), monitor_point)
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
    monitor_point: Option<(i32, i32)>,
) -> Result<(), u32> {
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
    // SAFETY: MonitorFromPoint takes a value and returns a borrowed monitor handle.
    let monitor = monitor_point.map_or(std::ptr::null_mut(), |(x, y)| unsafe {
        MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL)
    });
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // The worker has no message loop and exits as soon as the shell hands off the launch.
        fMask: SEE_MASK_NOASYNC
            | if monitor.is_null() {
                0
            } else {
                SEE_MASK_HMONITOR
            },
        Anonymous: SHELLEXECUTEINFOW_0 { hMonitor: monitor },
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
    // SAFETY: All pointers refer to live, null-terminated strings. No process handle is requested.
    unsafe {
        if ShellExecuteExW(&mut info) == 0 {
            return Err(GetLastError());
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/unit/pins/launch_tests.rs"]
mod tests;
