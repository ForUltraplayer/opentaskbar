//! Reading and invoking Windows Jump Lists.
//!
//! Standalone Rust implementation of the `ApplicationJumpListService` and
//! `NativeJumpListSession`. COM entry points, vtable dispatch and owned data
//! live in this file; only the apartment guard is shared with other platform
//! modules via [`super::com`].
//!
//! # Design notes
//!
//! * The documented `ICustomDestinationList` (IID `6332debf-87b5-4670-90c0-5e57b408a49e`,
//!   CLSID `77f10cf0-3db5-4966-b520-b7c54fd35ed6`) can only *write* jump lists.
//!   Windows 0.61 does not expose `GetAppIDList`/`GetTasks`, so reading uses the
//!   private destination interface (`507101cd-f6ad-46c8-8e20-eeb9e6bac47f`) and
//!   the automatic destination list used by the reference implementation. Methods are
//!   called directly through their vtable slots, exactly like
//!   `ShellComObject.Method<T>(slot)` does in reference.
//! * COM objects never leave this module. A session stores plain, owned launch
//!   descriptors (`target`, `arguments`, `working directory`), so
//!   `invoke_command` is safe on any thread and does not depend on the STA
//!   apartment that created the list.
//! * `invoke_command` uses `ShellExecuteExW` with the target application window
//!   as activation-context owner. This is the documented approximation of the
//!   `IContextMenu::InvokeCommand` path (which additionally handles
//!   activation contexts of packaged apps).
//!
//! Callers should invoke these functions from a worker thread: each call takes
//! a shared `ComApartment::sta()` guard, which balances its own initialization
//! and tolerates a thread that is already initialized (`RPC_E_CHANGED_MODE`).
#![allow(
    clippy::borrow_as_ptr,
    clippy::ref_as_ptr,
    clippy::undocumented_unsafe_blocks
)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::map_unwrap_or,
    clippy::redundant_closure_for_method_calls,
    clippy::struct_field_names
)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use opentaskbar_core::i18n as loc;
use windows::Win32::UI::Shell::{
    IShellItem, IShellLinkW, SHCreateItemFromIDList, SIGDN, SIGDN_DESKTOPABSOLUTEPARSING,
    SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY, SIGDN_URL,
};
use windows::core::{GUID, Interface};

// ---------------------------------------------------------------------------
// Raw Win32 entry points (kept local so this file is self-contained).
// ---------------------------------------------------------------------------

#[link(name = "kernel32")]
unsafe extern "system" {
    fn ExpandEnvironmentStringsW(src: *const u16, dst: *mut u16, size: u32) -> u32;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoCreateInstance(
        class_id: *const GUID,
        outer: *mut c_void,
        context: u32,
        interface_id: *const GUID,
        result: *mut *mut c_void,
    ) -> i32;
    fn CoTaskMemFree(memory: *mut c_void);
    fn PropVariantClear(value: *mut PropVariant) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetPropertyStoreForWindow(
        hwnd: *mut c_void,
        interface_id: *const GUID,
        result: *mut *mut c_void,
    ) -> i32;
    fn SHCreateItemFromParsingName(
        path: *const u16,
        bind_context: *mut c_void,
        interface_id: *const GUID,
        result: *mut *mut c_void,
    ) -> i32;
    fn ShellExecuteExW(info: *mut ShellExecuteInfoW) -> i32;
}

#[link(name = "shlwapi")]
unsafe extern "system" {
    fn SHLoadIndirectString(
        source: *const u16,
        output: *mut u16,
        capacity: u32,
        reserved: *mut c_void,
    ) -> i32;
}

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

const CLSCTX_INPROC_SERVER: u32 = 0x1;

const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_FAIL: i32 = 0x8000_4005u32 as i32;
const E_UNEXPECTED: i32 = 0x8000_ffffu32 as i32;
const REGDB_E_CLASSNOTREG: i32 = 0x8004_0154u32 as i32;
const STG_E_FILENOTFOUND: i32 = 0x8003_0002u32 as i32;
const HRESULT_FROM_WIN32_FILE_NOT_FOUND: i32 = 0x8007_0002u32 as i32;

const VT_BSTR: u16 = 8;
const VT_BOOL: u16 = 11;
const VT_LPWSTR: u16 = 31;
const SLGP_RAWPATH: u32 = 4;
const SW_SHOWNORMAL: i32 = 1;

const MAX_CATEGORIES: u32 = 32;
const MAX_GROUP_ENTRIES: usize = 40;
const MAX_COMMANDS: i32 = 100;
const MAX_SESSIONS: usize = 8;

// Class / interface IDs, verified against windows 0.61 metadata and the reference
// implementation. The documentation-only CLSID is
// 77f10cf0-3db5-4966-b520-b7c54fd35ed6; the private interface below is the
// read side used by Explorer.
const CLSID_DESTINATION: GUID = GUID::from_u128(0x77f1_0cf0_3db5_4966_b520_b7c5_4fd3_5ed6);
const IID_DESTINATION_READ: GUID = GUID::from_u128(0x5071_01cd_f6ad_46c8_8e20_eeb9_e6ba_c47f);
const CLSID_AUTOMATIC: GUID = GUID::from_u128(0xf0ae_1542_f497_484b_a175_a20d_b091_44ba);
const IID_AUTOMATIC_LIST: GUID = GUID::from_u128(0xe9c5_ef8d_fd41_4f72_ba87_eb03_bad5_817c);
const CLSID_APP_RESOLVER: GUID = GUID::from_u128(0x660b_90c8_73a9_4b58_8cae_355b_7f55_341b);
const IID_APP_RESOLVER: GUID = GUID::from_u128(0xde25_675a_72de_44b4_9373_0517_0450_c140);
const IID_IUNKNOWN: GUID = GUID::from_u128(0x0000_0000_0000_0000_c000_0000_0000_0046);
const IID_ISHELLITEM: GUID = GUID::from_u128(0x4382_6d1e_e718_42ee_bc55_a1e2_61c3_7bfe);
const IID_IPROPERTYSTORE: GUID = GUID::from_u128(0x886d_8eeb_8cf2_4446_8d02_cdba_1dbd_cf99);
const IID_ISHELLLINKW: GUID = GUID::from_u128(0x0002_14f9_0000_0000_c000_0000_0000_0046);

// PKEY_AppUserModel_ID, pid 5 / separator pid 6 / relaunch icon pid 3 /
// activation context pid 20 / UWP JumpListItem.Logo pid 29.
const FMTID_APP_USER_MODEL: GUID = GUID::from_u128(0x9f4c_2855_9f79_4b39_a8d0_e1d4_2de1_d5f3);
const KEY_RELAUNCH_ICON: PropertyKey = PropertyKey::new(FMTID_APP_USER_MODEL, 3);
const KEY_APP_ID: PropertyKey = PropertyKey::new(FMTID_APP_USER_MODEL, 5);
const KEY_SEPARATOR: PropertyKey = PropertyKey::new(FMTID_APP_USER_MODEL, 6);
const KEY_PACKAGE_LOGO: PropertyKey = PropertyKey::new(FMTID_APP_USER_MODEL, 29);
// PKEY_Title.
const KEY_TITLE: PropertyKey = PropertyKey::new(
    GUID::from_u128(0xf29f_85e0_4ff9_1068_ab91_0800_2b27_b3d9),
    2,
);
// PKEY_Link_Arguments, Firefox/LibreWolf tasks carry `-private-window` here
// instead of in IShellLinkW::GetArguments.
const KEY_LINK_ARGUMENTS: PropertyKey = PropertyKey::new(
    GUID::from_u128(0x436f_2667_14e2_4feb_b30a_146c_53b5_b674),
    100,
);
// PKEY_Link_TargetParsingPath, fallback target path published by shell links.
const KEY_LINK_TARGET_PARSING_PATH: PropertyKey = PropertyKey::new(
    GUID::from_u128(0xb9b4_b3fc_2b51_4a42_b5d8_3241_46af_cf25),
    2,
);

// ---------------------------------------------------------------------------
// Public data model
// ---------------------------------------------------------------------------

/// Outcome of a jump list read.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum JumpListStatus {
    /// At least one group with entries was read.
    Ready,
    /// The list exists but contains no displayable entries.
    Empty,
    /// No application identity (AppUserModelID) could be resolved.
    IdentityUnavailable,
    /// The shell jump list interfaces are not present on this system.
    Unsupported,
    /// The shell rejected the read with another failure.
    Unavailable,
}

/// Extracted top-down straight-BGRA32 icon bitmap for a Jump List entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpListIcon {
    pub width: u32,
    pub height: u32,
    /// Top-down straight (unpremultiplied) BGRA32 pixels.
    pub pixels: Arc<[u8]>,
}

impl JumpListIcon {
    #[must_use]
    fn from_raw(raw: super::icon_cache::RawIcon) -> Self {
        Self {
            width: raw.width,
            height: raw.height,
            pixels: raw.pixels,
        }
    }
}

/// Owned, thread-safe icon source metadata extracted from a Windows Jump List entry.
///
/// No COM objects or GDI handles are retained here; icons can be looked up from
/// the in-memory cache immediately on the UI thread or resolved asynchronously on
/// a background STA worker thread.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Hash, Serialize)]
pub struct JumpListIconSource {
    /// Explicit icon resource path from `IShellLinkW::GetIconLocation` (env-expanded).
    pub icon_path: String,
    /// 0-based icon index or negative Win32 resource ID from `IShellLinkW::GetIconLocation`.
    pub icon_index: i32,
    /// Resolved target path, shell parsing name (`::{...}`, `shell:AppsFolder\...`), or URL.
    pub target_path: String,
    /// Packaged `AppUserModelID` when present on the item's `IPropertyStore`.
    pub app_user_model_id: String,
    /// Whether this entry belongs to the `Tasks` category (used only for last-resort fallback).
    pub is_task: bool,
    /// Parent application's resolved AUMID or launch path as last-resort fallback for tasks.
    pub fallback_app_id: String,
}

