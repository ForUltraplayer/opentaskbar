//! Live Windows system tray (`Shell_NotifyIcon`) registration model and
//! native context-menu dispatcher.
//!
//! The pure parts (the `SHELLTRAYDATA` parser, the in-memory icon table and
//! the notification-icon callback protocol) compile in every build. The
//! event-driven `Shell_TrayWnd` forwarding observer that feeds them lives in
//! `spy`, which is compiled only for community/portable builds
//! (`#[cfg(not(feature = "store"))]`). Microsoft Store builds therefore never
//! register a fake `Shell_TrayWnd`, intercept `WM_COPYDATA`, relax UIPI or
//! broadcast `TaskbarCreated`; [`snapshot`] is always empty there and the dock
//! resolves tray menus through [`crate::explorer_tray`] (UI Automation).
#![cfg(windows)]

use std::collections::HashMap;
#[cfg(not(feature = "store"))]
use std::sync::{Mutex, PoisonError};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, GetLastError, HANDLE, HWND, POINT,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, GetWindowThreadProcessId, IsWindow, PostMessageW, WM_CONTEXTMENU,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WM_USER,
};

use crate::tray_host;

#[cfg(not(feature = "store"))]
mod spy;
#[cfg(not(feature = "store"))]
pub use spy::{
    ReassertBudget, cached_snapshot, is_reassert_trigger, is_running, observed_pin_keys,
    recovered_callback, remember_click, request_stop, snapshot, spy_needs_raise, start, stop,
    subscribe_updates, taskbar_generation, unsubscribe_updates,
};

/// The Store build uses Explorer UI Automation instead of the observer.
#[cfg(feature = "store")]
mod store_api {
    use super::LiveTrayIcon;

    pub fn remember_click(_icon: &LiveTrayIcon, _point: super::POINT) {}

    pub fn recovered_callback(
        _pid: u32,
        _path: &str,
        _hwnd: usize,
        _uid: Option<u32>,
        _guid: Option<&str>,
    ) -> Option<LiveTrayIcon> {
        None
    }

    #[must_use]
    pub fn snapshot() -> Vec<LiveTrayIcon> {
        Vec::new()
    }

    #[must_use]
    pub fn cached_snapshot() -> Vec<LiveTrayIcon> {
        snapshot()
    }

    pub fn subscribe_updates(_hwnd: usize, _message: u32) {}

    pub fn unsubscribe_updates(_hwnd: usize) {}

    pub fn request_stop() {}

    #[must_use]
    pub fn observed_pin_keys() -> std::collections::HashSet<String> {
        std::collections::HashSet::new()
    }

    #[must_use]
    pub fn taskbar_generation() -> usize {
        0
    }

    #[must_use]
    pub fn is_running() -> bool {
        false
    }
}

#[cfg(feature = "store")]
pub use store_api::*;

/// Signature in `SHELLTRAYDATA.dwHz` sent by `shell32!Shell_NotifyIconW`.
const SHELL_TRAY_SIGNATURE: u32 = 0x3475_3423;

/// `Shell_NotifyIcon` message codes.
pub const NIM_ADD: u32 = 0;
pub const NIM_MODIFY: u32 = 1;
pub const NIM_DELETE: u32 = 2;
pub const NIM_SETVERSION: u32 = 4;

/// `NOTIFYICONDATA.uFlags` bits.
pub const NIF_MESSAGE: u32 = 0x0000_0001;
pub const NIF_ICON: u32 = 0x0000_0002;
pub const NIF_TIP: u32 = 0x0000_0004;
pub const NIF_STATE: u32 = 0x0000_0008;
pub const NIF_INFO: u32 = 0x0000_0010;
pub const NIF_GUID: u32 = 0x0000_0020;
pub const NIF_SHOWTIP: u32 = 0x0000_0080;

/// `NOTIFYICONDATA.dwState` bit indicating a hidden notification icon.
pub const NIS_HIDDEN: u32 = 0x0000_0001;

/// Windows 2000+ notification icon callback version (`NOTIFYICON_VERSION`).
pub const NOTIFYICON_VERSION_3: u32 = 3;
/// Vista+ notification icon callback version (`NOTIFYICON_VERSION_4`).
pub const NOTIFYICON_VERSION_4: u32 = 4;

/// Minimum wire size for `SHELLTRAYDATA` header (8 bytes) + `NOTIFYICONDATA32W`
/// fixed prefix (`cbSize`, `hWnd`, `uID`, `uFlags`, `uCallbackMessage`, `hIcon` = 24 bytes).
const SHELL_TRAY_MIN_BYTES: usize = 8 + 24;

