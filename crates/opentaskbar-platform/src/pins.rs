//! Reads Windows taskbar pinned shortcuts (`.lnk`), mirroring OpenTaskbar the reference //! `WindowsTaskbarPinImporter`: resolves `PKEY_AppUserModel_ID`,
//! `PKEY_Link_TargetParsingPath` (`::{4234d49b-0245-4df3-b780-3893943456e1}\<AUMID>`),
//! `IShellLinkW::GetIconLocation`, and `IShellLinkW::GetPath`.
#![allow(clippy::borrow_as_ptr)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::case_sensitive_file_extension_comparisons,
    clippy::map_unwrap_or
)]

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, PROPERTYKEY};
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PropVariantClear, PropVariantToStringAlloc,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_PublicDesktop,
    IShellItem, IShellLinkW, KF_FLAG_DEFAULT, SHCreateItemFromParsingName, SHGetKnownFolderPath,
    SIGDN_NORMALDISPLAY, SLGP_RAWPATH, ShellLink,
};
use windows::core::{GUID, HSTRING, Interface};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, KEY_READ, REG_BINARY, REG_SZ, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW,
    RegQueryValueExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

use opentaskbar_core::i18n as loc;

use super::taskbar_pin_monitor::extract_aumids;

mod launch;
pub use launch::{
    DiskCleanupTarget, STORAGE_SENSE_URI, launch_disk_cleanup, resolve_disk_cleanup_target,
    validate_drive_letter,
};
use launch::{
    launch as launch_via_shell, launch_app as launch_app_via_shell,
    launch_app_on_monitor as launch_app_on_monitor_via_shell,
    launch_elevated as launch_elevated_via_shell, launch_with_args as launch_with_args_via_shell,
};

/// Direct launch target for the inbox File Explorer.
///
/// The default Explorer pin points at `shell:AppsFolder\Microsoft.Windows.Explorer`,
/// but that AppsFolder spec names the desktop shell host, not a packaged app:
/// handing it to `ShellExecuteExW` fails on some installs and Windows shows an
/// error dialog. Launching `explorer.exe` directly always opens File Explorer
/// cleanly, so every Explorer launch path is normalized here first.
pub fn explorer_launch_target(spec: &str) -> Option<String> {
    let id = apps_folder_id(spec)?;
    id.eq_ignore_ascii_case(EXPLORER_AUMID).then(|| {
        std::env::var_os("SystemRoot")
            .map(|root| {
                PathBuf::from(root)
                    .join("explorer.exe")
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_else(|| "explorer.exe".to_owned())
    })
}

/// `spec` unchanged, except an Explorer AppsFolder pin becomes `explorer.exe`.
fn explorer_normalized(spec: String) -> String {
    explorer_launch_target(&spec).unwrap_or(spec)
}

/// Launches a shortcut, executable, or shell target (`ShellExecuteExW` worker).
pub fn launch(target: String) {
    launch_via_shell(explorer_normalized(target));
}

/// Launches `target` elevated (runas), normalizing Explorer AppsFolder pins first.
pub fn launch_elevated(target: String) {
    launch_elevated_via_shell(explorer_normalized(target));
}

/// Launches `target` with arguments, normalizing Explorer AppsFolder pins first.
pub fn launch_with_args(target: String, args: String) {
    launch_with_args_via_shell(explorer_normalized(target), args);
}

/// Launches a pinned/running app, window-aware, normalizing Explorer pins first.
pub fn launch_app(source: String, window: Option<usize>, elevated: bool) {
    if let Some(explorer) = explorer_launch_target(&source) {
        if elevated {
            launch_elevated_via_shell(explorer);
        } else {
            launch_via_shell(explorer);
        }
        return;
    }
    launch_app_via_shell(source, window, elevated);
}

/// Launches from a dock, passing its display to the Windows Shell when available.
pub fn launch_app_on_monitor(
    source: String,
    window: Option<usize>,
    elevated: bool,
    dock: usize,
    monitor: crate::monitors::MonitorInfo,
) {
    if let Some(explorer) = explorer_launch_target(&source) {
        launch_app_on_monitor_via_shell(explorer, None, elevated, dock, monitor);
    } else {
        launch_app_on_monitor_via_shell(source, window, elevated, dock, monitor);
    }
}

/// `System.AppUserModel.ID` (`{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, 5`).
pub(super) const PKEY_APPUSERMODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9F4C_2855_9F79_4B39_A8D0_E1D4_2DE1_D5F3),
    pid: 5,
};

/// `System.Link.TargetParsingPath` (`{B9B4B3FC-2B51-4A42-B5D8-324146AFCF25}, 2`).
pub(super) const PKEY_LINK_TARGET_PARSING_PATH: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xB9B4_B3FC_2B51_4A42_B5D8_3241_46AF_CF25),
    pid: 2,
};

pub(super) const APPS_FOLDER_CLSID_PREFIX: &str = "::{4234d49b-0245-4df3-b780-3893943456e1}\\";
pub(super) const APPS_FOLDER_PREFIX: &str = "shell:AppsFolder\\";
const EXPLORER_AUMID: &str = "Microsoft.Windows.Explorer";

fn is_packaged_aumid(id: &str) -> bool {
    let Some((family, app)) = id.split_once('!') else {
        return false;
    };
    let Some((name, publisher)) = family.rsplit_once('_') else {
        return false;
    };
    !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
        && publisher.len() == 13
        && publisher.bytes().all(|c| c.is_ascii_alphanumeric())
        && !app.is_empty()
        && app
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c))
}

fn apps_folder_aumid<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    if !value.get(..prefix.len())?.eq_ignore_ascii_case(prefix) {
        return None;
    }
    let id = value[prefix.len()..].trim();
    id.bytes()
        .all(|c| c.is_ascii_alphanumeric() || b".-_!{}".contains(&c))
        .then_some(id)
        .filter(|id| !id.is_empty())
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PinnedApp {
    pub name: String,
    /// Shortcut, executable, or stable AppsFolder launch target.
    pub launch_path: String,
    /// Resolved executable path when available (used to match running windows).
    pub target_exe: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aumid: Option<String>,
    /// Resolved icon source (`shell:AppsFolder\<AUMID>`, custom icon path, resolved `.exe`, or `.lnk`).
    pub icon_source: String,
}

fn pins_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar")
}

unsafe fn read_prop_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    // SAFETY: caller ensures COM STA is initialized and `store` is valid.
    unsafe {
        // windows-rs 0.61 PROPVARIANT has no Drop impl: the caller must clear the variant itself.
        let mut val = store.GetValue(key).ok()?;
        let text = PropVariantToStringAlloc(&val).ok().and_then(|pwstr| {
            let text = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0.cast()));
            text
        });
        let _ = PropVariantClear(&mut val);
        text.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
    }
}

#[derive(Default)]
struct ShortcutMeta {
    target_exe: Option<String>,
    aumid: Option<String>,
    icon_location: Option<String>,
    has_arguments: bool,
}