impl JumpListIconSource {
    /// Returns a deterministic, normalized cache key for this icon source, or
    /// `None` when the source carries no resolvable metadata.
    #[must_use]
    pub fn cache_key(&self) -> Option<String> {
        let icon_path = self.icon_path.trim();
        if !icon_path.is_empty() {
            let lower = icon_path.to_ascii_lowercase();
            if lower.starts_with("ms-appx://") || lower.starts_with("ms-appdata://") {
                let pkg = if !self.app_user_model_id.trim().is_empty() {
                    self.app_user_model_id.trim().to_ascii_lowercase()
                } else {
                    self.fallback_app_id.trim().to_ascii_lowercase()
                };
                return Some(format!("jl:pkg:{pkg}|{lower}"));
            }
            return Some(format!("jl:loc:{lower}#{}", self.icon_index));
        }
        let target = self.target_path.trim();
        if !target.is_empty() {
            return Some(format!("jl:tgt:{}", target.to_ascii_lowercase()));
        }
        let aumid = self.app_user_model_id.trim();
        if !aumid.is_empty() {
            return Some(format!("jl:aumid:{}", aumid.to_ascii_lowercase()));
        }
        let fallback = self.fallback_app_id.trim();
        if self.is_task && !fallback.is_empty() {
            return Some(format!("jl:app:{}", fallback.to_ascii_lowercase()));
        }
        None
    }

    /// Pure in-memory cache lookup (zero disk I/O, zero COM); safe on the UI thread.
    #[must_use]
    pub fn lookup_cached_icon(&self, size: u32) -> Option<JumpListIcon> {
        let key = self.cache_key()?;
        super::icon_cache::lookup_memory_cached_raw_sized(&key, size).map(JumpListIcon::from_raw)
    }

    /// Resolves this icon source on a background worker thread and caches the
    /// result in the shared bounded in-memory icon cache.
    #[must_use]
    pub fn resolve_icon(&self, size: u32) -> Option<JumpListIcon> {
        let key = self.cache_key()?;
        if let Some(hit) = super::icon_cache::lookup_memory_cached_raw_sized(&key, size) {
            return Some(JumpListIcon::from_raw(hit));
        }
        let extracted = super::icon_cache::extract_jumplist_icon(
            &self.icon_path,
            self.icon_index,
            &self.target_path,
            &self.app_user_model_id,
            self.is_task,
            &self.fallback_app_id,
            size,
        )?;
        super::icon_cache::insert_memory_cache_sized(&key, size, &extracted);
        Some(JumpListIcon::from_raw(extracted))
    }
}

/// One command of a jump list. `command_id` is only valid for the session id
/// returned by [`read_jump_list`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpListEntry {
    pub command_id: i32,
    pub title: String,
    /// Top-down straight-BGRA32 pixels when already available from cache.
    pub icon: Option<JumpListIcon>,
    /// Owned icon metadata for cache lookup and asynchronous resolution.
    pub icon_source: Option<JumpListIconSource>,
    pub is_separator: bool,
}

/// Source category, independent of its localized display title.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum JumpListGroupKind {
    Tasks,
    Pinned,
    Recent,
    Frequent,
    Custom,
}

/// A named category (Tasks, Recent, Frequent, Pinned, or a custom category).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpListGroup {
    pub kind: JumpListGroupKind,
    pub title: String,
    pub entries: Vec<JumpListEntry>,
}

/// An owned snapshot of an application's jump list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplicationJumpList {
    pub session_id: i64,
    pub status: JumpListStatus,
    pub groups: Vec<JumpListGroup>,
}

/// Reads the jump list for `window_hwnd` (preferred identity/activation source)
/// or, when no window is available, for `shortcut_path`.
///
/// Returns `None` only when neither an owner window nor a shortcut was given;
/// all shell failures are reported through [`JumpListStatus`] instead.
pub fn read_jump_list(
    window_hwnd: usize,
    shortcut_path: Option<&str>,
) -> Option<ApplicationJumpList> {
    if window_hwnd == 0 && shortcut_path.is_none_or(str::is_empty) {
        return None;
    }

    let session_id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let mut commands = HashMap::new();
    let mut groups = Vec::new();
    let mut activation_hwnd = 0usize;

    // Declared first so it is dropped last: every COM object created below is
    // released before CoUninitialize.
    let Some(_sta) = super::com::ComApartment::sta() else {
        return Some(finish(
            session_id,
            JumpListStatus::Unavailable,
            groups,
            commands,
            activation_hwnd,
        ));
    };

    let status = match read_inner(
        window_hwnd,
        shortcut_path,
        &mut groups,
        &mut commands,
        &mut activation_hwnd,
    ) {
        Ok(status) => status,
        Err(hr) if hr == E_NOINTERFACE || hr == REGDB_E_CLASSNOTREG => JumpListStatus::Unsupported,
        Err(_) => JumpListStatus::Unavailable,
    };

    Some(finish(
        session_id,
        status,
        groups,
        commands,
        activation_hwnd,
    ))
}

/// Dispatches a command previously returned by [`read_jump_list`] onto a
/// background worker thread so `ShellExecuteExW` never blocks the caller's UI
/// thread (for example, while elevated items wait on UAC or shell verbs).
///
/// Copies the owned launch descriptor before returning, so the caller may
/// release the session immediately afterward. Uses the target application's
/// window (captured at read time, falling back to `owner_hwnd`) as the
/// ShellExecute activation-context owner when it is still live.
///
/// Returns `false` for unknown/expired sessions, empty targets, or worker
/// spawn failures; shell execution failures (other than `ERROR_CANCELLED`)
/// are logged on the worker thread.
pub fn invoke_command(session_id: i64, command_id: i32, owner_hwnd: usize) -> bool {
    invoke_command_with(session_id, command_id, owner_hwnd, |launch, hwnd| {
        opentaskbar_core::threads::spawn_shared(move || execute_launch(&launch, hwnd))
    })
}

fn take_command_launch(
    session_id: i64,
    command_id: i32,
    owner_hwnd: usize,
) -> Option<(Launch, usize)> {
    let (launch, activation_hwnd) = {
        let sessions = lock_sessions();
        let session = sessions.get(&session_id)?;
        let launch = session.commands.get(&command_id)?.clone();
        let activation_hwnd = session.activation_hwnd;
        drop(sessions);
        (launch, activation_hwnd)
    };
    if launch.target.trim().is_empty() {
        return None;
    }
    let hwnd = if activation_hwnd != 0 {
        activation_hwnd
    } else {
        owner_hwnd
    };
    Some((launch, hwnd))
}

fn invoke_command_with(
    session_id: i64,
    command_id: i32,
    owner_hwnd: usize,
    dispatch: impl FnOnce(Launch, usize) -> std::io::Result<()>,
) -> bool {
    let Some((launch, hwnd)) = take_command_launch(session_id, command_id, owner_hwnd) else {
        return false;
    };
    if let Err(error) = dispatch(launch, hwnd) {
        opentaskbar_core::log::warn(format!(
            "Jump list launch worker could not start ({:?})",
            error.kind()
        ));
        return false;
    }
    true
}

fn execute_launch(launch: &Launch, hwnd: usize) {
    use windows_sys::Win32::Foundation::{ERROR_CANCELLED, GetLastError};
    use windows_sys::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC};
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindow;

    // ShellExecuteExW does not require COM for plain executables, but a valid
    // apartment makes shell extensions, verbs, and activation contexts behave
    // consistently on the worker thread.
    let _sta = super::com::ComApartment::sta();
    if _sta.is_none() {
        opentaskbar_core::log::warn("Jump list launch COM initialization failed");
    }

    let target = wide(&launch.target);
    let arguments = if launch.args.is_empty() {
        Vec::new()
    } else {
        wide(&launch.args)
    };
    let directory = if launch.working_dir.is_empty() {
        Vec::new()
    } else {
        wide(&launch.working_dir)
    };
    // SAFETY: `IsWindow` safely validates a numeric window handle; a stale or
    // destroyed window must not be passed to `ShellExecuteExW`.
    let owner = if hwnd != 0 && unsafe { IsWindow(hwnd as _) != 0 } {
        hwnd as *mut c_void
    } else {
        null_mut()
    };

    // SAFETY: all buffers outlive the synchronous ShellExecuteExW call and the
    // structure's field order matches SHELLEXECUTEINFOW on Windows.
    let launched = unsafe {
        let mut info: ShellExecuteInfoW = zeroed();
        info.cb_size = size_of::<ShellExecuteInfoW>() as u32;
        // SEE_MASK_NOASYNC is required because pooled workers have no message loop
        // and park immediately after the shell handoff completes.
        info.f_mask = SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
        info.hwnd = owner;
        info.lp_file = target.as_ptr();
        info.lp_parameters = if arguments.is_empty() {
            null()
        } else {
            arguments.as_ptr()
        };
        info.lp_directory = if directory.is_empty() {
            null()
        } else {
            directory.as_ptr()
        };
        info.n_show = SW_SHOWNORMAL;
        ShellExecuteExW(&mut info) != 0
    };
    if !launched {
        // SAFETY: called immediately after ShellExecuteExW failed on this thread.
        let error = unsafe { GetLastError() };
        if error != ERROR_CANCELLED {
            opentaskbar_core::log::warn(format!(
                "Jump list command launch failed (win32 error {error})"
            ));
        }
    }
}