/// Offsets inside `NOTIFYICONDATA32W` (after the 8-byte `SHELLTRAYDATA` header).
const NID_OFFSET_CBSIZE: usize = 8;
const NID_OFFSET_HWND: usize = 12;
const NID_OFFSET_UID: usize = 16;
const NID_OFFSET_FLAGS: usize = 20;
const NID_OFFSET_CALLBACK: usize = 24;
const NID_OFFSET_ICON: usize = 28;
const NID_OFFSET_TIP: usize = 32;
const NID_TIP_CHARS: usize = 128;
const NID_OFFSET_STATE: usize = 288;
const NID_OFFSET_STATE_MASK: usize = 292;
const NID_OFFSET_VERSION: usize = 808;
const NID_OFFSET_GUID: usize = 944;

#[derive(Clone, Copy)]
struct TrayPacketLayout {
    hwnd: usize,
    uid: usize,
    flags: usize,
    callback: usize,
    icon: usize,
    tip: usize,
    state: usize,
    state_mask: usize,
    version: usize,
    guid: usize,
    wide_handles: bool,
}

const TRAY_PACKET_32: TrayPacketLayout = TrayPacketLayout {
    hwnd: NID_OFFSET_HWND,
    uid: NID_OFFSET_UID,
    flags: NID_OFFSET_FLAGS,
    callback: NID_OFFSET_CALLBACK,
    icon: NID_OFFSET_ICON,
    tip: NID_OFFSET_TIP,
    state: NID_OFFSET_STATE,
    state_mask: NID_OFFSET_STATE_MASK,
    version: NID_OFFSET_VERSION,
    guid: NID_OFFSET_GUID,
    wide_handles: false,
};

// The native 64-bit structure aligns HWND and HICON to eight bytes.
const TRAY_PACKET_64: TrayPacketLayout = TrayPacketLayout {
    hwnd: 16,
    uid: 24,
    flags: 28,
    callback: 32,
    icon: 40,
    tip: 48,
    state: 304,
    state_mask: 308,
    version: 824,
    guid: 960,
    wide_handles: true,
};

/// Canonical key for a live system tray icon.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LiveTrayKey {
    /// Vista+ `NIF_GUID` icon identity (lowercase `D`-format UUID).
    Guid(String),
    /// Classic `(hWnd, uID)` icon identity.
    HwndUid(usize, u32),
}

/// A live tray icon captured from `Shell_NotifyIconW`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveTrayIcon {
    /// Owning window handle that receives tray callback messages.
    pub hwnd: usize,
    /// Application-assigned icon identifier (`NOTIFYICONDATA.uID`).
    pub uid: u32,
    /// Optional canonical `D`-format GUID (`NIF_GUID`).
    pub guid: Option<String>,
    /// Application callback message (`NOTIFYICONDATA.uCallbackMessage`).
    pub callback_message: u32,
    /// Current protocol version, or unknown if the registration predates the observer.
    pub version: Option<u32>,
    /// Current live tooltip text (may be transient status text).
    pub tooltip: String,
    /// The last image submitted by the application, including transparent frames.
    pub image: Option<crate::icon_cache::RawIcon>,
    /// Whether `NIS_HIDDEN` is set on the icon.
    pub hidden: bool,
    /// Owning process ID of `hwnd`.
    pub pid: u32,
    /// Full executable image path of `pid`.
    pub exe_path: String,
}

impl LiveTrayIcon {
    /// Canonical identity key for deduplication and updates.
    #[must_use]
    pub fn identity_key(&self) -> LiveTrayKey {
        if let Some(guid) = self.guid.as_ref() {
            LiveTrayKey::Guid(guid.clone())
        } else {
            LiveTrayKey::HwndUid(self.hwnd, self.uid)
        }
    }

    /// Stable pin key compatible with `tray_host::pin_key`.
    #[must_use]
    pub fn pin_key(&self) -> String {
        tray_host::pin_key(
            self.guid.as_deref(),
            (!self.exe_path.is_empty()).then_some(self.exe_path.as_str()),
            Some(self.uid),
        )
    }
}

/// Parsed `SHELLTRAYDATA` packet from `WM_COPYDATA`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedTrayEvent {
    pub message: u32,
    pub hwnd: usize,
    pub uid: u32,
    pub flags: u32,
    pub callback_message: Option<u32>,
    pub icon_handle: Option<usize>,
    pub image: Option<crate::icon_cache::RawIcon>,
    pub tooltip: Option<String>,
    pub hidden: Option<bool>,
    pub version: Option<u32>,
    /// Protocol the packet gives away without being a `NIM_SETVERSION`.
    pub implied_version: Option<u32>,
    pub guid: Option<String>,
}