fn shortcut_target_from_buffer(buffer: &[u16]) -> Option<String> {
    let end = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    let raw = String::from_utf16_lossy(&buffer[..end]);
    let expanded = expand_env_vars(raw.trim());
    let is_windowsapps = expanded.to_ascii_lowercase().contains(r"\windowsapps\");
    (!expanded.is_empty() && (is_windowsapps || PathBuf::from(&expanded).exists()))
        .then_some(expanded)
}

/// Expands an icon location, tolerating paths that do not exist *yet* at pin time.
///
/// A pinned shortcut may point at an icon resource inside a packaged app or a
/// per-user WindowsApps location that is not enumerable by `Path::exists` from
/// this process. Returning `None` for those made the pin fall back to a generic
/// shell icon (the "globe" users report).
fn resolve_icon_location(raw: &str, lnk_path: &str) -> Option<String> {
    let expanded = expand_env_vars(raw.trim());
    if expanded.is_empty() || is_frame_host_spec(&expanded) {
        return None;
    }
    if PathBuf::from(&expanded).exists() || expanded.to_ascii_lowercase().contains(r"\windowsapps\")
    {
        return Some(expanded);
    }
    // IconLocation is sometimes relative to the shortcut itself.
    let shortcut_dir = Path::new(lnk_path).parent()?;
    let relative = shortcut_dir.join(&expanded);
    relative
        .exists()
        .then(|| relative.to_string_lossy().into_owned())
}

fn resolve_shortcut(lnk_path: &str) -> ShortcutMeta {
    // SAFETY: COM STA calls to inspect `.lnk` metadata.
    unsafe {
        let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER)
        else {
            return ShortcutMeta::default();
        };
        let Ok(persist) = link.cast::<IPersistFile>() else {
            return ShortcutMeta::default();
        };
        if persist.Load(&HSTRING::from(lnk_path), STGM_READ).is_err() {
            return ShortcutMeta::default();
        }

        let mut raw_target_buf = [0u16; 1024];
        let raw_target = link
            .GetPath(
                &mut raw_target_buf,
                std::ptr::null_mut(),
                SLGP_RAWPATH.0 as u32,
            )
            .ok()
            .and_then(|()| shortcut_target_from_buffer(&raw_target_buf));
        let target_exe = raw_target.or_else(|| {
            // SLGP_RAWPATH may return an unresolved target. Retry with Shell Link's
            // default path retrieval before giving up on executable identity.
            // IShellLinkW::Resolve is intentionally never called (and SLR_NO_UI
            // does not apply to GetPath, where bit 1 means SLGP_SHORTPATH), so
            // missing or offline targets cannot trigger a shell UI dialog.
            let mut resolved_target_buf = [0u16; 1024];
            link.GetPath(&mut resolved_target_buf, std::ptr::null_mut(), 0)
                .ok()
                .and_then(|()| shortcut_target_from_buffer(&resolved_target_buf))
        });

        let mut icon_buf = [0u16; 1024];
        let mut icon_idx = 0i32;
        let icon_location = if link.GetIconLocation(&mut icon_buf, &mut icon_idx).is_ok() {
            let len = icon_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(icon_buf.len());
            let raw = String::from_utf16_lossy(&icon_buf[..len]);
            resolve_icon_location(&raw, lnk_path).map(|expanded| {
                if icon_idx != 0 {
                    format!("{expanded},{icon_idx}")
                } else {
                    expanded
                }
            })
        } else {
            None
        };

        let mut arguments_buf = [0u16; 2048];
        let arguments = if link.GetArguments(&mut arguments_buf).is_ok() {
            String::from_utf16_lossy(arguments_buf.split(|&c| c == 0).next().unwrap_or_default())
        } else {
            String::new()
        };
        let aumid = link
            .cast::<IPropertyStore>()
            .ok()
            .and_then(|store| {
                let direct = read_prop_string(&store, &PKEY_APPUSERMODEL_ID);
                direct.or_else(|| {
                    let parsing_path = read_prop_string(&store, &PKEY_LINK_TARGET_PARSING_PATH)?;
                    apps_folder_id(&parsing_path).map(str::to_owned)
                })
            })
            .or_else(|| {
                let exe = Path::new(target_exe.as_deref()?).file_name()?.to_str()?;
                if !exe.eq_ignore_ascii_case("explorer.exe") {
                    return None;
                }
                explorer_arguments_aumid(&arguments).map(str::to_owned)
            });

        ShortcutMeta {
            target_exe,
            aumid,
            icon_location,
            has_arguments: !arguments.trim().is_empty(),
        }
    }
}

fn has_extension(path: &str, extension: &str) -> bool {
    Path::new(path.trim())
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
}

/// Fast, pure check for whether a pin click should go through the tray-wake
/// worker.
///
/// Direct `.exe` paths are filtered without I/O or COM. `.lnk` paths return
/// `true` so shortcut resolution runs on the background worker rather than
/// blocking the dock UI thread.
pub fn can_attempt_tray_wake(launch_path: &str) -> bool {
    let path = launch_path.trim();
    if has_extension(path, "exe") {
        return tray_wake_target_from_meta(Some(path), false, None).is_some();
    }
    has_extension(path, "lnk")
}

/// Executable whose tray-resident instance a pin click may wake, if any.
///
/// A plain `.exe` pin wakes itself unless it is a shell, browser, script host,
/// or packaged app. A `.lnk` pin (the form native taskbar pins take) wakes its
/// target only when the shortcut is a plain pointer to that executable:
/// argument-carrying shortcuts (browser profiles and the like) and
/// AUMID/packaged shortcuts keep their launch semantics and must not be
/// collapsed into "wake whatever tray icon that exe owns".
/// Cold launches still execute the original pin path, so shortcut working
/// directory and icon semantics are preserved.
///
/// Shortcut resolution is memoized via `STRING_MEMO` and cleared by
/// [`invalidate_identity_memos`]. UI threads should invoke this on a worker.
pub fn tray_wake_target_exe(launch_path: &str) -> Option<String> {
    let path = launch_path.trim();
    if has_extension(path, "exe") {
        return tray_wake_target_from_meta(Some(path), false, None);
    }
    if !has_extension(path, "lnk") {
        return None;
    }
    let _com = super::com::ComApartment::sta()?;
    memo_resolve(&STRING_MEMO, &format!("tray_wake:{path}"), || {
        let meta = resolve_shortcut(path);
        tray_wake_target_from_meta(
            meta.target_exe.as_deref(),
            meta.has_arguments,
            meta.aumid.as_deref(),
        )
    })
}

fn is_tray_wake_excluded_exe(spec: &str) -> bool {
    if is_frame_host_spec(spec) {
        return true;
    }
    let file = spec.trim().rsplit(['\\', '/']).next().unwrap_or_default();
    let lower = file.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        // Desktop shell host
        "explorer.exe"
            // Multi-instance / profile-based browsers (Chromium list mirrors dock/slots.rs)
            | "chrome.exe"
            | "vivaldi.exe"
            | "msedge.exe"
            | "brave.exe"
            | "opera.exe"
            | "chromium.exe"
            | "arc.exe"
            | "thorium.exe"
            | "firefox.exe"
            | "librewolf.exe"
            | "zen.exe"
            | "waterfox.exe"
            | "floorp.exe"
            // Script, console, and terminal hosts (helper list mirrors dock/tray.rs)
            | "cmd.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "wt.exe"
            | "conhost.exe"
            | "wscript.exe"
            | "cscript.exe"
            | "mshta.exe"
            | "rundll32.exe"
    )
}