/// Releases the launch descriptors associated with `session_id`.
pub fn release_session(session_id: i64) {
    lock_sessions().remove(&session_id);
}

// ---------------------------------------------------------------------------
// Sessions
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Launch {
    target: String,
    args: String,
    working_dir: String,
}

struct Session {
    commands: HashMap<i32, Launch>,
    activation_hwnd: usize,
    retained: bool,
}

static SESSIONS: std::sync::OnceLock<Mutex<HashMap<i64, Session>>> = std::sync::OnceLock::new();
static NEXT_SESSION: AtomicI64 = AtomicI64::new(1);

/// Internal worker argument handled before normal application startup.
pub const WORKER_ARG: &str = "--read-jumplist";

const WORKER_REQUEST_MAX_BYTES: u64 = 64 * 1024;
const WORKER_RESPONSE_MAX_BYTES: usize = 1024 * 1024;

#[derive(Debug, Deserialize, Serialize)]
struct WorkerRequest {
    window_hwnd: usize,
    shortcut_path: Option<String>,
    /// The app's UI language: the helper process starts with the Windows one,
    /// so its group titles ("Frequent", "Pinned destinations") follow this.
    #[serde(default)]
    language: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct WorkerCommand {
    id: i32,
    target: String,
    args: String,
    working_dir: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct WorkerEntry {
    command_id: i32,
    title: String,
    icon_source: Option<JumpListIconSource>,
    is_separator: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct WorkerGroup {
    kind: JumpListGroupKind,
    title: String,
    entries: Vec<WorkerEntry>,
}

#[derive(Debug, Deserialize, Serialize)]
struct WorkerResponse {
    status: JumpListStatus,
    activation_hwnd: usize,
    groups: Vec<WorkerGroup>,
    commands: Vec<WorkerCommand>,
}

/// Reads one bounded request and writes an owned Jump List snapshot for the parent process.
/// The child's process-local command session is transferred as plain launch descriptors.
/// This waits for stdin before doing shell work so the broker can assign a kill-on-close job.
pub fn run_worker() {
    use std::io::{Read, Write};

    let mut input = Vec::new();
    let read_ok = std::io::stdin()
        .take(WORKER_REQUEST_MAX_BYTES + 1)
        .read_to_end(&mut input)
        .is_ok();
    let response = if read_ok && input.len() as u64 <= WORKER_REQUEST_MAX_BYTES {
        serde_json::from_slice::<WorkerRequest>(&input)
            .ok()
            .and_then(|request| {
                if let Some(language) = request.language.as_deref() {
                    loc::set_language(language);
                }
                worker_read(request.window_hwnd, request.shortcut_path.as_deref())
            })
    } else {
        None
    };
    if let Ok(bytes) = serde_json::to_vec(&response)
        && bytes.len() <= WORKER_RESPONSE_MAX_BYTES
    {
        let mut output = std::io::stdout().lock();
        let _ = output.write_all(&bytes);
        let _ = output.flush();
    }
}

fn worker_read(window_hwnd: usize, shortcut_path: Option<&str>) -> Option<WorkerResponse> {
    if shortcut_path.is_some_and(|path| path.encode_utf16().count() > 32_760) {
        return None;
    }
    let jump_list = read_jump_list(window_hwnd, shortcut_path)?;
    let session = lock_sessions().remove(&jump_list.session_id)?;
    let groups = jump_list
        .groups
        .into_iter()
        .map(|group| WorkerGroup {
            kind: group.kind,
            title: group.title,
            entries: group
                .entries
                .into_iter()
                .map(|entry| WorkerEntry {
                    command_id: entry.command_id,
                    title: entry.title,
                    icon_source: entry.icon_source,
                    is_separator: entry.is_separator,
                })
                .collect(),
        })
        .collect();
    let commands = session
        .commands
        .into_iter()
        .map(|(id, launch)| WorkerCommand {
            id,
            target: launch.target,
            args: launch.args,
            working_dir: launch.working_dir,
        })
        .collect();
    Some(WorkerResponse {
        status: jump_list.status,
        activation_hwnd: session.activation_hwnd,
        groups,
        commands,
    })
}

/// Adopts a worker snapshot into this process's bounded command-session registry.
pub fn adopt_worker_result(bytes: &[u8]) -> Option<ApplicationJumpList> {
    let response = parse_worker_result(bytes)?;
    let session_id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let commands = response
        .commands
        .into_iter()
        .map(|command| {
            (
                command.id,
                Launch {
                    target: command.target,
                    args: command.args,
                    working_dir: command.working_dir,
                },
            )
        })
        .collect();
    if !register_session(
        session_id,
        Session {
            commands,
            activation_hwnd: response.activation_hwnd,
            retained: true,
        },
    ) {
        return None;
    }
    Some(ApplicationJumpList {
        session_id,
        status: response.status,
        groups: response
            .groups
            .into_iter()
            .map(|group| JumpListGroup {
                kind: group.kind,
                title: group.title,
                entries: group
                    .entries
                    .into_iter()
                    .map(|entry| JumpListEntry {
                        command_id: entry.command_id,
                        title: entry.title,
                        icon: None,
                        icon_source: entry.icon_source,
                        is_separator: entry.is_separator,
                    })
                    .collect(),
            })
            .collect(),
    })
}

/// Validates a worker snapshot before the caller evicts an existing cache entry.
pub fn worker_result_is_valid(bytes: &[u8]) -> bool {
    parse_worker_result(bytes).is_some()
}

fn parse_worker_result(bytes: &[u8]) -> Option<WorkerResponse> {
    if bytes.len() > WORKER_RESPONSE_MAX_BYTES {
        return None;
    }
    serde_json::from_slice::<Option<WorkerResponse>>(bytes)
        .ok()
        .flatten()
}

fn lock_sessions() -> std::sync::MutexGuard<'static, HashMap<i64, Session>> {
    SESSIONS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn register_session(id: i64, session: Session) -> bool {
    let mut sessions = lock_sessions();
    // Retained sessions are referenced by a live menu or the application cache;
    // never evict their commands while a menu can still invoke them.
    while sessions.len() >= MAX_SESSIONS {
        let oldest = sessions
            .iter()
            .filter(|(_, session)| !session.retained)
            .map(|(id, _)| *id)
            .min();
        let Some(oldest) = oldest else {
            return false;
        };
        sessions.remove(&oldest);
    }
    sessions.insert(id, session);
    true
}

fn finish(
    session_id: i64,
    status: JumpListStatus,
    groups: Vec<JumpListGroup>,
    commands: HashMap<i32, Launch>,
    activation_hwnd: usize,
) -> ApplicationJumpList {
    let registered = register_session(
        session_id,
        Session {
            commands,
            activation_hwnd,
            retained: false,
        },
    );
    ApplicationJumpList {
        session_id,
        status: if registered {
            status
        } else {
            JumpListStatus::Unavailable
        },
        groups: if registered { groups } else { Vec::new() },
    }
}

#[cfg(test)]
mod worker_tests {
    use super::*;

    #[test]
    fn worker_snapshot_adoption_rebuilds_parent_local_command_session() {
        let response = WorkerResponse {
            status: JumpListStatus::Ready,
            activation_hwnd: 42,
            groups: vec![WorkerGroup {
                kind: JumpListGroupKind::Tasks,
                title: "Tasks".to_owned(),
                entries: vec![WorkerEntry {
                    command_id: 7,
                    title: "Open private window".to_owned(),
                    icon_source: Some(JumpListIconSource {
                        icon_path: "browser.exe".to_owned(),
                        icon_index: -2,
                        target_path: "browser.exe".to_owned(),
                        app_user_model_id: String::new(),
                        is_task: true,
                        fallback_app_id: "browser.exe".to_owned(),
                    }),
                    is_separator: false,
                }],
            }],
            commands: vec![WorkerCommand {
                id: 7,
                target: "browser.exe".to_owned(),
                args: "--private-window".to_owned(),
                working_dir: "C:\\Apps".to_owned(),
            }],
        };
        let bytes = serde_json::to_vec(&Some(response)).expect("worker response serializes");
        assert!(worker_result_is_valid(&bytes));
        let snapshot = adopt_worker_result(&bytes).expect("worker response is adopted");

        assert_eq!(snapshot.status, JumpListStatus::Ready);
        assert_eq!(snapshot.groups[0].kind, JumpListGroupKind::Tasks);
        assert_eq!(snapshot.groups[0].entries[0].title, "Open private window");
        assert_eq!(
            snapshot.groups[0].entries[0]
                .icon_source
                .as_ref()
                .map(|source| source.icon_index),
            Some(-2)
        );
        let sessions = lock_sessions();
        let session = sessions
            .get(&snapshot.session_id)
            .expect("adopted session is registered in this process");
        assert_eq!(session.activation_hwnd, 42);
        assert_eq!(
            session.commands.get(&7).map(|launch| (
                launch.target.as_str(),
                launch.args.as_str(),
                launch.working_dir.as_str(),
            )),
            Some(("browser.exe", "--private-window", "C:\\Apps"))
        );
        drop(sessions);
        release_session(snapshot.session_id);
    }

    #[test]
    fn worker_snapshot_rejects_oversized_responses() {
        let bytes = vec![b' '; WORKER_RESPONSE_MAX_BYTES + 1];
        assert!(!worker_result_is_valid(&bytes));
        assert!(adopt_worker_result(&bytes).is_none());
    }

    #[test]
    fn worker_snapshot_rejects_empty_or_malformed_responses() {
        assert!(!worker_result_is_valid(b"null"));
        assert!(!worker_result_is_valid(b"not json"));
    }
}

// ---------------------------------------------------------------------------
// Minimal COM plumbing (no external helper types)
// ---------------------------------------------------------------------------

#[repr(transparent)]
struct ComPtr(*mut c_void);

impl ComPtr {
    /// SAFETY: `class_id`/`interface_id` must describe a real COM class.
    unsafe fn create(class_id: &GUID, interface_id: &GUID) -> Result<Self, i32> {
        let mut raw = null_mut();
        // SAFETY: valid IDs and output pointer; COM is initialized by caller.
        let hr = unsafe {
            CoCreateInstance(
                class_id as *const GUID,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                interface_id as *const GUID,
                &mut raw,
            )
        };
        if hr < 0 {
            // COM transfers ownership only on SUCCEEDED(hr). On failure the out
            // pointer is contractually null and must not be released; its
            // validity is not proven (matching windows_core::Interface::cast).
            return Err(hr);
        }
        if raw.is_null() {
            return Err(E_FAIL);
        }
        Ok(Self(raw))
    }

    /// SAFETY: `raw` must be an add-ref'd pointer to a COM object.
    unsafe fn from_raw(raw: *mut c_void) -> Self {
        Self(raw)
    }

    fn as_ptr(&self) -> *mut c_void {
        self.0
    }

    fn query(&self, interface_id: &GUID) -> Option<Self> {
        if self.0.is_null() {
            return None;
        }
        // SAFETY: `self.0` is a live COM object for the duration of this call.
        let query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
            unsafe { com_method(self.0, 0)? };
        let mut raw = null_mut();
        // On `FAILED(hr)`, COM does not transfer ownership and `raw` must not be released
        // (matching `windows_core::Interface::cast`).
        let hr = unsafe { query(self.0, interface_id as *const GUID, &mut raw) };
        if hr >= 0 && !raw.is_null() {
            Some(Self(raw))
        } else {
            None
        }
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let ptr = self.0;
            self.0 = null_mut();
            // SAFETY: `ptr` owns one COM reference and is released exactly once.
            unsafe { release(ptr) };
        }
    }
}

/// Transfers one owned reference from a raw [`ComPtr`] into a typed Windows
/// interface so new call sites use the generated safe wrappers instead of
/// indexing the COM vtable manually.
fn take_typed_com<T: Interface>(com: ComPtr) -> Option<T> {
    if com.0.is_null() {
        return None;
    }
    // SAFETY: `com` owns a live reference; `from_raw` adopts that reference and
    // `forget` prevents the raw wrapper from releasing it a second time.
    let typed = unsafe { T::from_raw(com.0) };
    std::mem::forget(com);
    Some(typed)
}

/// RAII owner for a block allocated by the COM task allocator, such as a
/// `PIDLIST_ABSOLUTE` from `IShellLinkW::GetIDList` or a shell-returned wide
/// string. Frees it via `CoTaskMemFree` exactly once on drop.
#[repr(transparent)]
struct OwnedCoTaskMem(*mut c_void);

impl OwnedCoTaskMem {
    /// An empty owner that frees nothing.
    const fn none() -> Self {
        Self(null_mut())
    }

    /// SAFETY: `raw` must be null or a task-allocator block owned by nobody else.
    unsafe fn from_raw(raw: *mut c_void) -> Self {
        Self(raw)
    }

    fn as_ptr(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for OwnedCoTaskMem {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the block was allocated by the COM task allocator and is
            // owned solely by this wrapper.
            unsafe { CoTaskMemFree(self.0) };
            self.0 = null_mut();
        }
    }
}

/// # Safety
/// `ptr` must be null or own one live COM reference to release.
unsafe fn release(ptr: *mut c_void) {
    if ptr.is_null() {
        return;
    }
    let Some(release_fn): Option<unsafe extern "system" fn(*mut c_void) -> u32> =
        (unsafe { com_method(ptr, 2) })
    else {
        return;
    };
    // SAFETY: `ptr` is a live COM object; Release is slot 2 on all interfaces.
    let _ = unsafe { release_fn(ptr) };
}

/// Reads a function pointer from a COM vtable slot. Shell vtables are stable
/// ABI tables; the function type must match the slot exactly.
///
/// Null and alignment checks guard against malformed pointers without panicking;
/// they do not by themselves prove mapped memory or ABI compatibility.
unsafe fn com_method<F: Copy>(ptr: *mut c_void, slot: usize) -> Option<F> {
    if ptr.is_null() || size_of::<F>() != size_of::<*const c_void>() {
        return None;
    }
    unsafe {
        let vtable_ptr = ptr.cast::<*const *const c_void>();
        if !vtable_ptr.is_aligned() {
            return None;
        }
        let vtable = vtable_ptr.read();
        if vtable.is_null() || !vtable.is_aligned() {
            return None;
        }
        let method = vtable.add(slot).read();
        if method.is_null() {
            return None;
        }
        Some(std::mem::transmute_copy::<*const c_void, F>(&method))
    }
}

fn hr_ok(hr: i32) -> Result<(), i32> {
    if hr < 0 { Err(hr) } else { Ok(()) }
}

fn missing_list(hr: i32) -> bool {
    hr == STG_E_FILENOTFOUND || hr == HRESULT_FROM_WIN32_FILE_NOT_FOUND
}

// ---------------------------------------------------------------------------
// Native structures
// ---------------------------------------------------------------------------

#[repr(C)]
struct PropertyKey {
    fmtid: GUID,
    pid: u32,
}

impl PropertyKey {
    const fn new(fmtid: GUID, pid: u32) -> Self {
        Self { fmtid, pid }
    }
}

/// `PROPVARIANT`: 16-byte header + 16-byte union (24 bytes on x64).
#[repr(C)]
struct PropVariant {
    vt: u16,
    reserved1: u16,
    reserved2: u16,
    reserved3: u16,
    data: [u64; 2],
}

/// `KNOTIFICATION` layout used by the private destination list's GetCategory.
/// Windows fills this struct by offset, so the padding/reserved fields must stay.
#[repr(C)]
struct Category {
    category_type: i32,
    padding: i32,
    name_or_kind: usize,
    reserved: [u64; 6],
}

/// `SHELLEXECUTEINFOW` (112 bytes on x64). Reserved fields must be present
/// because Windows reads them by offset.
#[repr(C)]
struct ShellExecuteInfoW {
    cb_size: u32,
    f_mask: u32,
    hwnd: *mut c_void,
    lp_verb: *const u16,
    lp_file: *const u16,
    lp_parameters: *const u16,
    lp_directory: *const u16,
    n_show: i32,
    h_inst_app: *mut c_void,
    lp_id_list: *mut c_void,
    lp_class: *const u16,
    hkey_class: *mut c_void,
    dw_hot_key: u32,
    h_icon: *mut c_void,
    h_process: *mut c_void,
}

// ---------------------------------------------------------------------------
// String helpers
// ---------------------------------------------------------------------------

use crate::win32_helpers::wide;

fn from_wide(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: callers pass a shell-owned, nul-terminated wide string. The
    // length cap prevents runaway reads from malformed output pointers.
    unsafe {
        let mut len = 0usize;
        while len < 32_768 && *ptr.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }
}

fn from_wide_buffer(buffer: &[u16]) -> String {
    let len = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..len])
}