/// Outcome of sending a native tray context menu trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayContextMenuResult {
    /// Callback message(s) were delivered to the verified tray owner HWND
    /// (async apps such as Steam/CEF or Electron may display their popup menu
    /// after IPC/JS dispatch, so callers must not open a second fallback menu).
    Posted,
    /// Blocked by UIPI (`ERROR_ACCESS_DENIED`, e.g. elevated target process).
    AccessDenied,
    /// Owner HWND is invalid, recycled, or registered without `NIF_MESSAGE`.
    Unavailable,
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn packet_layout(bytes: &[u8], size: usize) -> Option<TrayPacketLayout> {
    match size {
        168 | 968 | 976 => Some(TRAY_PACKET_64),
        152 | 936 | 956 => Some(TRAY_PACKET_32),
        // The 64-bit V2 and 32-bit V3 sizes overlap. The 64-bit layout
        // inserts padding before HWND, whose high word is zero or sign-extended.
        952 if read_u32_le(bytes, 12) == Some(0)
            && read_u32_le(bytes, 16).is_some_and(|low| low != 0)
            && read_u32_le(bytes, 20).is_some_and(|high| high == 0 || high == u32::MAX) =>
        {
            Some(TRAY_PACKET_64)
        }
        952 => Some(TRAY_PACKET_32),
        _ => None,
    }
}