fn tray_wake_target_from_meta(
    target_exe: Option<&str>,
    has_arguments: bool,
    aumid: Option<&str>,
) -> Option<String> {
    if has_arguments || aumid.is_some_and(|id| !id.trim().is_empty()) {
        return None;
    }
    let target = target_exe?.trim();
    (has_extension(target, "exe")
        && !is_tray_wake_excluded_exe(target)
        && !target.to_ascii_lowercase().contains(r"\windowsapps\"))
    .then(|| target.to_owned())
}

fn explorer_arguments_aumid(arguments: &str) -> Option<&str> {
    let arguments_lower = arguments.to_ascii_lowercase();
    let start = arguments_lower.find("shell:appsfolder\\")?;
    let target = arguments[start..].split([' ', '"', '\t']).next()?;
    apps_folder_aumid(target, APPS_FOLDER_PREFIX).filter(|id| is_apps_folder_app(id))
}

fn is_apps_folder_app(id: &str) -> bool {
    is_packaged_aumid(id) || id.eq_ignore_ascii_case(EXPLORER_AUMID)
}

pub(super) fn apps_folder_id(spec: &str) -> Option<&str> {
    apps_folder_aumid(spec.trim(), APPS_FOLDER_PREFIX)
        .or_else(|| apps_folder_aumid(spec.trim(), APPS_FOLDER_CLSID_PREFIX))
}

fn is_frame_host_spec(spec: &str) -> bool {
    let file = spec.rsplit(['\\', '/']).next().unwrap_or_default();
    let file = file.split_once(',').map_or(file, |(name, _)| name.trim());
    file.eq_ignore_ascii_case("ApplicationFrameHost.exe")
}

// ---------------------------------------------------------------------------
// Identity resolution memo + resolution counter
// ---------------------------------------------------------------------------
// Resolving a pin spec ([`pin_from_path`]), a packaged AUMID
// ([`resolve_packaged_app`]), a `WindowsApps` executable
// ([`resolve_windowsapps_aumid`]) or a branded sibling icon
// ([`sibling_icon_for_exe`]) touches the filesystem, the package family
// registry or an STA COM shell object. The dock slot rebuild runs these for
// every (group member x slot) and (group member x window) pair on each poll
// tick and shell hook, so the results are memoized per exact spec in a
// bounded process-wide cache: after warm-up a rebuild performs zero real
// resolutions and reduces to in-memory string comparison.

thread_local! {
    /// Real filesystem/COM identity resolutions performed on this thread. Hot
    /// paths (the dock slot rebuild) must keep this constant after warm-up;
    /// the performance regression test observes it around a full rebuild.
    /// Per thread so parallel tests cannot disturb each other's counts.
    static IDENTITY_RESOLUTIONS: Cell<u64> = const { Cell::new(0) };
}

/// Upper bound of memoized specs per value shape; an overflowing map is
/// cleared wholesale (the same policy as the `registered_app_name` cache).
const IDENTITY_MEMO_MAX_ENTRIES: usize = 512;

/// A memo entry older than this is resolved again, so a change no reload or
/// invalidation observed (a manually edited shortcut, a packaged-app update)
/// is picked up within a minute.
const IDENTITY_MEMO_TTL: Duration = Duration::from_secs(60);

type MemoEntry<T> = (Instant, T);
type MemoMap<T> = Mutex<HashMap<String, MemoEntry<T>>>;
type PinMemoMap = MemoMap<Option<PinnedApp>>;

static PIN_MEMO: LazyLock<PinMemoMap> = LazyLock::new(Default::default);
static STRING_MEMO: LazyLock<MemoMap<Option<String>>> = LazyLock::new(Default::default);

/// Number of real (non-memoized) identity resolutions performed so far on
/// the calling thread.
pub fn identity_resolution_count() -> u64 {
    IDENTITY_RESOLUTIONS.with(Cell::get)
}

/// Zeroes [`identity_resolution_count`] for the calling thread.
pub fn reset_identity_resolution_count() {
    IDENTITY_RESOLUTIONS.with(|count| count.set(0));
}

/// Drops every memoized identity so the next lookup re-resolves from the
/// filesystem/package store. The dock calls this whenever settings or pins
/// change (see `load_effective_pins`).
pub fn invalidate_identity_memos() {
    PIN_MEMO
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    STRING_MEMO
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
}

/// One memo lookup: a fresh hit clones the cached value (including cached
/// misses), a miss counts as a real resolution, runs `resolve` and refills.
fn memo_resolve<T: Clone>(
    memo: &Mutex<HashMap<String, (Instant, T)>>,
    key: &str,
    resolve: impl FnOnce() -> T,
) -> T {
    let now = Instant::now();
    let fresh_hit = memo
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(key)
        .filter(|(resolved_at, _)| now.saturating_duration_since(*resolved_at) < IDENTITY_MEMO_TTL)
        .map(|(_, value)| value.clone());
    if let Some(hit) = fresh_hit {
        return hit;
    }
    IDENTITY_RESOLUTIONS.with(|count| count.set(count.get().saturating_add(1)));
    let value = resolve();
    let mut map = memo.lock().unwrap_or_else(PoisonError::into_inner);
    if map.len() >= IDENTITY_MEMO_MAX_ENTRIES {
        map.clear();
    }
    map.insert(key.to_owned(), (now, value.clone()));
    value
}

/// Prefers a branded `.ico` shipped next to a classic executable.
///
/// Many Windows shortcuts (including LibreWolf's taskbar pin) leave
/// `IconLocation` empty, i.e. "use icon index 0 from the target executable".
/// Some builders, LibreWolf in particular, embed a *different* icon at index
/// 0 (a howling-wolf variant) while the familiar branded artwork lives in a
/// sibling `librewolf.ico`. Windows Explorer shows that sibling ico because the
/// Start Menu shortcut points at it, so taskbar buttons should too.
fn sibling_icon_for_exe(exe_path: &str) -> Option<String> {
    memo_resolve(&STRING_MEMO, &format!("icon:{}", exe_path.trim()), || {
        sibling_icon_for_exe_uncached(exe_path)
    })
}

fn sibling_icon_for_exe_uncached(exe_path: &str) -> Option<String> {
    let path = Path::new(exe_path.trim());
    if !path.is_file()
        || !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    let sibling = path.with_file_name(format!("{stem}.ico"));
    sibling
        .is_file()
        .then(|| sibling.to_string_lossy().into_owned())
}

/// Resolves app artwork in AppsFolder, branded sibling icon, executable,
/// shortcut order.
///
/// The executable outranks the shortcut: shell image extraction for a
/// `.lnk` can return a plated tile (small glyph on a square background)
/// even when the executable's own icon is a plain transparent glyph, and
/// that tile is not always recognised as plated. The shortcut stays as a
/// fallback for targets whose executable yields no icon.
pub fn icon_candidates_for_app(
    aumid: Option<&str>,
    exe_path: &str,
    shortcut_path: Option<&str>,
) -> Vec<String> {
    let mut specs = Vec::<String>::with_capacity(3);
    let app_id: Option<String> = aumid
        .map(str::trim)
        .map(|raw| apps_folder_id(raw).unwrap_or(raw))
        .filter(|id| is_apps_folder_app(id))
        .map(str::to_owned)
        .or_else(|| {
            shortcut_path
                .and_then(apps_folder_id)
                .filter(|id| is_apps_folder_app(id))
                .map(str::to_owned)
        })
        .or_else(|| {
            apps_folder_id(exe_path)
                .filter(|id| is_apps_folder_app(id))
                .map(str::to_owned)
        })
        .or_else(|| {
            exe_path
                .to_ascii_lowercase()
                .contains(r"\windowsapps\")
                .then(|| resolve_windowsapps_aumid(exe_path))
                .flatten()
        });
    if let Some(id) = app_id {
        specs.push(format!("{APPS_FOLDER_PREFIX}{id}"));
    }
    if let Some(icon) = sibling_icon_for_exe(exe_path)
        && !specs
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&icon))
    {
        specs.push(icon);
    }
    for spec in [exe_path].into_iter().chain(shortcut_path).map(str::trim) {
        let normalized = apps_folder_id(spec).map(|id| format!("{APPS_FOLDER_PREFIX}{id}"));
        let spec = normalized.as_deref().unwrap_or(spec);
        if !spec.is_empty()
            && !is_frame_host_spec(spec)
            && !specs
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(spec))
        {
            specs.push(spec.to_owned());
        }
    }
    specs
}

fn expand_env_vars(input: &str) -> String {
    let mut out = input.to_owned();
    for var in [
        "LOCALAPPDATA",
        "APPDATA",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "SystemRoot",
        "WINDIR",
        "USERPROFILE",
    ] {
        let token = format!("%{var}%");
        let tok_lower = token.to_lowercase();
        while let Some(pos) = out.to_ascii_lowercase().find(&tok_lower) {
            let Ok(val) = std::env::var(var) else {
                break;
            };
            out.replace_range(pos..pos + token.len(), &val);
        }
    }
    out
}

/// Resolves a `WindowsApps\<PackageFullName>\...` executable path to a packaged app ID.
/// Mirrors `ApplicationIconProvider.TryResolvePackagedAppUserModelId`.
/// Memoized per exact path (see the identity memo section above).
pub fn resolve_windowsapps_aumid(exe_path: &str) -> Option<String> {
    memo_resolve(
        &STRING_MEMO,
        &format!("winapps:{}", exe_path.trim()),
        || resolve_windowsapps_aumid_uncached(exe_path),
    )
}