/// Expands `%ENV%` references in paths returned by `IShellLinkW` (`SLGP_RAWPATH`,
/// `GetWorkingDirectory`, `GetIconLocation`). Leaves strings without `%` untouched.
fn expand_env_vars(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let src = wide(text);
    // SAFETY: `src` is NUL-terminated; first call queries required capacity.
    let needed = unsafe { ExpandEnvironmentStringsW(src.as_ptr(), null_mut(), 0) };
    if needed == 0 || needed > 32_768 {
        return text.to_owned();
    }
    let mut dst = vec![0u16; needed as usize];
    // SAFETY: `dst` has capacity `needed` wide chars including NUL terminator.
    let written = unsafe { ExpandEnvironmentStringsW(src.as_ptr(), dst.as_mut_ptr(), needed) };
    if written == 0 {
        return text.to_owned();
    }
    from_wide_buffer(&dst)
}

/// Normalizes an icon path from `IShellLinkW::GetIconLocation`: strips surrounding
/// quotes, expands environment variables, and resolves relative paths with a
/// directory component against `working_dir` or `target`'s parent directory.
fn normalize_icon_path(raw: &str, working_dir: &str, target: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let expanded = expand_env_vars(trimmed);
    let candidate = Path::new(&expanded);
    if !candidate.is_absolute() && expanded.contains(['\\', '/']) {
        if !working_dir.is_empty() {
            let joined = Path::new(working_dir).join(candidate);
            if joined.exists() {
                return joined.to_string_lossy().into_owned();
            }
        }
        if let Some(parent) = Path::new(target).parent()
            && !parent.as_os_str().is_empty()
        {
            let joined = parent.join(candidate);
            if joined.exists() {
                return joined.to_string_lossy().into_owned();
            }
        }
    }
    expanded
}