fn read_packet_handle(bytes: &[u8], offset: usize, wide_handles: bool) -> Option<usize> {
    if wide_handles {
        let slice = bytes.get(offset..offset + 8)?;
        let raw = u64::from_le_bytes(slice.try_into().ok()?);
        usize::try_from(raw).ok()
    } else {
        // Win32 handles are sign-extended across the WOW64 boundary.
        Some(read_u32_le(bytes, offset)? as i32 as isize as usize)
    }
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_utf16_z(bytes: &[u8], offset: usize, max_units: usize) -> Option<String> {
    let available_bytes = bytes.len().checked_sub(offset)?;
    let units_count = (available_bytes / 2).min(max_units);
    if units_count == 0 {
        return None;
    }
    let mut units = Vec::with_capacity(units_count);
    for i in 0..units_count {
        let u = read_u16_le(bytes, offset + i * 2)?;
        if u == 0 {
            break;
        }
        units.push(u);
    }
    Some(String::from_utf16_lossy(&units))
}

/// Protocol version an update reveals. An app that chose its version before the observer
/// started never sends `NIM_SETVERSION` again, but most reuse one structure whose version
/// field is still filled in, and `NIF_SHOWTIP` only has a meaning in version 4.
fn implied_version(flags: u32, version_field: Option<u32>) -> Option<u32> {
    // The same field holds the balloon timeout while `NIF_INFO` is set.
    version_field
        .filter(|version| {
            flags & NIF_INFO == 0 && matches!(*version, NOTIFYICON_VERSION_3 | NOTIFYICON_VERSION_4)
        })
        .or((flags & NIF_SHOWTIP != 0).then_some(NOTIFYICON_VERSION_4))
}

fn format_guid_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 16 {
        return None;
    }
    if bytes[..16].iter().all(|&b| b == 0) {
        return None;
    }
    let d1 = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let d2 = u16::from_le_bytes([bytes[4], bytes[5]]);
    let d3 = u16::from_le_bytes([bytes[6], bytes[7]]);
    Some(format!(
        "{d1:08x}-{d2:04x}-{d3:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    ))
}

/// Parses the 32-bit and 64-bit layouts of the `SHELLTRAYDATA` notification
/// packet. The declared structure must fit in the received buffer.
#[must_use]
pub fn parse_shell_tray_data(bytes: &[u8]) -> Option<ParsedTrayEvent> {
    if bytes.len() < SHELL_TRAY_MIN_BYTES {
        return None;
    }
    let signature = read_u32_le(bytes, 0)?;
    if signature != SHELL_TRAY_SIGNATURE {
        return None;
    }
    let message = read_u32_le(bytes, 4)?;
    let nid_cb_size = read_u32_le(bytes, NID_OFFSET_CBSIZE)? as usize;
    let payload_end = 8usize.checked_add(nid_cb_size)?;
    if payload_end > bytes.len() || payload_end < SHELL_TRAY_MIN_BYTES {
        return None;
    }
    let bounded = &bytes[..payload_end];
    let layout = packet_layout(bounded, nid_cb_size)?;

    let hwnd_raw = read_packet_handle(bounded, layout.hwnd, layout.wide_handles)?;
    let uid = read_u32_le(bounded, layout.uid)?;
    let flags = read_u32_le(bounded, layout.flags)?;

    let callback_message = if flags & NIF_MESSAGE != 0 {
        read_u32_le(bounded, layout.callback).filter(|&m| m != 0)
    } else {
        None
    };

    let tooltip = if flags & NIF_TIP != 0 && bounded.len() > layout.tip {
        read_utf16_z(bounded, layout.tip, NID_TIP_CHARS).map(|t| t.trim().to_owned())
    } else {
        None
    };

    let hidden = if flags & NIF_STATE != 0 && bounded.len() >= layout.state_mask + 4 {
        let state = read_u32_le(bounded, layout.state)?;
        let mask = read_u32_le(bounded, layout.state_mask)?;
        (mask & NIS_HIDDEN != 0).then_some(state & NIS_HIDDEN != 0)
    } else {
        None
    };

    let version_field = read_u32_le(bounded, layout.version);
    let version = version_field.filter(|_| message == NIM_SETVERSION);
    let implied_version = implied_version(flags, version_field);

    let guid = if flags & NIF_GUID != 0 && bounded.len() >= layout.guid + 16 {
        format_guid_bytes(&bounded[layout.guid..layout.guid + 16])
    } else {
        None
    };

    let icon_handle = if flags & NIF_ICON != 0 && matches!(message, NIM_ADD | NIM_MODIFY) {
        read_packet_handle(bounded, layout.icon, layout.wide_handles)
    } else {
        None
    };

    Some(ParsedTrayEvent {
        message,
        hwnd: hwnd_raw,
        uid,
        flags,
        callback_message,
        icon_handle,
        image: None,
        tooltip,
        hidden,
        version,
        implied_version,
        guid,
    })
}

/// Upper bound on tracked live tray icons. Real notification areas stay far
/// below this; the cap only stops orphaned registrations (apps that died
/// without `NIM_DELETE`) from growing the table without limit.
pub const MAX_LIVE_TRAY_ICONS: usize = 128;

/// Pure in-memory table of live notification icons.
#[derive(Default, Debug)]
pub struct LiveTrayStore {
    icons: HashMap<LiveTrayKey, LiveTrayIcon>,
    observed: std::collections::HashSet<String>,
}

impl LiveTrayStore {
    /// Applies a `Shell_NotifyIcon` event to the store.
    ///
    /// - `NIM_ADD` / `NIM_MODIFY`: upserts the icon in-place without duplicating
    ///   entries when tooltip, icon, or state changes.
    /// - `NIM_DELETE`: removes any matching entry by GUID or `(hwnd, uid)`.
    /// - `NIM_SETVERSION`: updates the protocol version of an existing icon.
    ///
    /// Returns whether the stored registration or observed pin keys changed.
    pub fn apply(&mut self, event: ParsedTrayEvent, pid: u32, exe_path: String) -> bool {
        let mut changed = false;
        let key = if let Some(ref guid) = event.guid {
            LiveTrayKey::Guid(guid.clone())
        } else {
            LiveTrayKey::HwndUid(event.hwnd, event.uid)
        };

        // An existing registration already recorded these pin keys. Rebuilding
        // them for each animation frame allocates and normalizes the same path.
        let known_pin_keys = event.message == NIM_MODIFY
            && self.icons.get(&key).is_some_and(|icon| {
                icon.uid == event.uid && icon.exe_path == exe_path && icon.guid == event.guid
            });
        if !known_pin_keys && matches!(event.message, NIM_ADD | NIM_MODIFY | NIM_DELETE) {
            if !exe_path.is_empty() {
                changed |= self
                    .observed
                    .insert(tray_host::pin_key(None, Some(&exe_path), None));
                changed |= self.observed.insert(tray_host::pin_key(
                    None,
                    Some(&exe_path),
                    Some(event.uid),
                ));
            }
            if let Some(guid) = event.guid.as_deref() {
                changed |= self
                    .observed
                    .insert(tray_host::pin_key(Some(guid), None, None));
            }
        }

        match event.message {
            NIM_DELETE if self.icons.remove(&key).is_none() => {
                // Fallback: an icon may be deleted by GUID after being added
                // with (hwnd, uid) or vice versa.
                let before = self.icons.len();
                self.icons.retain(|_, icon| {
                    let same_guid = event
                        .guid
                        .as_ref()
                        .is_some_and(|g| icon.guid.as_ref() == Some(g));
                    let same_hwnd_uid =
                        event.hwnd != 0 && icon.hwnd == event.hwnd && icon.uid == event.uid;
                    !(same_guid || same_hwnd_uid)
                });
                changed |= before != self.icons.len();
            }
            NIM_DELETE => changed = true,
            NIM_SETVERSION => {
                if let Some(version) = event.version {
                    if let Some(icon) = self.icons.get_mut(&key) {
                        changed |= icon.version != Some(version);
                        icon.version = Some(version);
                    } else if event.hwnd != 0 {
                        for icon in self.icons.values_mut() {
                            if icon.hwnd == event.hwnd && icon.uid == event.uid {
                                changed |= icon.version != Some(version);
                                icon.version = Some(version);
                                break;
                            }
                        }
                    }
                }
            }
            NIM_ADD | NIM_MODIFY => {
                if event.hwnd == 0 && event.guid.is_none() {
                    return changed;
                }
                // If an icon was previously tracked under `(hwnd, uid)` and now
                // carries a GUID, migrate it cleanly rather than duplicating it.
                if let Some(ref guid) = event.guid
                    && !self.icons.contains_key(&key)
                    && event.hwnd != 0
                    && let Some(mut old) = self
                        .icons
                        .remove(&LiveTrayKey::HwndUid(event.hwnd, event.uid))
                {
                    old.guid = Some(guid.clone());
                    self.icons.insert(key.clone(), old);
                    changed = true;
                }

                // Bound the table: at the cap, evict a hidden (orphan-prone)
                // entry if one exists, otherwise refuse the new registration
                // rather than evicting a live visible icon for it.
                if !self.icons.contains_key(&key) && self.icons.len() >= MAX_LIVE_TRAY_ICONS {
                    let evictable = self
                        .icons
                        .iter()
                        .find(|(_, icon)| icon.hidden)
                        .map(|(existing_key, _)| existing_key.clone());
                    match evictable {
                        Some(existing_key) => {
                            self.icons.remove(&existing_key);
                            changed = true;
                        }
                        None => return changed,
                    }
                }
                let entry = self.icons.entry(key).or_insert_with(|| {
                    changed = true;
                    LiveTrayIcon {
                        hwnd: event.hwnd,
                        uid: event.uid,
                        guid: event.guid.clone(),
                        callback_message: 0,
                        version: None,
                        tooltip: String::new(),
                        image: None,
                        hidden: false,
                        pid,
                        exe_path: exe_path.clone(),
                    }
                });
                // NIM_SETVERSION applies to the current registration. An add
                // starts with the legacy default until its new version arrives.
                if event.message == NIM_ADD {
                    changed = true;
                    entry.version = Some(0);
                    entry.callback_message = 0;
                    entry.image = None;
                    entry.tooltip.clear();
                    entry.hidden = false;
                } else if entry.version.is_none() && event.implied_version.is_some() {
                    changed = true;
                    entry.version = event.implied_version;
                }

                if event.hwnd != 0 {
                    changed |= entry.hwnd != event.hwnd;
                    entry.hwnd = event.hwnd;
                }
                if event.uid != 0 || entry.uid == 0 {
                    changed |= entry.uid != event.uid;
                    entry.uid = event.uid;
                }
                if let Some(guid) = event.guid {
                    changed |= entry.guid.as_ref() != Some(&guid);
                    entry.guid = Some(guid);
                }
                if let Some(cb) = event.callback_message {
                    changed |= entry.callback_message != cb;
                    entry.callback_message = cb;
                }
                if let Some(image) = event.image
                    && entry.image.as_ref() != Some(&image)
                {
                    changed = true;
                    entry.image = Some(image);
                }
                if let Some(tip) = event.tooltip {
                    changed |= entry.tooltip != tip;
                    entry.tooltip = tip;
                }
                if let Some(hidden) = event.hidden {
                    changed |= entry.hidden != hidden;
                    entry.hidden = hidden;
                }
                if pid != 0 {
                    changed |= entry.pid != pid;
                    entry.pid = pid;
                }
                if !exe_path.is_empty() {
                    changed |= entry.exe_path != exe_path;
                    entry.exe_path = exe_path;
                }
            }
            _ => {}
        }
        changed
    }

    /// Applies an add that Explorer refused because it already shows the icon. Its registration
    /// stays as it was, so the packet only fills in what is not known about the icon yet.
    pub fn apply_repeated_add(
        &mut self,
        mut event: ParsedTrayEvent,
        pid: u32,
        exe_path: String,
    ) -> bool {
        // An update keeps the protocol observed for the registration.
        event.message = NIM_MODIFY;
        let tracked = event
            .guid
            .clone()
            .and_then(|guid| self.icons.get(&LiveTrayKey::Guid(guid)))
            .or_else(|| self.icons.get(&LiveTrayKey::HwndUid(event.hwnd, event.uid)));
        if let Some(icon) = tracked {
            if (icon.pid, icon.hwnd) == (pid, event.hwnd) {
                event.uid = icon.uid;
                event.hidden = None;
                event
                    .callback_message
                    .take_if(|_| icon.callback_message != 0);
                event.image.take_if(|_| icon.image.is_some());
                event.tooltip.take_if(|_| !icon.tooltip.is_empty());
            } else if event.guid.is_some() {
                // Explorer keeps the GUID for the window that registered it.
                return false;
            }
        }
        self.apply(event, pid, exe_path)
    }

    /// Drops entries that failed an out-of-lock validation. An entry whose
    /// identity changed since the check (a recycled handle re-registered with
    /// a new owner) is kept and validated again on the next round.
    #[cfg(not(feature = "store"))]
    pub(crate) fn prune_failed(&mut self, failed: &[TrayValidationCandidate]) {
        for candidate in failed {
            if self
                .icons
                .get(&candidate.key)
                .is_some_and(|icon| candidate.matches(icon))
            {
                self.icons.remove(&candidate.key);
            }
        }
    }

    /// Clears all entries (used when Explorer restarts and re-emits `TaskbarCreated`).
    pub fn clear(&mut self) {
        self.icons.clear();
        self.observed.clear();
    }

    #[must_use]
    pub fn observed_pin_keys(&self) -> std::collections::HashSet<String> {
        self.observed.clone()
    }

    /// Returns all currently visible (non-`NIS_HIDDEN`) live tray icons.
    #[must_use]
    pub fn visible_icons(&self) -> Vec<LiveTrayIcon> {
        self.icons
            .values()
            .filter(|icon| !icon.hidden && icon.hwnd != 0)
            .cloned()
            .collect()
    }
}

#[cfg(not(feature = "store"))]
impl LiveTrayStore {
    /// Checks whether `guid` is already tracked in this store and whether it belongs
    /// to `(pid, hwnd, exe_path)`. Returns `None` when the GUID is not yet tracked.
    pub(crate) fn guid_owner_matches(
        &self,
        guid: &str,
        pid: u32,
        hwnd: usize,
        exe_path: &str,
    ) -> Option<bool> {
        self.icons
            .get(&LiveTrayKey::Guid(guid.to_owned()))
            .map(|icon| {
                pid != 0
                    && hwnd != 0
                    && icon.pid == pid
                    && icon.hwnd == hwnd
                    && (exe_path.is_empty() || icon.exe_path.eq_ignore_ascii_case(exe_path))
            })
    }

    /// Copies the identity of every tracked icon so liveness validation can
    /// run without holding the store lock.
    pub(crate) fn validation_candidates(&self) -> Vec<TrayValidationCandidate> {
        self.icons
            .iter()
            .map(|(key, icon)| TrayValidationCandidate {
                key: key.clone(),
                hwnd: icon.hwnd,
                pid: icon.pid,
                exe_path: icon.exe_path.clone(),
            })
            .collect()
    }
}

/// Packs physical screen coordinates into a `NOTIFYICON_VERSION_4` `wParam`
/// (`MAKEWPARAM(x, y)`), preserving signed coordinates for multi-monitor setups.
#[must_use]
pub fn pack_point_wparam(point: POINT) -> usize {
    let x = usize::from(point.x as i16 as u16);
    let y = usize::from(point.y as i16 as u16);
    (y << 16) | x
}

/// Packs `(event, uid)` into a `NOTIFYICON_VERSION_4` `lParam`
/// (`MAKELPARAM(event, uid)`).
#[must_use]
pub fn pack_v4_lparam(event: u32, uid: u32) -> isize {
    let low = usize::from((event & 0xFFFF) as u16);
    let high = usize::from((uid & 0xFFFF) as u16);
    ((high << 16) | low) as isize
}

/// Builds the primary mouse activation callback sequence for a tray icon.
#[must_use]
pub fn primary_activation_messages(
    uid: u32,
    version: u32,
    point: POINT,
    double_click: bool,
) -> Vec<(usize, isize)> {
    let down = if double_click {
        WM_LBUTTONDBLCLK
    } else {
        WM_LBUTTONDOWN
    };
    if version >= NOTIFYICON_VERSION_4 {
        let wp = pack_point_wparam(point);
        // Explorer delivers all three events for both click releases.
        // Some clients listen only to the mouse events, others to NIN_SELECT.
        vec![
            (wp, pack_v4_lparam(down, uid)),
            (wp, pack_v4_lparam(WM_LBUTTONUP, uid)),
            (wp, pack_v4_lparam(WM_USER, uid)), // NIN_SELECT
        ]
    } else {
        let mut messages = vec![
            (uid as usize, down as isize),
            (uid as usize, WM_LBUTTONUP as isize),
        ];
        if version >= NOTIFYICON_VERSION_3 {
            messages.push((uid as usize, WM_USER as isize)); // NIN_SELECT
        }
        messages
    }
}

/// Builds the exact `(wParam, lParam)` sequence Explorer delivers for a
/// right-click on a notification icon according to its protocol version.
///
/// - Legacy (`version < 4`): `wParam = uID`, `lParam = WM_RBUTTONDOWN` then
///   `WM_RBUTTONUP`, followed by `WM_CONTEXTMENU` in version 3.
/// - Modern (`NOTIFYICON_VERSION_4`, `version >= 4`): `wParam = MAKEWPARAM(x, y)`,
///   `lParam = MAKELPARAM(event, uID)` for `WM_RBUTTONDOWN`, `WM_RBUTTONUP`,
///   and `WM_CONTEXTMENU`, in that order, the sequence Explorer delivers.
///   Apps key their tray menu on different events (Qt-family apps such as
///   Wallpaper Engine react to `WM_CONTEXTMENU`, others to `WM_RBUTTONUP`),
///   so sending only a subset leaves some apps' menus silently unopened
///   even though every `PostMessageW` succeeds.
#[must_use]
pub fn context_menu_messages(uid: u32, version: u32, click_point: POINT) -> Vec<(usize, isize)> {
    if version >= NOTIFYICON_VERSION_4 {
        let wp = pack_point_wparam(click_point);
        vec![
            (wp, pack_v4_lparam(WM_RBUTTONDOWN, uid)),
            (wp, pack_v4_lparam(WM_RBUTTONUP, uid)),
            (wp, pack_v4_lparam(WM_CONTEXTMENU, uid)),
        ]
    } else {
        let mut messages = vec![
            (uid as usize, WM_RBUTTONDOWN as isize),
            (uid as usize, WM_RBUTTONUP as isize),
        ];
        if version >= NOTIFYICON_VERSION_3 {
            messages.push((uid as usize, WM_CONTEXTMENU as isize));
        }
        messages
    }
}

pub(crate) fn process_image_path(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    // SAFETY: `OpenProcess` with `PROCESS_QUERY_LIMITED_INFORMATION` is read-only
    // and the handle is closed immediately on every path.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return String::new();
        }
        let path = process_image_path_from_handle(handle);
        CloseHandle(handle);
        path
    }
}