fn resolve_windowsapps_aumid_uncached(exe_path: &str) -> Option<String> {
    let exe = Path::new(exe_path);
    let package_root = exe.ancestors().skip(1).find(|dir| {
        dir.parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("WindowsApps"))
    })?;
    let [name, _, _, _, publisher] = package_root
        .file_name()?
        .to_str()?
        .split('_')
        .collect::<Vec<_>>()[..]
    else {
        return None;
    };
    let xml = fs::read_to_string(package_root.join("AppxManifest.xml")).ok()?;
    let relative_exe = exe.strip_prefix(package_root).ok()?.to_str()?;
    let app = manifest_app_id(&xml, relative_exe)?;
    let id = format!("{name}_{publisher}!{app}");
    is_packaged_aumid(&id).then_some(id)
}

fn manifest_app_id(xml: &str, relative_exe: &str) -> Option<String> {
    let manifest = roxmltree::Document::parse(xml).ok()?;
    let apps = manifest
        .root_element()
        .children()
        .find(|node| node.tag_name().name() == "Applications")?;
    let entries = apps
        .children()
        .filter(|node| node.tag_name().name() == "Application")
        .filter_map(|node| Some((node.attribute("Id")?, node.attribute("Executable"))));
    let relative_exe = relative_exe.replace('/', "\\");
    let matching_id = entries.clone().find_map(|(id, exe)| {
        exe.filter(|exe| exe.replace('/', "\\").eq_ignore_ascii_case(&relative_exe))
            .map(|_| id)
    });
    matching_id
        .or_else(|| {
            let mut entries = entries;
            let (only_id, _) = entries.next()?;
            entries.next().is_none().then_some(only_id)
        })
        .map(str::to_owned)
}

// ---------------------------------------------------------------------------
// Windows 11 packaged pins (Explorer Taskband\Favorites, reference parity)
// ---------------------------------------------------------------------------

const TASKBAND_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband";
const FAVORITES_VALUE: &str = "Favorites";

use crate::win32_helpers::wide;

/// Raw `HKCU\...\Taskband\Favorites` blob; absent keys simply mean no packaged pins.
fn taskband_favorites() -> Option<Vec<u8>> {
    let key_path = wide(TASKBAND_KEY);
    let value = wide(FAVORITES_VALUE);
    // SAFETY: read-only registry access with NUL-terminated UTF-16 names.
    unsafe {
        let mut key = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, key_path.as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return None;
        }
        let mut size = 0u32;
        let status = RegQueryValueExW(
            key,
            value.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        );
        if status != 0 || size < 4 {
            let _ = RegCloseKey(key);
            return None;
        }
        let mut buffer = vec![0u8; size as usize];
        let mut kind = 0u32;
        let status = RegQueryValueExW(
            key,
            value.as_ptr(),
            std::ptr::null_mut(),
            &mut kind,
            buffer.as_mut_ptr(),
            &mut size,
        );
        let _ = RegCloseKey(key);
        (status == 0 && kind == REG_BINARY).then_some(buffer)
    }
}

/// `(display name, relative executable)` for an `<Application Id="...">` entry.
fn manifest_application(xml: &str, app_id: &str) -> Option<(Option<String>, Option<String>)> {
    let manifest = roxmltree::Document::parse(xml).ok()?;
    let mut display = None;
    let mut executable = None;
    let mut found = false;
    for node in manifest
        .descendants()
        .filter(|n| n.tag_name().name() == "Application")
    {
        if !node
            .attribute("Id")
            .is_some_and(|id| id.eq_ignore_ascii_case(app_id))
        {
            continue;
        }
        let relative = node
            .attribute("Executable")
            .map(str::trim)
            .filter(|exe| !exe.is_empty() && !exe.contains('$') && exe.ends_with(".exe"));
        executable = relative.map(str::to_owned);
        display = node
            .children()
            .find(|n| n.tag_name().name() == "VisualElements")
            .and_then(|n| n.attribute("DisplayName"))
            .map(str::to_owned);
        found = true;
        break;
    }
    if !found {
        return None;
    }
    if display.is_none() {
        display = manifest
            .descendants()
            .find(|n| n.tag_name().name() == "DisplayName")
            .and_then(|n| n.text())
            .map(str::to_owned);
    }
    Some((display, executable))
}

/// Localized name Explorer shows for a shell item: honours the pin folder's
/// `desktop.ini` `LocalizedFileNames` (`File Explorer.lnk` -> "Dosya Gezgini")
/// and resolves the `ms-resource:` display name of a packaged app.
fn shell_display_name(parsing_name: &str) -> Option<String> {
    let _com = super::com::ComApartment::sta();
    // SAFETY: COM is initialized on this thread above; the display-name buffer
    // is allocated by the shell and released with `CoTaskMemFree`.
    let name = unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(parsing_name), None).ok()?;
        let raw = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let name = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0.cast_const().cast()));
        name?
    };
    let name = name.trim();
    let unresolved = is_resource_reference(name) || name.starts_with("@{");
    (!name.is_empty() && !unresolved).then(|| name.to_owned())
}

/// Display name of a classic (non-packaged) app whose explicit AppUserModelID is
/// registered in the shell AppsFolder by a Start-menu shortcut, which is how the
/// Windows taskbar names and draws such windows (Edge/Chrome `--app` windows, for
/// example) instead of using their host executable. Results, including misses, are
/// cached per AUMID so slot rebuilds never repeat the shell lookup.
pub fn registered_app_name(aumid: &str) -> Option<String> {
    const MAX_ENTRIES: usize = 256;
    static NAMES: LazyLock<Mutex<HashMap<String, Option<String>>>> =
        LazyLock::new(Default::default);
    let id = aumid.trim();
    if id.is_empty() || is_apps_folder_app(id) {
        return None;
    }
    let key = id.to_ascii_lowercase();
    if let Some(hit) = NAMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
    {
        return hit.clone();
    }
    // Resolve outside the lock: the shell lookup may touch the Start-menu index.
    let name = shell_display_name(&format!("{APPS_FOLDER_PREFIX}{id}"));
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    if names.len() >= MAX_ENTRIES {
        names.clear();
    }
    names.insert(key, name.clone());
    name
}

fn is_resource_reference(value: &str) -> bool {
    value
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("ms-resource:")
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetPackagesByPackageFamily(
        family: *const u16,
        count: *mut u32,
        names: *mut *mut u16,
        length: *mut u32,
        buffer: *mut u16,
    ) -> i32;
    fn GetPackagePathByFullName(name: *const u16, length: *mut u32, path: *mut u16) -> i32;
}

fn query_registry_sz(subkey: &str, value_name: &str) -> Option<String> {
    use std::os::windows::ffi::OsStringExt;

    let subkey_w = wide(subkey);
    let value_w = wide(value_name);
    let mut hkey = std::ptr::null_mut();
    // SAFETY: read-only HKCU query; handle is closed before returning.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey_w.as_ptr(), 0, KEY_READ, &mut hkey) != 0
            || hkey.is_null()
        {
            return None;
        }
        let mut kind = 0u32;
        let mut byte_len = 0u32;
        let status = RegQueryValueExW(
            hkey,
            value_w.as_ptr(),
            std::ptr::null_mut(),
            &mut kind,
            std::ptr::null_mut(),
            &mut byte_len,
        );
        if status != 0 || kind != REG_SZ || !(2..=65_536).contains(&byte_len) {
            RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u16; (byte_len as usize).div_ceil(2)];
        let status = RegQueryValueExW(
            hkey,
            value_w.as_ptr(),
            std::ptr::null_mut(),
            &mut kind,
            buf.as_mut_ptr().cast(),
            &mut byte_len,
        );
        RegCloseKey(hkey);
        if status != 0 || kind != REG_SZ {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let text = std::ffi::OsString::from_wide(&buf[..end])
            .to_string_lossy()
            .trim()
            .to_owned();
        (!text.is_empty()).then_some(text)
    }
}