/// Expands indirect strings such as `@%SystemRoot%\system32\shell32.dll,-id`.
fn resolve_text(text: String) -> String {
    if !text.starts_with('@') {
        return text;
    }
    let source = wide(&text);
    let mut output = vec![0u16; 1024];
    // SAFETY: both buffers outlive the call.
    let hr = unsafe {
        SHLoadIndirectString(
            source.as_ptr(),
            output.as_mut_ptr(),
            output.len() as u32,
            null_mut(),
        )
    };
    if hr < 0 {
        return text;
    }
    let resolved = from_wide_buffer(&output);
    if resolved.is_empty() { text } else { resolved }
}

// ---------------------------------------------------------------------------
// Property store helpers
// ---------------------------------------------------------------------------

/// Maps the result of an `IPropertyStore::GetValue` call and clears the
/// returned `PROPVARIANT` exactly once, including when `GetValue` fails.
/// The COM contract leaves the variant empty on failure, but a non-conforming
/// store could still have written contents; clearing them costs nothing.
fn take_prop_variant<T>(
    get_value_result: i32,
    value: &mut PropVariant,
    map: impl FnOnce(&PropVariant) -> Option<T>,
) -> Option<T> {
    let result = if get_value_result < 0 {
        None
    } else {
        map(value)
    };
    // SAFETY: `value` was zero-initialized before `GetValue` and is cleared
    // exactly once here; `PropVariantClear` resets it to `VT_EMPTY`.
    let _ = unsafe { PropVariantClear(value) };
    result
}

/// SAFETY: COM STA is initialized and `store` is a live IPropertyStore.
unsafe fn read_prop_string(store: &ComPtr, key: &PropertyKey) -> Option<String> {
    let get_value: unsafe extern "system" fn(
        *mut c_void,
        *const PropertyKey,
        *mut PropVariant,
    ) -> i32 = unsafe { com_method(store.as_ptr(), 5)? };
    let mut value: PropVariant = unsafe { zeroed() };
    // SAFETY: `value` is correctly laid out and cleared by `take_prop_variant`.
    let hr = unsafe { get_value(store.as_ptr(), key as *const PropertyKey, &mut value) };
    take_prop_variant(hr, &mut value, |value| {
        if value.vt == VT_LPWSTR || value.vt == VT_BSTR {
            Some(from_wide(value.data[0] as *const u16))
        } else {
            None
        }
    })
}

/// SAFETY: COM STA is initialized and `store` is a live IPropertyStore.
unsafe fn read_prop_bool(store: &ComPtr, key: &PropertyKey) -> Option<bool> {
    let get_value: unsafe extern "system" fn(
        *mut c_void,
        *const PropertyKey,
        *mut PropVariant,
    ) -> i32 = unsafe { com_method(store.as_ptr(), 5)? };
    let mut value: PropVariant = unsafe { zeroed() };
    // SAFETY: `value` is correctly laid out and cleared by `take_prop_variant`.
    let hr = unsafe { get_value(store.as_ptr(), key as *const PropertyKey, &mut value) };
    take_prop_variant(hr, &mut value, |value| {
        Some(value.vt == VT_BOOL && (value.data[0] as u16 as i16) != 0)
    })
}

#[cfg(test)]
mod prop_variant_tests {
    use std::cell::Cell;
    use std::ffi::c_void;
    use std::mem::zeroed;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use windows::core::{BSTR, GUID};

    use super::*;

    const VT_UNKNOWN: u16 = 13;

    /// Builds a `VT_BSTR` variant that owns `text`, returning the variant and
    /// the raw BSTR pointer so tests can verify the payload they handed over.
    fn owned_bstr_variant(text: &str) -> (PropVariant, *const u16) {
        let raw = BSTR::from(text).into_raw();
        // SAFETY: a zeroed PROPVARIANT is VT_EMPTY and valid.
        let mut value: PropVariant = unsafe { zeroed() };
        value.vt = VT_BSTR;
        value.data[0] = raw as usize as u64;
        (value, raw)
    }

    #[test]
    fn failed_get_value_clears_the_variant_without_mapping() {
        let (mut value, raw) = owned_bstr_variant("synthetic payload");
        let mapped_called = Cell::new(false);
        let mapped = take_prop_variant(E_FAIL, &mut value, |value| {
            mapped_called.set(true);
            assert_eq!(value.vt, VT_BSTR);
            assert_eq!(value.data[0], raw as usize as u64);
            Some(1)
        });
        assert!(!mapped_called.get());
        assert_eq!(mapped, None);
        // PropVariantClear resets vt to VT_EMPTY (0), proving it ran, and frees
        // the owned BSTR.
        assert_eq!(value.vt, 0);
    }

    #[test]
    fn successful_get_value_maps_and_clears_the_variant() {
        let (mut value, raw) = owned_bstr_variant("synthetic payload");
        let mapped = take_prop_variant(0, &mut value, |value| {
            assert_eq!(value.vt, VT_BSTR);
            assert_eq!(value.data[0], raw as usize as u64);
            Some(from_wide(value.data[0] as *const u16))
        });
        assert_eq!(mapped.as_deref(), Some("synthetic payload"));
        assert_eq!(value.vt, 0);
    }

    // A minimal COM object whose Release is observable. A VT_UNKNOWN payload is
    // an owned reference, so the release count distinguishes a leaked reference
    // (0), a correct clear (1) and a double release (2).
    #[repr(C)]
    struct FakeUnknown {
        vtable: *const FakeVtbl,
    }

    #[repr(C)]
    struct FakeVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
    }

    static RELEASES: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "system" fn query_interface(
        _this: *mut c_void,
        _iid: *const GUID,
        _out: *mut *mut c_void,
    ) -> i32 {
        E_NOINTERFACE
    }

    unsafe extern "system" fn add_ref(_this: *mut c_void) -> u32 {
        1
    }

    unsafe extern "system" fn release(_this: *mut c_void) -> u32 {
        RELEASES.fetch_add(1, Ordering::SeqCst);
        0
    }

    static FAKE_VTBL: FakeVtbl = FakeVtbl {
        query_interface,
        add_ref,
        release,
    };

    fn unknown_variant(fake: &FakeUnknown) -> PropVariant {
        // SAFETY: a zeroed PROPVARIANT is VT_EMPTY and valid.
        let mut value: PropVariant = unsafe { zeroed() };
        value.vt = VT_UNKNOWN;
        value.data[0] = (fake as *const FakeUnknown) as usize as u64;
        value
    }

    #[test]
    fn clear_releases_an_owned_interface_exactly_once() {
        let fake = FakeUnknown { vtable: &FAKE_VTBL };

        RELEASES.store(0, Ordering::SeqCst);
        let mut value = unknown_variant(&fake);
        assert_eq!(take_prop_variant(0, &mut value, |_| Some(())), Some(()));
        assert_eq!(value.vt, 0);
        assert_eq!(RELEASES.load(Ordering::SeqCst), 1);

        RELEASES.store(0, Ordering::SeqCst);
        let mut value = unknown_variant(&fake);
        assert_eq!(take_prop_variant(E_FAIL, &mut value, |_| Some(())), None);
        assert_eq!(value.vt, 0);
        assert_eq!(RELEASES.load(Ordering::SeqCst), 1);
    }
}

// ---------------------------------------------------------------------------
// Identity resolution
// ---------------------------------------------------------------------------

fn resolve_identity(window: usize, shortcut: Option<&str>) -> Option<String> {
    // SAFETY: COM STA is initialized by `read_jump_list`.
    unsafe {
        if window != 0 {
            let mut raw = null_mut();
            let hr = SHGetPropertyStoreForWindow(
                window as *mut c_void,
                &IID_IPROPERTYSTORE as *const GUID,
                &mut raw,
            );
            if hr >= 0 && !raw.is_null() {
                let store = ComPtr::from_raw(raw);
                if let Some(id) = read_prop_string(&store, &KEY_APP_ID)
                    && !id.trim().is_empty()
                {
                    return Some(id);
                }
            }
        }

        let resolver = ComPtr::create(&CLSID_APP_RESOLVER, &IID_APP_RESOLVER).ok()?;
        let mut id_ptr: *mut u16 = null_mut();

        if window != 0 {
            // IApplicationResolver::ResolveWindow (private shell interface).
            let resolve: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                *mut *mut u16,
                isize,
                isize,
                isize,
            ) -> i32 = com_method(resolver.as_ptr(), 5)?;
            hr_ok(resolve(
                resolver.as_ptr(),
                window as *mut c_void,
                &mut id_ptr,
                0,
                0,
                0,
            ))
            .ok()?;
        } else {
            let path = shortcut?;
            // IApplicationResolver::ResolveShortcut (private shell interface).
            let path = wide(path);
            let mut item = null_mut();
            let hr = SHCreateItemFromParsingName(
                path.as_ptr(),
                null_mut(),
                &IID_ISHELLITEM as *const GUID,
                &mut item,
            );
            hr_ok(hr).ok()?;
            if item.is_null() {
                return None;
            }
            let item = ComPtr::from_raw(item);
            let resolve: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut u16) -> i32 =
                com_method(resolver.as_ptr(), 3)?;
            hr_ok(resolve(resolver.as_ptr(), item.as_ptr(), &mut id_ptr)).ok()?;
        }

        if id_ptr.is_null() {
            return None;
        }
        let id = from_wide(id_ptr);
        CoTaskMemFree(id_ptr.cast());
        (!id.trim().is_empty()).then_some(id)
    }
}

// ---------------------------------------------------------------------------
// Reading the list
// ---------------------------------------------------------------------------