fn process_image_path_from_handle(handle: HANDLE) -> String {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: the caller keeps the query handle open and both outputs are local.
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &raw mut len) };
    if ok != 0 && len > 0 {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        String::new()
    }
}

fn is_live_icon_valid(icon: &LiveTrayIcon) -> bool {
    is_live_window_valid(icon.hwnd, icon.pid, &icon.exe_path)
}

fn is_live_window_valid(hwnd_raw: usize, pid: u32, exe_path: &str) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    let hwnd = hwnd_raw as HWND;
    // SAFETY: `IsWindow` and `GetWindowThreadProcessId` validate the handle safely.
    let alive = unsafe { IsWindow(hwnd) != 0 };
    if !alive {
        return false;
    }
    let mut current_pid = 0u32;
    // SAFETY: `hwnd` was just validated with `IsWindow`.
    unsafe { GetWindowThreadProcessId(hwnd, &raw mut current_pid) };
    if current_pid == 0 || current_pid == std::process::id() {
        return false;
    }
    if pid != 0 && current_pid != pid {
        return false;
    }
    if !exe_path.is_empty() {
        let current_path = process_image_path(current_pid);
        if !current_path.is_empty() && !current_path.eq_ignore_ascii_case(exe_path) {
            return false;
        }
    }
    true
}