fn registry_package_entries(family: &str) -> Vec<(String, PathBuf)> {
    use std::os::windows::ffi::OsStringExt;

    let families_key = format!(
        r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Families\{family}"
    );
    let key_w = wide(&families_key);
    let mut hkey = std::ptr::null_mut();
    let mut full_names = Vec::new();
    // SAFETY: read-only enumeration of HKCU subkeys; handle is closed before returning.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, key_w.as_ptr(), 0, KEY_READ, &mut hkey) == 0
            && !hkey.is_null()
        {
            for index in 0..64u32 {
                let mut name_buf = [0u16; 256];
                let mut name_len = name_buf.len() as u32;
                let status = RegEnumKeyExW(
                    hkey,
                    index,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                if status != 0 {
                    break;
                }
                let name = std::ffi::OsString::from_wide(&name_buf[..name_len as usize])
                    .to_string_lossy()
                    .into_owned();
                if !name.is_empty() {
                    full_names.push(name);
                }
            }
            RegCloseKey(hkey);
        }
    }

    full_names
        .into_iter()
        .filter_map(|full_name| {
            let pkg_key = format!(
                r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages\{full_name}"
            );
            let root = query_registry_sz(&pkg_key, "PackageRootFolder")?;
            Some((full_name, PathBuf::from(root)))
        })
        .collect()
}

pub(super) fn registered_package_entries(family: &str) -> Vec<(String, PathBuf)> {
    use std::os::windows::ffi::OsStringExt;
    use std::ptr::null_mut;

    const INSUFFICIENT_BUFFER: i32 = 122;
    let family_w = wide(family);
    let (mut count, mut length) = (0, 0);
    let mut entries: Vec<(String, PathBuf)> = Vec::new();
    // SAFETY: query required capacities, then provide both output buffers.
    unsafe {
        if GetPackagesByPackageFamily(
            family_w.as_ptr(),
            &mut count,
            null_mut(),
            &mut length,
            null_mut(),
        ) == INSUFFICIENT_BUFFER
            && count <= 1024
            && length <= 262_144
        {
            let mut names = vec![null_mut(); count as usize];
            let mut buffer = vec![0u16; length as usize];
            if GetPackagesByPackageFamily(
                family_w.as_ptr(),
                &mut count,
                names.as_mut_ptr(),
                &mut length,
                buffer.as_mut_ptr(),
            ) == 0
                && let (Some(names), Some(buffer)) =
                    (names.get(..count as usize), buffer.get(..length as usize))
            {
                let base = buffer.as_ptr().addr();
                for &name in names {
                    let Some(name_slice) = package_name_in_buffer(buffer, base, name.addr()) else {
                        continue;
                    };
                    let mut path_len = 0;
                    if GetPackagePathByFullName(name_slice.as_ptr(), &mut path_len, null_mut())
                        != INSUFFICIENT_BUFFER
                        || !(1..=32_768).contains(&path_len)
                    {
                        continue;
                    }
                    let mut path = vec![0u16; path_len as usize];
                    if GetPackagePathByFullName(
                        name_slice.as_ptr(),
                        &mut path_len,
                        path.as_mut_ptr(),
                    ) != 0
                    {
                        continue;
                    }
                    let Some(path) = path.get(..path_len as usize) else {
                        continue;
                    };
                    let end = path.iter().position(|&c| c == 0).unwrap_or(path.len());
                    let full_name_end = name_slice
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(name_slice.len());
                    let full_name = std::ffi::OsString::from_wide(&name_slice[..full_name_end])
                        .to_string_lossy()
                        .into_owned();
                    let root = PathBuf::from(std::ffi::OsString::from_wide(&path[..end]));
                    entries.push((full_name, root));
                }
            }
        }
    }

    if entries.is_empty() {
        entries = registry_package_entries(family);
    }
    entries
}

fn registered_package_roots(family: &str) -> Vec<PathBuf> {
    registered_package_entries(family)
        .into_iter()
        .map(|(_, root)| root)
        .collect()
}

/// Maps the address of a package full name returned by `GetPackagesByPackageFamily` back to a
/// NUL-terminated slice (terminator included) inside `buffer`, whose first unit lives at
/// address `base`. Rejects out-of-range, misaligned and empty or unterminated names.
fn package_name_in_buffer(buffer: &[u16], base: usize, name_addr: usize) -> Option<&[u16]> {
    let offset = name_addr.checked_sub(base)?;
    if offset % std::mem::size_of::<u16>() != 0 {
        return None;
    }
    let tail = buffer.get(offset / std::mem::size_of::<u16>()..)?;
    let end = tail
        .iter()
        .position(|&unit| unit == 0)
        .filter(|&n| n != 0)?;
    Some(&tail[..=end])
}

/// Registered paths first, then inbox and installation-directory fallbacks.
pub(super) fn package_install_roots(family: &str) -> impl Iterator<Item = PathBuf> + use<> {
    let registered = registered_package_roots(family);
    let identity = family
        .rsplit_once('_')
        .map(|(package, publisher)| (package.to_ascii_lowercase(), publisher.to_ascii_lowercase()));
    let inbox = identity
        .as_ref()
        .filter(|(package, publisher)| {
            package == "windows.immersivecontrolpanel" && publisher == "cw5n1h2txyewy"
        })
        .and_then(|_| std::env::var_os("SystemRoot"))
        .map(|root| PathBuf::from(root).join("ImmersiveControlPanel"));

    registered.into_iter().chain(inbox).chain(
        std::iter::once_with(move || {
            let root = std::env::var_os("ProgramFiles")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
                .join("WindowsApps");
            identity
                .and_then(|(package, publisher)| {
                    let prefix = format!("{package}_");
                    let suffix = format!("_{publisher}");
                    let entries = fs::read_dir(root).ok()?;
                    Some(entries.flatten().filter_map(move |entry| {
                        let name = entry.file_name().to_str()?.to_ascii_lowercase();
                        (name.starts_with(&prefix) && name.ends_with(&suffix)).then(|| entry.path())
                    }))
                })
                .into_iter()
                .flatten()
        })
        .flatten(),
    )
}

fn fallback_packaged_name(family: &str, app: &str) -> String {
    let package = family.rsplit_once('_').map_or(family, |(name, _)| name);
    if package.eq_ignore_ascii_case("windows.immersivecontrolpanel") {
        return loc::t(loc::Key::Settings).to_owned();
    }
    if !app.is_empty() && !app.eq_ignore_ascii_case("app") && !app.contains('.') {
        return app.to_owned();
    }
    package
        .rsplit('.')
        .next()
        .filter(|segment| !segment.is_empty())
        .unwrap_or(app)
        .to_owned()
}

/// Resolves a packaged or inbox AUMID to a durable AppsFolder pin.
/// Memoized per exact AUMID (see the identity memo section above).
pub fn resolve_packaged_app(aumid: &str) -> Option<PinnedApp> {
    memo_resolve(&PIN_MEMO, &format!("aumid:{}", aumid.trim()), || {
        resolve_packaged_app_uncached(aumid)
    })
}

fn resolve_packaged_app_uncached(aumid: &str) -> Option<PinnedApp> {
    let launch_path = format!("{APPS_FOLDER_PREFIX}{aumid}");
    if aumid.eq_ignore_ascii_case(EXPLORER_AUMID) {
        return Some(PinnedApp {
            name: loc::t(loc::Key::OpenFileExplorer).to_owned(),
            launch_path: launch_path.clone(),
            target_exe: std::env::var_os("SystemRoot").map(|root| {
                PathBuf::from(root)
                    .join("explorer.exe")
                    .to_string_lossy()
                    .into_owned()
            }),
            aumid: Some(EXPLORER_AUMID.to_owned()),
            icon_source: launch_path,
        });
    }
    if !is_packaged_aumid(aumid) {
        return None;
    }
    let (family, app) = aumid.split_once('!')?;
    // The shell resolves the localized `ms-resource:` display name; the
    // manifest literal and the package-name fallback only cover a shell miss.
    let shell_name = shell_display_name(&launch_path);
    let mut name = shell_name
        .clone()
        .unwrap_or_else(|| fallback_packaged_name(family, app));
    let mut target_exe = None;
    for root in package_install_roots(family) {
        let Ok(xml) = fs::read_to_string(root.join("AppxManifest.xml")) else {
            continue;
        };
        let Some((display, executable)) = manifest_application(&xml, app) else {
            continue;
        };
        if shell_name.is_none()
            && let Some(display) = display.filter(|s| !is_resource_reference(s))
        {
            name = display;
        }
        target_exe = executable.map(|exe| {
            root.join(exe.replace('/', "\\"))
                .to_string_lossy()
                .into_owned()
        });
        break;
    }
    Some(PinnedApp {
        name,
        launch_path: launch_path.clone(),
        target_exe,
        aumid: Some(aumid.to_owned()),
        icon_source: launch_path,
    })
}