fn read_inner(
    window: usize,
    shortcut: Option<&str>,
    groups: &mut Vec<JumpListGroup>,
    commands: &mut HashMap<i32, Launch>,
    activation_hwnd: &mut usize,
) -> Result<JumpListStatus, i32> {
    if size_of::<usize>() != 8 {
        return Ok(JumpListStatus::Unsupported);
    }

    let Some(app_id) = resolve_identity(window, shortcut) else {
        return Ok(JumpListStatus::IdentityUnavailable);
    };
    *activation_hwnd = window;

    if app_id.eq_ignore_ascii_case(EXPLORER_APP_ID)
        && let Some(folders) = read_quick_access_folders()
    {
        let mut next_command = 1i32;
        groups.extend(quick_access_groups(
            folders,
            &app_id,
            commands,
            &mut next_command,
        ));
        return Ok(if groups.is_empty() {
            JumpListStatus::Empty
        } else {
            JumpListStatus::Ready
        });
    }

    let app_id_wide = wide(&app_id);
    let destination = unsafe { ComPtr::create(&CLSID_DESTINATION, &IID_DESTINATION_READ) }?;

    // SetAppID (private destination interface, slot 4). Note: the documented
    // ICustomDestinationList has the same slot, but no read-side methods.
    let set_app_id: unsafe extern "system" fn(*mut c_void, *const u16) -> i32 =
        unsafe { com_method(destination.as_ptr(), 4) }.ok_or(E_UNEXPECTED)?;
    hr_ok(unsafe { set_app_id(destination.as_ptr(), app_id_wide.as_ptr()) })?;

    let fallback_app_id = if app_id.contains('!') {
        app_id.clone()
    } else if let Some(path) = shortcut.filter(|s| !s.trim().is_empty()) {
        path.trim().to_owned()
    } else {
        app_id.clone()
    };

    let mut next_command = 1i32;
    let automatic = unsafe { ComPtr::create(&CLSID_AUTOMATIC, &IID_AUTOMATIC_LIST) }.ok();
    if let Some(auto) = automatic.as_ref() {
        // InitializeAutomatic (slot 3).
        let initialize: Option<
            unsafe extern "system" fn(*mut c_void, *const u16, *mut c_void, *mut c_void) -> i32,
        > = unsafe { com_method(auto.as_ptr(), 3) };
        if let Some(initialize) = initialize {
            let _ =
                unsafe { initialize(auto.as_ptr(), app_id_wide.as_ptr(), null_mut(), null_mut()) };
            let pinned_title = loc::t(loc::Key::JumpListPinnedDestinations);
            add_automatic(
                auto,
                0,
                pinned_title,
                &fallback_app_id,
                groups,
                commands,
                &mut next_command,
            );
        }
    }

    // GetCount (slot 6).
    let get_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
        unsafe { com_method(destination.as_ptr(), 6) }.ok_or(E_UNEXPECTED)?;
    let mut count = 0u32;
    let hr = unsafe { get_count(destination.as_ptr(), &mut count) };
    if missing_list(hr) {
        count = 0;
    } else {
        hr_ok(hr)?;
    }
    if count > MAX_CATEGORIES {
        return Err(E_UNEXPECTED);
    }

    let mut has_known_category = false;
    for index in 0..count {
        if next_command >= MAX_COMMANDS {
            break;
        }

        // GetCategory (slot 7). The structure is a union: for known
        // categories `name_or_kind` holds an integer kind, otherwise a
        // taskbar-allocated wide string that must be freed.
        let get_category: unsafe extern "system" fn(*mut c_void, u32, i32, *mut Category) -> i32 =
            unsafe { com_method(destination.as_ptr(), 7) }.ok_or(E_UNEXPECTED)?;
        let mut category: Category = unsafe { zeroed() };
        hr_ok(unsafe { get_category(destination.as_ptr(), index, 1, &mut category) })?;

        // Only a custom category (type 0) owns the wide-string union member;
        // hold it in an RAII owner so every exit path, including `?`, frees it.
        let name = if category.category_type == 0 {
            // SAFETY: the shell allocated this string with the task allocator
            // and transfers its ownership to the caller.
            unsafe { OwnedCoTaskMem::from_raw(category.name_or_kind as *mut c_void) }
        } else {
            OwnedCoTaskMem::none()
        };
        match category.category_type {
            1 => {
                let kind = category.name_or_kind as i32;
                match kind {
                    1 | 2 => {
                        has_known_category = true;
                        if let Some(auto) = automatic.as_ref() {
                            let title = if kind == 1 {
                                loc::t(loc::Key::Frequent)
                            } else {
                                loc::t(loc::Key::Recent)
                            };
                            add_automatic(
                                auto,
                                3 - kind,
                                title,
                                &fallback_app_id,
                                groups,
                                commands,
                                &mut next_command,
                            );
                        }
                    }
                    _ => {}
                }
            }
            0 | 2 => {
                let title = if category.category_type == 2 {
                    loc::t(loc::Key::Tasks).to_owned()
                } else {
                    resolve_text(from_wide(name.as_ptr() as *const u16))
                };
                // EnumerateCategory (slot 9) returns an IObjectArray.
                let enumerate: unsafe extern "system" fn(
                    *mut c_void,
                    u32,
                    *const GUID,
                    *mut *mut c_void,
                ) -> i32 = unsafe { com_method(destination.as_ptr(), 9) }.ok_or(E_UNEXPECTED)?;
                let mut array_ptr = null_mut();
                hr_ok(unsafe {
                    enumerate(
                        destination.as_ptr(),
                        index,
                        &IID_IUNKNOWN as *const GUID,
                        &mut array_ptr,
                    )
                })?;
                if !array_ptr.is_null() {
                    let array = unsafe { ComPtr::from_raw(array_ptr) };
                    let kind = if category.category_type == 2 {
                        JumpListGroupKind::Tasks
                    } else {
                        JumpListGroupKind::Custom
                    };
                    add_group(
                        kind,
                        &title,
                        &array,
                        &fallback_app_id,
                        groups,
                        commands,
                        &mut next_command,
                    )?;
                }
            }
            _ => {}
        }
    }

    if !has_known_category && let Some(auto) = automatic.as_ref() {
        let recent_title = loc::t(loc::Key::Recent);
        add_automatic(
            auto,
            1,
            recent_title,
            &fallback_app_id,
            groups,
            commands,
            &mut next_command,
        );
    }

    Ok(if groups.is_empty() {
        JumpListStatus::Empty
    } else {
        JumpListStatus::Ready
    })
}

// ---------------------------------------------------------------------------
// File Explorer Quick Access
// ---------------------------------------------------------------------------

/// AppUserModelID of File Explorer windows.
const EXPLORER_APP_ID: &str = "Microsoft.Windows.Explorer";
/// Quick Access "frequent folders" view: pinned folders, then frequently used ones.
/// Explorer's own taskbar jump list shows these instead of automatic destinations.
const QUICK_ACCESS_FOLDERS: &str = "shell:::{3936E9E4-D92C-4EEE-A85A-BC16D5EA0819}";
/// Frequent folders shown, matching the taskbar's default jump list length.
const MAX_FREQUENT_FOLDERS: usize = 10;

/// One Quick Access folder: display name, shell parsing name and pinned state.
#[derive(Clone, Debug, PartialEq, Eq)]
struct QuickAccessFolder {
    title: String,
    target: String,
    pinned: bool,
}

/// Splits Quick Access folders into the Pinned and Frequent groups Explorer shows.
fn quick_access_groups(
    folders: Vec<QuickAccessFolder>,
    fallback_app_id: &str,
    commands: &mut HashMap<i32, Launch>,
    next_command: &mut i32,
) -> Vec<JumpListGroup> {
    let mut pinned = Vec::new();
    let mut frequent = Vec::new();
    for folder in folders {
        let entries = if folder.pinned {
            &mut pinned
        } else {
            &mut frequent
        };
        let limit = if folder.pinned {
            MAX_GROUP_ENTRIES
        } else {
            MAX_FREQUENT_FOLDERS
        };
        if *next_command > MAX_COMMANDS || entries.len() >= limit {
            continue;
        }
        let id = *next_command;
        *next_command += 1;
        let icon_source = JumpListIconSource {
            target_path: folder.target.clone(),
            app_user_model_id: fallback_app_id.to_owned(),
            fallback_app_id: fallback_app_id.to_owned(),
            ..Default::default()
        };
        commands.insert(
            id,
            Launch {
                target: folder.target,
                args: String::new(),
                working_dir: String::new(),
            },
        );
        entries.push(JumpListEntry {
            command_id: id,
            title: folder.title,
            icon: None,
            icon_source: Some(icon_source),
            is_separator: false,
        });
    }
    [
        (
            JumpListGroupKind::Pinned,
            "JumpListPinnedDestinations",
            pinned,
        ),
        (JumpListGroupKind::Frequent, "Frequent", frequent),
    ]
    .into_iter()
    .filter(|(_, _, entries)| !entries.is_empty())
    .map(|(kind, title_key, entries)| JumpListGroup {
        kind,
        title: loc::t(title_key).to_owned(),
        entries,
    })
    .collect()
}