/// Identity of one stored live tray icon, copied out so the Win32 liveness
/// probes can run without the store lock. Liveness is a function of exactly
/// these fields, so a concurrent tooltip/state update must not keep a dead
/// registration alive.
#[cfg(not(feature = "store"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrayValidationCandidate {
    key: LiveTrayKey,
    hwnd: usize,
    pid: u32,
    exe_path: String,
}

#[cfg(not(feature = "store"))]
impl TrayValidationCandidate {
    /// Runs the Win32 liveness checks; never call it with the store locked.
    pub(crate) fn is_valid(&self) -> bool {
        is_live_window_valid(self.hwnd, self.pid, &self.exe_path)
    }

    /// Whether the stored icon still has the identity this candidate checked.
    fn matches(&self, icon: &LiveTrayIcon) -> bool {
        self.hwnd == icon.hwnd && self.pid == icon.pid && self.exe_path == icon.exe_path
    }
}

/// Validates the stored icons outside the store lock, prunes the failed ones
/// and returns the visible icons. The lock is only held to copy the
/// validation identities and to drop entries that are still unchanged and
/// failed, so the Win32 probes never block registrations or other readers.
#[cfg(not(feature = "store"))]
pub(crate) fn validated_visible_icons(
    store: &Mutex<LiveTrayStore>,
    is_valid: impl Fn(&TrayValidationCandidate) -> bool,
) -> Vec<LiveTrayIcon> {
    let candidates = store
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .validation_candidates();
    let failed: Vec<TrayValidationCandidate> = candidates
        .into_iter()
        .filter(|candidate| !is_valid(candidate))
        .collect();
    let mut guard = store.lock().unwrap_or_else(PoisonError::into_inner);
    guard.prune_failed(&failed);
    guard.visible_icons()
}