/// Imports packaged taskbar pins from the Explorer Taskband registry blob.
/// Windows 11 no longer creates `.lnk` files for Store apps, so this is the
/// only source for their AUMIDs. Missing/unreadable keys yield an empty list.
pub fn import_packaged_pins() -> Vec<PinnedApp> {
    let Some(blob) = taskband_favorites() else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut pins = Vec::new();
    for aumid in extract_aumids(&blob) {
        if !seen.insert(aumid.to_ascii_lowercase()) {
            continue;
        }
        if let Some(pin) = resolve_packaged_app(&aumid) {
            pins.push(pin);
        }
    }
    pins.sort_by_key(|a| a.name.to_lowercase());
    pins
}

/// True when a pin's target is a packaged executable under `WindowsApps`
/// that no longer exists on disk. Windows 11 still leaves the legacy
/// `.lnk` in `User Pinned\TaskBar` after a Store app is unpinned or updated,
/// but the live pin lives only in the Taskband Favorites blob (imported via
/// [`import_packaged_pins`] with the *current* install roots). Whether a
/// `WindowsApps` path exists cannot be decided by a stat from a non-elevated
/// process (its ACLs hide the files), so this uses the same "cannot tell means
/// keep" policy as the cache: a pin is only dropped when its target is outside
/// `WindowsApps` and missing.
fn is_stale_packaged_pin(pin: &PinnedApp) -> bool {
    is_stale_packaged_pin_with(pin, target_still_valid)
}

fn is_stale_packaged_pin_with(pin: &PinnedApp, exists: impl Fn(&str) -> bool) -> bool {
    let Some(exe) = pin.target_exe.as_deref().map(str::trim) else {
        return false;
    };
    if exe.is_empty() || exists(exe) {
        return false;
    }
    let normalized = exe.replace('/', "\\").to_ascii_lowercase();
    normalized.contains(r"\windowsapps\") && !normalized.ends_with(r"\windowsapps")
}

// --- persistent shortcut enrichment cache -----------------------------------
//
// Resolving a `.lnk` through the shell (IShellLinkW, property store, display
// name) costs ~20 ms per pin. That enrichment is a pure function of the
// shortcut file, the UI language and the installed apps, so it is cached on
// disk and validated per entry. The cache is derived-only: the pin list always
// comes from the pinned directory, and any cache failure is a miss - never a
// removed pin. It stores the same user-profile paths the icon cache already
// stores, under the same rust-cache directory.

const PIN_CACHE_SCHEMA: u32 = 1;
const PIN_CACHE_MAX_ENTRIES: usize = 512;
/// Upper bound on the cache file read; a larger file is treated as corrupt.
const PIN_CACHE_MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Bounds staleness when neither the shortcut nor the language changes but the
/// app behind it does (for example a packaged app update keeps the `.lnk`).
const PIN_CACHE_MAX_AGE_SECS: u64 = 30 * 24 * 60 * 60;
/// A pin whose enrichment fell back (no executable, no AUMID) may be a
/// transient COM failure or an app that was just reinstalled, so it is retried
/// far sooner than a complete entry while still being reused within a session.
const PIN_CACHE_FALLBACK_MAX_AGE_SECS: u64 = 60 * 60;

fn pin_cache_path() -> PathBuf {
    opentaskbar_core::paths::rust_cache_dir().join("pin-cache.json")
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|age| age.as_secs())
        .unwrap_or(0)
}

fn file_mtime_ns(meta: &fs::Metadata) -> u128 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|age| age.as_nanos())
        .unwrap_or(0)
}