/// Reads Explorer's Quick Access folders. `None` means the query failed, so the
/// caller can fall back to Explorer's normal jump list; `Some(empty)` means the
/// Quick Access view really has no folders.
fn read_quick_access_folders() -> Option<Vec<QuickAccessFolder>> {
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::CoTaskMemFree as co_task_mem_free;
    use windows::Win32::UI::Shell::PropertiesSystem::PSGetPropertyKeyFromName;
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, IEnumShellItems, IShellItem, IShellItem2, SHCreateItemFromParsingName,
        SIGDN, SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY,
    };
    use windows::core::{HSTRING, Interface, w};

    fn display_name(item: &IShellItem, kind: SIGDN) -> Option<String> {
        // SAFETY: the returned buffer is owned by the caller and freed below.
        let name = unsafe { item.GetDisplayName(kind) }.ok()?;
        let text = unsafe { name.to_string() }.ok();
        unsafe { co_task_mem_free(Some(name.0.cast())) };
        text.filter(|value| !value.trim().is_empty())
    }

    let mut folders = Vec::new();
    // SAFETY: COM STA is initialized by `read_jump_list`; every interface is
    // reference counted and released when dropped.
    unsafe {
        let Ok(root) = SHCreateItemFromParsingName::<_, _, IShellItem>(
            &HSTRING::from(QUICK_ACCESS_FOLDERS),
            None,
        ) else {
            return None;
        };
        let Ok(items) = root.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else {
            return None;
        };
        let mut pinned_key = PROPERTYKEY::default();
        let has_pinned_key =
            PSGetPropertyKeyFromName(w!("System.Home.IsPinned"), &mut pinned_key).is_ok();
        while folders.len() < MAX_GROUP_ENTRIES + MAX_FREQUENT_FOLDERS {
            let mut slot = [None];
            let mut fetched = 0u32;
            match items.Next(&mut slot, Some(&mut fetched)) {
                Ok(()) if fetched > 0 => {}
                // Exhausted normally.
                Ok(()) => break,
                // A partial enumeration is a failed query; the caller must fall
                // back to Explorer's normal jump list rather than show half of it.
                Err(_) => return None,
            }
            let Some(item) = slot[0].take() else {
                break;
            };
            let (Some(title), Some(target)) = (
                display_name(&item, SIGDN_NORMALDISPLAY),
                display_name(&item, SIGDN_DESKTOPABSOLUTEPARSING),
            ) else {
                continue;
            };
            let pinned = has_pinned_key
                && item
                    .cast::<IShellItem2>()
                    .and_then(|item| item.GetBool(&pinned_key))
                    .is_ok_and(|value| value.as_bool());
            folders.push(QuickAccessFolder {
                title,
                target,
                pinned,
            });
        }
    }
    Some(folders)
}

/// Reads one of the automatic categories: 0 = pinned, 1 = recent, 2 = frequent.
fn add_automatic(
    automatic: &ComPtr,
    kind: i32,
    title: &str,
    fallback_app_id: &str,
    groups: &mut Vec<JumpListGroup>,
    commands: &mut HashMap<i32, Launch>,
    next_command: &mut i32,
) {
    // GetAutomaticList (slot 5).
    let Some(get_list): Option<
        unsafe extern "system" fn(*mut c_void, i32, u32, u32, *const GUID, *mut *mut c_void) -> i32,
    > = (unsafe { com_method(automatic.as_ptr(), 5) }) else {
        return;
    };
    let mut array_ptr = null_mut();
    let hr = unsafe {
        get_list(
            automatic.as_ptr(),
            kind,
            20,
            1,
            &IID_IUNKNOWN as *const GUID,
            &mut array_ptr,
        )
    };
    if missing_list(hr) || hr < 0 || array_ptr.is_null() {
        return;
    }
    let array = unsafe { ComPtr::from_raw(array_ptr) };
    // Errors in optional automatic categories are ignored; the main list is
    // still useful without them.
    let group_kind = match kind {
        0 => JumpListGroupKind::Pinned,
        1 => JumpListGroupKind::Recent,
        2 => JumpListGroupKind::Frequent,
        _ => return,
    };
    let _ = add_group(
        group_kind,
        title,
        &array,
        fallback_app_id,
        groups,
        commands,
        next_command,
    );
}

fn read_shell_item_display_name(shell_item: &IShellItem, sigdn: SIGDN) -> Option<String> {
    // SAFETY: `shell_item` is a live typed shell item; the returned string is
    // owned by the caller and released with `CoTaskMemFree`.
    let name = unsafe { shell_item.GetDisplayName(sigdn) }.ok()?;
    let value = unsafe { name.to_string() }.ok();
    unsafe { CoTaskMemFree(name.0.cast()) };
    value.filter(|value| !value.trim().is_empty())
}

fn read_shell_item_target(shell_item: &IShellItem) -> Option<String> {
    read_shell_item_display_name(shell_item, SIGDN_FILESYSPATH)
        .or_else(|| read_shell_item_display_name(shell_item, SIGDN_DESKTOPABSOLUTEPARSING))
        .or_else(|| read_shell_item_display_name(shell_item, SIGDN_URL))
}

fn add_group(
    kind: JumpListGroupKind,
    title: &str,
    array: &ComPtr,
    fallback_app_id: &str,
    groups: &mut Vec<JumpListGroup>,
    commands: &mut HashMap<i32, Launch>,
    next_command: &mut i32,
) -> Result<(), i32> {
    // IObjectArray::GetCount (slot 3).
    let get_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
        unsafe { com_method(array.as_ptr(), 3) }.ok_or(E_UNEXPECTED)?;
    let mut count = 0u32;
    hr_ok(unsafe { get_count(array.as_ptr(), &mut count) })?;
    let limit = (count as usize).min(MAX_GROUP_ENTRIES);
    let mut entries = Vec::with_capacity(limit);

    for index in 0..limit {
        if *next_command > MAX_COMMANDS {
            break;
        }
        // IObjectArray::GetAt (slot 4).
        let get_at: unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const GUID,
            *mut *mut c_void,
        ) -> i32 = unsafe { com_method(array.as_ptr(), 4) }.ok_or(E_UNEXPECTED)?;
        let mut item_ptr = null_mut();
        hr_ok(unsafe {
            get_at(
                array.as_ptr(),
                index as u32,
                &IID_IUNKNOWN as *const GUID,
                &mut item_ptr,
            )
        })?;
        if item_ptr.is_null() {
            continue;
        }
        let item = unsafe { ComPtr::from_raw(item_ptr) };

        // SAFETY: the item is alive for the remainder of this iteration.
        let store = item.query(&IID_IPROPERTYSTORE);
        let is_separator = store
            .as_ref()
            .and_then(|s| unsafe { read_prop_bool(s, &KEY_SEPARATOR) })
            .unwrap_or(false);
        if is_separator {
            if entries
                .last()
                .is_some_and(|entry: &JumpListEntry| !entry.is_separator)
            {
                entries.push(JumpListEntry {
                    command_id: 0,
                    title: String::new(),
                    icon: None,
                    icon_source: None,
                    is_separator: true,
                });
            }
            continue;
        }

        let shell_item: Option<IShellItem> = item.query(&IID_ISHELLITEM).and_then(take_typed_com);
        let link: Option<IShellLinkW> = item.query(&IID_ISHELLLINKW).and_then(take_typed_com);

        let mut label = store
            .as_ref()
            .and_then(|s| unsafe { read_prop_string(s, &KEY_TITLE) })
            .map(resolve_text);
        if label.as_deref().is_none_or(|value| value.trim().is_empty())
            && let Some(si) = shell_item.as_ref()
        {
            label = read_shell_item_display_name(si, SIGDN_NORMALDISPLAY);
        }
        if label.as_deref().is_none_or(|value| value.trim().is_empty())
            && let Some(link_ref) = link.as_ref()
        {
            // IShellLinkW::GetDescription as last-resort display title.
            let mut desc_buf = vec![0u16; 1024];
            if unsafe { link_ref.GetDescription(&mut desc_buf) }.is_ok() {
                let desc = resolve_text(from_wide_buffer(&desc_buf));
                if !desc.trim().is_empty() {
                    label = Some(desc);
                }
            }
        }
        let Some(title) = label.filter(|value| !value.trim().is_empty()) else {
            continue;
        };

        let id = *next_command;
        *next_command += 1;
        let (launch, icon_source) = read_launch_and_icon(
            link.as_ref(),
            shell_item.as_ref(),
            store.as_ref(),
            kind == JumpListGroupKind::Tasks,
            fallback_app_id,
        );
        if launch.target.is_empty() {
            commands.remove(&id);
        } else {
            commands.insert(id, launch);
        }
        entries.push(JumpListEntry {
            command_id: id,
            title,
            icon: None,
            icon_source,
            is_separator: false,
        });
    }

    if entries
        .last()
        .is_some_and(|entry: &JumpListEntry| entry.is_separator)
    {
        entries.pop();
    }
    if !entries.is_empty() && !title.trim().is_empty() {
        groups.push(JumpListGroup {
            kind,
            title: title.to_owned(),
            entries,
        });
    }
    Ok(())
}

/// Preserves resolved document/destination targets even when a packaged app's
/// AUMID is attached via `PKEY_AppUserModel_ID`; uses `shell:AppsFolder` only
/// for app tasks or entries with no resolved destination path.
fn resolve_packaged_target(target: String, item_aumid: &str, is_task: bool) -> String {
    if item_aumid.contains('!') && (is_task || target.trim().is_empty()) {
        format!("shell:AppsFolder\\{item_aumid}")
    } else {
        target
    }
}