/// Selects the callback sequence for `version`.
///
/// - `Some(0)`: legacy v0 sequence only.
/// - `Some(3)`: documented v3 sequence as delivered by Explorer (matching existing
///   repo convention; `context_menu_messages` includes both `WM_RBUTTONUP` and
///   `WM_CONTEXTMENU`, which v3 apps disambiguate via their own menu tracking).
/// - `Some(4)`: `NOTIFYICON_VERSION_4` sequence only.
/// - `None` (protocol unknown because the icon predates the observer): legacy v0
///   sequence followed by the trailing v4-encoded event (`wParam = MAKEWPARAM(x, y)`,
///   `lParam = MAKELPARAM(event, uID)`). Duplicates are compared by the full
///   `(wParam, lParam)` pair rather than masking `lParam` to its low word, so a
///   v4-encoded event that shares a message code with v0 (such as `WM_MBUTTONUP`)
///   is preserved for v4 clients checking `HIWORD(lParam) == uID`.
pub(super) fn messages_for_version(
    version: Option<u32>,
    build: impl Fn(u32) -> Vec<(usize, isize)>,
) -> Vec<(usize, isize)> {
    let Some(version) = version else {
        let mut messages = build(0);
        if let Some(modern) = build(NOTIFYICON_VERSION_4).pop()
            && !messages.contains(&modern)
        {
            messages.push(modern);
        }
        return messages;
    };
    build(version)
}