/// Whether a cached target executable still exists. Packaged apps live under
/// `WindowsApps`, whose ACLs hide the files from non-elevated processes, so a
/// failed stat there means "cannot tell" and must not invalidate the entry.
fn target_still_valid(exe: &str) -> bool {
    if exe.to_ascii_lowercase().contains(r"\windowsapps\") {
        return true;
    }
    Path::new(exe).exists()
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
struct PinCacheEntry {
    schema: u32,
    launch_path: String,
    lnk_len: u64,
    lnk_mtime_ns: u128,
    language: String,
    resolved_at: u64,
    name: String,
    target_exe: Option<String>,
    aumid: Option<String>,
    icon_source: String,
}

#[derive(serde::Deserialize, serde::Serialize)]
struct PinCacheFile {
    schema: u32,
    entries: Vec<PinCacheEntry>,
}

#[derive(Default)]
struct PinCache {
    entries: HashMap<String, PinCacheEntry>,
    dirty: bool,
}

/// Whether an entry may still be reused at `now`. A timestamp in the future
/// (the system clock moved back) counts as expired instead of as age zero, so
/// a clock change can never extend an entry's lifetime; the next resolution
/// rewrites it with the current time. Fallback entries (no target and no
/// AUMID) expire much sooner because they may only reflect a transient
/// failure or an app that has since been installed.
fn entry_fresh(entry: &PinCacheEntry, now: u64) -> bool {
    let max_age = if entry.target_exe.is_none() && entry.aumid.is_none() {
        PIN_CACHE_FALLBACK_MAX_AGE_SECS
    } else {
        PIN_CACHE_MAX_AGE_SECS
    };
    entry.resolved_at <= now && now - entry.resolved_at < max_age
}

impl PinCache {
    fn load(path: &Path) -> Self {
        let mut cache = Self::default();
        let Ok(meta) = fs::metadata(path) else {
            return cache;
        };
        if meta.len() > PIN_CACHE_MAX_BYTES {
            // Oversized: treat it as corrupt, resolve live and rewrite on save.
            cache.dirty = true;
            return cache;
        }
        let Ok(bytes) = fs::read(path) else {
            return cache;
        };
        let Ok(file) = serde_json::from_slice::<PinCacheFile>(&bytes) else {
            // Corrupt cache: resolve live and rewrite it on save.
            cache.dirty = true;
            return cache;
        };
        if file.schema != PIN_CACHE_SCHEMA {
            cache.dirty = true;
            return cache;
        }
        for entry in file.entries {
            if entry.schema != PIN_CACHE_SCHEMA
                || entry.launch_path.is_empty()
                || cache.entries.len() >= PIN_CACHE_MAX_ENTRIES
            {
                // Dropped entries are rewritten on save so they do not linger.
                cache.dirty = true;
                continue;
            }
            cache
                .entries
                .insert(entry.launch_path.to_lowercase(), entry);
        }
        cache
    }

    /// Returns the cached enrichment only when every input it depends on still
    /// matches: schema, full launch path, shortcut length and mtime, UI
    /// language, and a stored target executable that still exists.
    fn cached(
        &self,
        launch_path: &str,
        meta: &fs::Metadata,
        language: &str,
    ) -> Option<&PinCacheEntry> {
        let entry = self.entries.get(&launch_path.to_lowercase())?;
        (entry.schema == PIN_CACHE_SCHEMA
            && entry.language == language
            && entry.lnk_len == meta.len()
            && entry.lnk_mtime_ns == file_mtime_ns(meta)
            && entry.launch_path.eq_ignore_ascii_case(launch_path)
            && entry_fresh(entry, now_unix())
            && entry.target_exe.as_deref().is_none_or(target_still_valid))
        .then_some(entry)
    }

    fn resolve(&mut self, name: String, launch_path: &str) -> PinnedApp {
        let language = loc::language();
        let meta = fs::metadata(launch_path).ok();
        if let Some(meta) = meta.as_ref()
            && let Some(entry) = self.cached(launch_path, meta, language)
        {
            return PinnedApp {
                name: entry.name.clone(),
                launch_path: launch_path.to_owned(),
                target_exe: entry.target_exe.clone(),
                aumid: entry.aumid.clone(),
                icon_source: entry.icon_source.clone(),
            };
        }
        let pin = pin_from_shortcut(name, launch_path);
        if let Some(meta) = meta.as_ref() {
            let entry = PinCacheEntry {
                schema: PIN_CACHE_SCHEMA,
                launch_path: launch_path.to_owned(),
                lnk_len: meta.len(),
                lnk_mtime_ns: file_mtime_ns(meta),
                language: language.to_owned(),
                resolved_at: now_unix(),
                name: pin.name.clone(),
                target_exe: pin.target_exe.clone(),
                aumid: pin.aumid.clone(),
                icon_source: pin.icon_source.clone(),
            };
            let key = launch_path.to_lowercase();
            if self.entries.get(&key) != Some(&entry) {
                self.dirty = true;
            }
            self.evict_for_insert(&key);
            self.entries.insert(key, entry);
        }
        pin
    }

    /// Makes room for one more entry without discarding the whole cache: the
    /// oldest resolved entry goes first, so entries for shortcuts that no
    /// longer exist age out naturally.
    fn evict_for_insert(&mut self, incoming: &str) {
        if self.entries.len() < PIN_CACHE_MAX_ENTRIES || self.entries.contains_key(incoming) {
            return;
        }
        if let Some(oldest) = self
            .entries
            .iter()
            .min_by_key(|(_, entry)| entry.resolved_at)
            .map(|(key, _)| key.clone())
        {
            self.entries.remove(&oldest);
        }
    }

    fn save(&mut self, path: &Path) {
        if !self.dirty {
            return;
        }
        let mut entries: Vec<PinCacheEntry> = self.entries.values().cloned().collect();
        // Stable order keeps rewrites byte-identical when nothing changed.
        entries.sort_by(|a, b| a.launch_path.cmp(&b.launch_path));
        let Ok(json) = serde_json::to_vec(&PinCacheFile {
            schema: PIN_CACHE_SCHEMA,
            entries,
        }) else {
            return;
        };
        let Some(parent) = path.parent() else {
            return;
        };
        if fs::create_dir_all(parent).is_err() {
            return;
        }
        let temporary = parent.join(format!(
            "pin-cache.{}.{}.tmp",
            std::process::id(),
            PIN_CACHE_TMP_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        if fs::write(&temporary, &json).is_err() {
            let _ = fs::remove_file(&temporary);
            return;
        }
        if atomic_replace_file(&temporary, path).is_err() {
            let _ = fs::remove_file(&temporary);
            return;
        }
        self.dirty = false;
    }
}

static PIN_CACHE_TMP_SEQUENCE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Publishes a complete file over `target` in one step so concurrent readers
/// (dock, settings) never observe a torn cache.
fn atomic_replace_file(temporary: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    let from: Vec<u16> = temporary.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<u16> = target.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: both paths are NUL-terminated and stay live for the call.
    if unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn load_pins() -> Vec<PinnedApp> {
    let dir = pins_dir();
    let entries = fs::read_dir(&dir).ok();
    // Resolve `.lnk` shortcuts on this thread's STA; the shared guard balances
    // the initialization (or tolerates a thread already in an apartment).
    let _com = super::com::ComApartment::sta();

    let mut cache = PinCache::load(&pin_cache_path());
    let items: Vec<PinnedApp> = entries
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let is_lnk = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
            if !is_lnk {
                return None;
            }
            let name = path.file_stem()?.to_string_lossy().into_owned();
            let launch_path = path.to_string_lossy().into_owned();
            Some(cache.resolve(name, &launch_path))
        })
        .collect();
    cache.save(&pin_cache_path());

    // Windows 11 stores packaged pins only in the Taskband blob; merge them
    // with `.lnk` pins and keep one row per launch target or normalized AUMID.
    let mut deduped: Vec<PinnedApp> = Vec::with_capacity(items.len());
    for pin in items.into_iter().chain(import_packaged_pins()) {
        if is_stale_packaged_pin(&pin) {
            continue;
        }
        if !deduped
            .iter()
            .any(|existing| pins_share_identity(existing, &pin))
        {
            deduped.push(pin);
        }
    }
    deduped.sort_by_key(|a| a.name.to_lowercase());
    deduped
}

/// Normalized lowercase AUMID for a pin, from `pin.aumid` or an AppsFolder `launch_path`.
pub fn pin_normalized_aumid(pin: &PinnedApp) -> Option<String> {
    pin.aumid
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(|id| apps_folder_id(id).unwrap_or(id).to_ascii_lowercase())
        .or_else(|| apps_folder_id(&pin.launch_path).map(str::to_ascii_lowercase))
}

/// Compares pin paths using the same Unicode lowercasing as stored dock keys.
/// ASCII paths are compared without allocating.
#[must_use]
pub fn eq_ignore_unicode_case(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    a.to_lowercase() == b.to_lowercase()
}

/// True when two pins represent the same app by either normalized `launch_path`
/// or normalized `aumid` (including `shell:AppsFolder\<aumid>`).
pub fn pins_share_identity(a: &PinnedApp, b: &PinnedApp) -> bool {
    let a_path = a.launch_path.trim();
    let b_path = b.launch_path.trim();
    if !a_path.is_empty() && eq_ignore_unicode_case(a_path, b_path) {
        return true;
    }
    if let (Some(a_id), Some(b_id)) = (pin_normalized_aumid(a), pin_normalized_aumid(b))
        && a_id == b_id
    {
        return true;
    }
    // Two shortcuts resolving to the same classic exe are the same app even
    // when neither carries an AUMID (copies of one .lnk dedupe by target).
    // Frame-host and Chrome launcher exes are shared by many distinct apps
    // / profiles, so they never establish identity on their own.
    if let (Some(a_exe), Some(b_exe)) = (a.target_exe.as_deref(), b.target_exe.as_deref()) {
        let a_exe = a_exe.trim();
        let b_exe = b_exe.trim();
        if !a_exe.is_empty()
            && eq_ignore_unicode_case(a_exe, b_exe)
            && !is_frame_host_spec(a_exe)
            && !is_chrome_launcher(a_exe)
        {
            return true;
        }
    }
    false
}

/// True when a saved pin/unpin spec (`launch_path`, `shell:AppsFolder\<aumid>`, or
/// legacy `WindowsApps\...\App.exe`) identifies the same app as `pin`.
pub fn spec_matches_pin(spec: &str, pin: &PinnedApp) -> bool {
    let spec = spec.trim();
    if spec.is_empty() {
        return false;
    }
    if eq_ignore_unicode_case(pin.launch_path.trim(), spec) {
        return true;
    }
    let pin_aumid = pin_normalized_aumid(pin);
    if let Some(pin_aumid) = pin_aumid.as_deref() {
        if let Some(spec_aumid) = apps_folder_id(spec)
            && spec_aumid.eq_ignore_ascii_case(pin_aumid)
        {
            return true;
        }
        if spec.to_ascii_lowercase().contains(r"\windowsapps\")
            && resolve_windowsapps_aumid(spec)
                .is_some_and(|resolved| resolved.eq_ignore_ascii_case(pin_aumid))
        {
            return true;
        }
    }
    // Classic exe pins often carry no AUMID at all; their spec is the exe
    // path itself, matched against the resolved target. A known non-chrome
    // AUMID on a Chrome launcher means a profile shortcut, which a bare
    // chrome.exe spec must not claim.
    if let Some(target_exe) = pin.target_exe.as_deref().map(str::trim)
        && !target_exe.is_empty()
        && !is_frame_host_spec(target_exe)
        && eq_ignore_unicode_case(target_exe, spec)
        && !(is_chrome_launcher(target_exe)
            && pin_aumid.as_deref().is_some_and(|aumid| aumid != "chrome"))
    {
        return true;
    }
    false
}

fn is_chrome_launcher(exe: &str) -> bool {
    Path::new(exe)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.eq_ignore_ascii_case("chrome.exe") || name.eq_ignore_ascii_case("chrome_proxy.exe")
        })
}

fn chrome_target_matches(exe: &str, target: &str) -> bool {
    if !is_chrome_launcher(target) || !Path::new(target).is_file() {
        return false;
    }
    Path::new(exe)
        .parent()
        .zip(Path::new(target).parent())
        .is_some_and(|(left, right)| {
            left.to_string_lossy()
                .eq_ignore_ascii_case(&right.to_string_lossy())
                || fs::canonicalize(left)
                    .ok()
                    .zip(fs::canonicalize(right).ok())
                    .is_some_and(|(left, right)| left == right)
        })
}

fn find_chrome_shortcut(directory: &Path, exe: &str, id: &str, depth: usize) -> Option<String> {
    for entry in fs::read_dir(directory).ok()?.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() && depth > 0 {
            if let Some(found) = find_chrome_shortcut(&path, exe, id, depth - 1) {
                return Some(found);
            }
        } else if kind.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
            && let Some(path) = path.to_str()
        {
            let meta = resolve_shortcut(path);
            if meta.has_arguments
                && meta
                    .aumid
                    .as_deref()
                    .is_some_and(|value| value.eq_ignore_ascii_case(id))
                && meta
                    .target_exe
                    .as_deref()
                    .is_some_and(|target| chrome_target_matches(exe, target))
            {
                return Some(path.to_owned());
            }
        }
    }
    None
}