/// Extracts an owned launch description and icon source metadata from a Jump List item
/// (`IShellLinkW`, `IShellItem`, and `IPropertyStore`).
fn read_launch_and_icon(
    link: Option<&IShellLinkW>,
    shell_item: Option<&IShellItem>,
    store: Option<&ComPtr>,
    is_task: bool,
    fallback_app_id: &str,
) -> (Launch, Option<JumpListIconSource>) {
    let mut target = String::new();
    let mut args = String::new();
    let mut working_dir = String::new();
    let mut raw_icon_path = String::new();
    let mut icon_index = 0i32;

    if let Some(link) = link {
        let mut buffer = vec![0u16; 4096];

        // IShellLinkW::GetPath: try SLGP_RAWPATH first, then default flags.
        for flags in [SLGP_RAWPATH, 0] {
            buffer.fill(0);
            if unsafe { link.GetPath(&mut buffer, std::ptr::null_mut(), flags) }.is_ok() {
                let candidate = expand_env_vars(&from_wide_buffer(&buffer));
                if !candidate.trim().is_empty() {
                    target = candidate;
                    break;
                }
            }
        }

        buffer.fill(0);
        if unsafe { link.GetWorkingDirectory(&mut buffer) }.is_ok() {
            working_dir = expand_env_vars(&from_wide_buffer(&buffer));
        }

        buffer.fill(0);
        if unsafe { link.GetArguments(&mut buffer) }.is_ok() {
            args = from_wide_buffer(&buffer);
        }

        buffer.fill(0);
        if unsafe { link.GetIconLocation(&mut buffer, &mut icon_index) }.is_ok() {
            raw_icon_path = from_wide_buffer(&buffer);
        }

        // Virtual shell targets (e.g. This PC, Downloads, Quick Access) have no
        // GetPath but do carry a PIDL.
        if target.trim().is_empty()
            && let Ok(pidl_raw) = unsafe { link.GetIDList() }
            && !pidl_raw.is_null()
        {
            let pidl = OwnedCoTaskMem(pidl_raw.cast());
            // SAFETY: `pidl.0` is a valid PIDL owned for the duration of the call.
            if let Ok(pidl_item) =
                unsafe { SHCreateItemFromIDList::<IShellItem>(pidl.0.cast_const().cast()) }
                && let Some(resolved) = read_shell_item_target(&pidl_item)
            {
                target = resolved;
            }
        }
    }

    // Direct IShellItem destinations (Recent/Pinned/Frequent documents & folders)
    // do not always implement IShellLinkW.
    if target.trim().is_empty()
        && let Some(si) = shell_item
        && let Some(resolved) = read_shell_item_target(si)
    {
        target = resolved;
    }

    // The reference uses vtable slots 9/11 for arguments/working directory,
    // which are actually setters; the real getters (10/8) are used above. Keep
    // the property-store fallback for tasks that publish their switches there.
    if args.trim().is_empty()
        && let Some(store) = store
        && let Some(fallback) = unsafe { read_prop_string(store, &KEY_LINK_ARGUMENTS) }
    {
        args = fallback;
    }

    if target.trim().is_empty()
        && let Some(store) = store
        && let Some(fallback) = unsafe { read_prop_string(store, &KEY_LINK_TARGET_PARSING_PATH) }
    {
        target = expand_env_vars(&fallback);
    }

    let item_aumid = store
        .and_then(|s| unsafe { read_prop_string(s, &KEY_APP_ID) })
        .unwrap_or_default();

    // UWP/MSIX Jump List items (e.g. Windows Terminal profiles) publish per-item
    // logos via `FMTID_APP_USER_MODEL` pid 29 (`ms-appx:///...` / `ms-appdata:///...`)
    // or `PKEY_AppUserModel_RelaunchIconResource` (pid 3) when `GetIconLocation` is empty.
    if raw_icon_path.trim().is_empty()
        && let Some(store) = store
    {
        if let Some(pkg_logo) = unsafe { read_prop_string(store, &KEY_PACKAGE_LOGO) }
            && !pkg_logo.trim().is_empty()
        {
            raw_icon_path = pkg_logo;
            icon_index = 0;
        } else if let Some(relaunch_icon) = unsafe { read_prop_string(store, &KEY_RELAUNCH_ICON) }
            && !relaunch_icon.trim().is_empty()
        {
            if let Some((path_part, idx_part)) = relaunch_icon.rsplit_once(',')
                && let Ok(parsed_idx) = idx_part.trim().parse::<i32>()
            {
                path_part.trim().clone_into(&mut raw_icon_path);
                icon_index = parsed_idx;
            } else {
                raw_icon_path = relaunch_icon;
                icon_index = 0;
            }
        }
    }

    let icon_path = normalize_icon_path(&raw_icon_path, &working_dir, &target);

    target = resolve_packaged_target(target, &item_aumid, is_task);

    if target.trim().is_empty() {
        target = icon_executable_fallback(&icon_path);
    }

    let icon_source = JumpListIconSource {
        icon_path,
        icon_index,
        target_path: target.clone(),
        app_user_model_id: item_aumid,
        is_task,
        fallback_app_id: fallback_app_id.to_owned(),
    };
    let icon_source = icon_source.cache_key().is_some().then_some(icon_source);

    (
        Launch {
            target,
            args,
            working_dir,
        },
        icon_source,
    )
}

/// Some synthetic tasks have no `GetPath` but do have an `.exe` icon resource.
fn icon_executable_fallback(icon_path: &str) -> String {
    let path = icon_path.trim();
    if path.to_ascii_lowercase().ends_with(".exe") {
        path.to_owned()
    } else {
        String::new()
    }
}

// ---------------------------------------------------------------------------
// Pure tests (no COM involvement)
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "../tests/unit/jumplist_tests.rs"]
mod tests;

// ---------------------------------------------------------------------------
// launch descriptors / Explorer-compatible argument quoting.
// ---------------------------------------------------------------------------

/// One resolved jump-list/item target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildLaunchInfo {
    pub executable: String,
    pub arguments: String,
    pub working_directory: String,
    pub use_shell_execute: bool,
    pub display_name: String,
}

impl BuildLaunchInfo {
    pub fn new(executable: impl Into<String>) -> Self {
        Self {
            executable: executable.into(),
            arguments: String::new(),
            working_directory: String::new(),
            use_shell_execute: true,
            display_name: String::new(),
        }
    }

    /// Whether launching needs shell semantics (document/URL/elevation).
    pub fn needs_shell(&self) -> bool {
        self.use_shell_execute
            || self.executable.starts_with("shell:")
            || self.executable.starts_with("ms-settings:")
            || self.executable.starts_with("http://")
            || self.executable.starts_with("https://")
            || self.executable.eq_ignore_ascii_case("explorer.exe")
    }

    /// Launch via `ShellExecuteW` (non-Shell targets fall back to `CreateProcess`-like `Command`).
    pub fn launch(&self) -> bool {
        let path = self.executable.trim();
        if path.is_empty() {
            return false;
        }
        if !self.needs_shell() {
            let mut command = std::process::Command::new(path);
            if !self.arguments.is_empty() {
                // Split using Explorer quoting rules before handing to Command.
                command.args(split_arguments(&self.arguments));
            }
            if !self.working_directory.is_empty() {
                command.current_dir(&self.working_directory);
            }
            return command.spawn().is_ok();
        }
        let wide_path: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
        let wide_args: Vec<u16> = self.arguments.encode_utf16().chain(Some(0)).collect();
        let wide_dir: Vec<u16> = self
            .working_directory
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let dir_ptr = if self.working_directory.is_empty() {
            std::ptr::null()
        } else {
            wide_dir.as_ptr()
        };
        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        let rc = unsafe {
            windows_sys::Win32::UI::Shell::ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                wide_path.as_ptr(),
                wide_args.as_ptr(),
                dir_ptr,
                SW_SHOWNORMAL,
            )
        };
        rc as isize > 32
    }
}

/// Explorer-style argument splitter: honours `"` and `\"`, drops empty tokens.
pub fn split_arguments(args: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut escape = false;
    let mut started = false;
    let chars: Vec<char> = args.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        if escape {
            current.push(c);
            escape = false;
            started = true;
            continue;
        }
        match c {
            '\\' if chars.get(i) == Some(&'"') => {
                escape = true;
                started = true;
            }
            '\\' => {
                current.push('\\');
                started = true;
            }
            '"' => {
                in_quotes = !in_quotes;
                started = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if started {
                    out.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            _ => {
                current.push(c);
                started = true;
            }
        }
    }
    if escape {
        current.push('\\');
    }
    if started {
        out.push(current);
    }
    out
}

/// Quotes an argument for a jump-list command line (`BuildQuotedArguments`).
pub fn quote_argument(arg: &str) -> String {
    if !arg.is_empty() && !arg.chars().any(|c| c.is_whitespace() || c == '"') {
        return arg.to_owned();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

/// Derives a working directory for a launcher: explicit value, else the executable's folder.
pub fn resolve_working_directory(executable: &str, explicit: &str) -> String {
    if !explicit.trim().is_empty() {
        return explicit.trim().to_owned();
    }
    Path::new(executable.trim())
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Explorer special-case: `explorer.exe /select,<path>` needs shell execute and `/select,`.
#[cfg(test)]
pub fn explorer_select(path: &str) -> BuildLaunchInfo {
    let mut info = BuildLaunchInfo::new("explorer.exe");
    info.arguments = format!("/select,{}", quote_argument(path));
    info.working_directory = resolve_working_directory("explorer.exe", "");
    info.use_shell_execute = true;
    info.display_name = PathBuf::from(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| loc::t(loc::Key::OpenLocation).to_owned());
    info
}

#[cfg(test)]
#[path = "../tests/unit/jumplist_ws_g_tests.rs"]
mod ws_g_tests;

pub mod broker;