/// Delivers a native Windows notification-icon right-click to `icon`'s owner
/// `HWND` using its exact `uID`, `uCallbackMessage`, and protocol `version`.
pub fn post_tray_context_menu(icon: &LiveTrayIcon, click_point: POINT) -> TrayContextMenuResult {
    let messages = messages_for_version(icon.version, |version| {
        context_menu_messages(icon.uid, version, click_point)
    });
    post_tray_messages(icon, click_point, messages)
}

/// Delivers a primary activation to a verified notification icon owner.
pub fn post_tray_primary_activation(
    icon: &LiveTrayIcon,
    point: POINT,
    double_click: bool,
) -> TrayContextMenuResult {
    let messages = messages_for_version(icon.version, |version| {
        primary_activation_messages(icon.uid, version, point, double_click)
    });
    post_tray_messages(icon, point, messages)
}

/// Keyboard selection uses NIN_KEYSELECT with the registered protocol.
pub fn post_tray_keyboard_activation(icon: &LiveTrayIcon, point: POINT) -> TrayContextMenuResult {
    let messages = messages_for_version(icon.version, |version| {
        if version >= NOTIFYICON_VERSION_4 {
            vec![(
                pack_point_wparam(point),
                pack_v4_lparam(WM_USER + 1, icon.uid),
            )]
        } else if version >= NOTIFYICON_VERSION_3 {
            vec![(icon.uid as usize, (WM_USER + 1) as isize)]
        } else {
            primary_activation_messages(icon.uid, version, point, false)
        }
    });
    post_tray_messages(icon, point, messages)
}

/// Deliver a middle-click without invoking any window-management action.
pub fn post_tray_middle_click(icon: &LiveTrayIcon, point: POINT) -> TrayContextMenuResult {
    let messages = messages_for_version(icon.version, |version| {
        [WM_MBUTTONDOWN, WM_MBUTTONUP]
            .into_iter()
            .map(|event| {
                if version >= NOTIFYICON_VERSION_4 {
                    (pack_point_wparam(point), pack_v4_lparam(event, icon.uid))
                } else {
                    (icon.uid as usize, event as isize)
                }
            })
            .collect()
    });
    post_tray_messages(icon, point, messages)
}

fn post_tray_messages(
    icon: &LiveTrayIcon,
    point: POINT,
    messages: Vec<(usize, isize)>,
) -> TrayContextMenuResult {
    if icon.hidden || icon.callback_message == 0 || !is_live_icon_valid(icon) {
        return TrayContextMenuResult::Unavailable;
    }
    let hwnd = icon.hwnd as HWND;
    let mut pid = 0u32;
    // SAFETY: `hwnd` was just validated by `is_live_icon_valid`.
    let target_thread = unsafe { GetWindowThreadProcessId(hwnd, &raw mut pid) };
    if pid == 0 || target_thread == 0 || (icon.pid != 0 && pid != icon.pid) {
        return TrayContextMenuResult::Unavailable;
    }

    remember_click(icon, point);

    // Grant foreground rights before posting so the app's `SetForegroundWindow`
    // + `TrackPopupMenu` (or async custom popup) succeeds cleanly.
    // SAFETY: granting foreground permission to the verified owning process.
    unsafe {
        AllowSetForegroundWindow(pid);
    }

    let mut any_posted = false;
    for (wparam, lparam) in messages {
        // SAFETY: posting the app's own registered callback message to its
        // verified tray owner HWND.
        let ok = unsafe { PostMessageW(hwnd, icon.callback_message, wparam, lparam) };
        if ok != 0 {
            any_posted = true;
        } else {
            // SAFETY: `GetLastError` reads the calling thread's last error code.
            let err = unsafe { GetLastError() };
            if err == ERROR_ACCESS_DENIED {
                // A delivered prefix already belongs to this gesture.
                return if any_posted {
                    TrayContextMenuResult::Posted
                } else {
                    TrayContextMenuResult::AccessDenied
                };
            }
        }
    }
    if any_posted {
        TrayContextMenuResult::Posted
    } else {
        TrayContextMenuResult::Unavailable
    }
}

#[cfg(test)]
#[path = "../tests/unit/live_tray_tests.rs"]
mod tests;