/// Resolves a split Chrome slot to a shortcut carrying its exact app identity
/// and relaunch arguments. Never substitutes the generic browser executable.
pub fn chrome_pin_target(exe: &str, id: &str, hwnd: usize, pid: u32) -> Option<String> {
    let _com = super::com::ComApartment::sta()?;
    let taskbar = pins_dir();
    if let Some(path) = find_chrome_shortcut(&taskbar, exe, id, 0) {
        return Some(path);
    }
    if let Some(quick_launch) = taskbar.parent().and_then(Path::parent)
        && let Some(path) =
            find_chrome_shortcut(&quick_launch.join("ImplicitAppShortcuts"), exe, id, 2)
    {
        return Some(path);
    }
    // Chrome may already have created an identity-bearing desktop or Start-menu shortcut.
    for (folder, depth) in [
        (FOLDERID_Desktop, 0),
        (FOLDERID_PublicDesktop, 0),
        (FOLDERID_Programs, 4),
        (FOLDERID_CommonPrograms, 4),
    ] {
        // SAFETY: the shell allocates the known-folder string with CoTaskMemAlloc.
        let directory = unsafe {
            let Ok(path) = SHGetKnownFolderPath(&folder, KF_FLAG_DEFAULT, None) else {
                continue;
            };
            let directory = path.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(path.0.cast()));
            directory
        };
        if let Some(path) = directory.and_then(|dir| find_chrome_shortcut(&dir, exe, id, depth)) {
            return Some(path);
        }
    }
    // SAFETY: verify the window's owner and property identity before using its
    // relaunch command. The COM guard outlives the window property store.
    let command = unsafe {
        let mut owner = 0;
        GetWindowThreadProcessId(hwnd as _, &mut owner);
        if owner == 0 || owner != pid {
            return None;
        }
        let store: IPropertyStore = SHGetPropertyStoreForWindow(HWND(hwnd as *mut _)).ok()?;
        let window_id = read_prop_string(&store, &PKEY_APPUSERMODEL_ID)?;
        if !window_id.eq_ignore_ascii_case(id) {
            return None;
        }
        let key = PROPERTYKEY {
            fmtid: PKEY_APPUSERMODEL_ID.fmtid,
            pid: 2,
        };
        read_prop_string(&store, &key)?
    };
    let (target, arguments) = super::startup_registration::parse_run_command(&command);
    let target = target?;
    if arguments.is_empty() || !chrome_target_matches(exe, &target) {
        return None;
    }
    let directory = opentaskbar_core::paths::shared_app_data_dir().join("PinnedShortcuts");
    create_chrome_shortcut(&directory, id, &target, &arguments)
}

fn create_chrome_shortcut(
    directory: &Path,
    id: &str,
    target: &str,
    arguments: &str,
) -> Option<String> {
    // Chrome's AUMIDs are filename-safe. Refuse unexpected IDs rather than
    // deriving a path outside our own shortcut directory.
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    {
        return None;
    }
    fs::create_dir_all(directory).ok()?;
    let path = directory.join(format!("Chrome-{id}.lnk"));
    let path = path.to_str()?;
    // SAFETY: the caller holds a COM apartment; all COM interfaces and the
    // owned property value are released before leaving this function.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.SetPath(&HSTRING::from(target)).ok()?;
        link.SetArguments(&HSTRING::from(arguments)).ok()?;
        if let Some(parent) = Path::new(target).parent() {
            link.SetWorkingDirectory(&HSTRING::from(parent.as_os_str()))
                .ok()?;
        }
        let store = link.cast::<IPropertyStore>().ok()?;
        let value = PROPVARIANT::from(id);
        store.SetValue(&PKEY_APPUSERMODEL_ID, &value).ok()?;
        store.Commit().ok()?;
        link.cast::<IPersistFile>()
            .ok()?
            .Save(&HSTRING::from(path), true)
            .ok()?;
    }
    Some(path.to_owned())
}

fn pin_from_shortcut(name: String, launch_path: &str) -> PinnedApp {
    let meta = resolve_shortcut(launch_path);
    let aumid = meta.aumid.or_else(|| {
        meta.target_exe
            .as_deref()
            .and_then(resolve_windowsapps_aumid)
    });
    let icon_source = if let Some(id) = aumid.as_deref().filter(|id| is_apps_folder_app(id)) {
        format!("{APPS_FOLDER_PREFIX}{id}")
    } else {
        meta.icon_location
            .filter(|loc| !is_frame_host_spec(loc))
            .or_else(|| meta.target_exe.as_deref().and_then(sibling_icon_for_exe))
            .or_else(|| {
                meta.target_exe
                    .clone()
                    .filter(|exe| !is_frame_host_spec(exe))
            })
            .unwrap_or_else(|| launch_path.to_owned())
    };
    PinnedApp {
        name: shell_display_name(launch_path).unwrap_or(name),
        launch_path: launch_path.to_owned(),
        target_exe: meta.target_exe,
        aumid,
        icon_source,
    }
}

/// Builds a pin from a filesystem item or an AppsFolder target.
/// Memoized per exact path (see the identity memo section above).
pub fn pin_from_path(raw_path: &str) -> Option<PinnedApp> {
    memo_resolve(&PIN_MEMO, &format!("pin:{}", raw_path.trim()), || {
        pin_from_path_uncached(raw_path)
    })
}

fn pin_from_path_uncached(raw_path: &str) -> Option<PinnedApp> {
    if let Some(id) = apps_folder_id(raw_path) {
        return resolve_packaged_app(id).or_else(|| {
            let launch_path = format!("{APPS_FOLDER_PREFIX}{id}");
            Some(PinnedApp {
                name: id.to_owned(),
                launch_path: launch_path.clone(),
                target_exe: None,
                aumid: Some(id.to_owned()),
                icon_source: launch_path,
            })
        });
    }
    let path = Path::new(raw_path);
    let name = path.file_stem()?.to_string_lossy().into_owned();
    if let Some(id) = resolve_windowsapps_aumid(raw_path) {
        return resolve_packaged_app(&id).map(|mut pin| {
            if pin.target_exe.is_none() {
                pin.target_exe = Some(raw_path.to_owned());
            }
            pin
        });
    }
    if !path.exists() {
        return None;
    }
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
    {
        let _com = super::com::ComApartment::sta();
        return Some(pin_from_shortcut(name, raw_path));
    }
    Some(PinnedApp {
        name,
        launch_path: raw_path.to_owned(),
        target_exe: Some(raw_path.to_owned()),
        aumid: None,
        icon_source: raw_path.to_owned(),
    })
}

#[cfg(test)]
#[path = "../tests/unit/pins_tests.rs"]
mod tests;
