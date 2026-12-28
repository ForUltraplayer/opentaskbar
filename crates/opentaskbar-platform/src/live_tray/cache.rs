//! Callback metadata survives a Dock restart within one Explorer session.
//! Keep this separate from live artwork and discovery. A saved record cannot
//! create an app row or suppress a registry icon.
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use opentaskbar_shell::native_tray;
use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::WM_USER;

use super::super::{
    LiveTrayIcon, MAX_LIVE_TRAY_ICONS, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    ParsedTrayEvent, is_live_icon_valid, process_image_path,
};

const MAX_BYTES: u64 = 1024 * 1024;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32;
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Instance {
    pid: u32,
    session: u32,
    created: u64,
}

fn instance(pid: u32) -> Option<Instance> {
    let mut session = 0;
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: all out parameters are local, and the query handle is closed
    // before testing the result, including on process exit.
    unsafe {
        if ProcessIdToSessionId(pid, &raw mut session) == 0 {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let ok = GetProcessTimes(
            handle,
            &raw mut start,
            &raw mut end,
            &raw mut kernel,
            &raw mut user,
        );
        CloseHandle(handle);
        let created = (u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime);
        (ok != 0 && created != 0).then_some(Instance {
            pid,
            session,
            created,
        })
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Registration {
    explorer: Instance,
    owner: Instance,
    path: String,
    hwnd: usize,
    uid: u32,
    guid: Option<String>,
    callback: u32,
    version: Option<u32>,
    #[serde(default)]
    hidden: bool,
}

impl Registration {
    fn usable(&self) -> bool {
        self.hwnd != 0
            && self.owner.session == self.explorer.session
            && !self.path.is_empty()
            && self.path.len() <= 4096
            && (WM_USER..=0xffff).contains(&self.callback)
            && matches!(self.version, Some(0 | 3 | 4))
            && self.guid.as_ref().is_none_or(|g| {
                g.len() == 36
                    && u128::from_str_radix(&g.replace('-', ""), 16).is_ok_and(|id| id != 0)
            })
    }

    fn matches(
        &self,
        pid: u32,
        path: &str,
        hwnd: usize,
        uid: Option<u32>,
        guid: Option<&str>,
    ) -> bool {
        self.owner.pid == pid
            && self.path.eq_ignore_ascii_case(path)
            && match (&self.guid, guid) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b) && (hwnd == 0 || hwnd == self.hwnd),
                (None, None) => hwnd == self.hwnd && uid == Some(self.uid),
                _ => false,
            }
    }

    fn icon(&self) -> LiveTrayIcon {
        LiveTrayIcon {
            pid: self.owner.pid,
            hwnd: self.hwnd,
            uid: self.uid,
            guid: self.guid.clone(),
            callback_message: self.callback,
            version: self.version,
            exe_path: self.path.clone(),
            hidden: self.hidden,
            image: None,
            tooltip: String::new(),
        }
    }

    fn current(&self, explorer: Instance) -> bool {
        self.usable()
            && self.explorer == explorer
            && instance(self.owner.pid) == Some(self.owner)
            && is_live_icon_valid(&self.icon())
            && process_image_path(self.owner.pid).eq_ignore_ascii_case(&self.path)
    }
}

#[derive(Default)]
struct Cache {
    entries: Vec<Registration>,
    dirty: Option<mpsc::SyncSender<()>>,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache {
    entries: Vec::new(),
    dirty: None,
});

fn lock() -> MutexGuard<'static, Cache> {
    CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Cache {
    fn lookup(
        &self,
        pid: u32,
        path: &str,
        hwnd: usize,
        uid: Option<u32>,
        guid: Option<&str>,
    ) -> Option<Registration> {
        let mut matches = self
            .entries
            .iter()
            .filter(|r| r.matches(pid, path, hwnd, uid, guid));
        let first = matches.next()?;
        (matches.next().is_none() && !first.hidden && first.usable()).then(|| first.clone())
    }

    fn declared_version(&self, event: &ParsedTrayEvent, pid: u32, path: &str) -> Option<u32> {
        self.entries
            .iter()
            .find(|r| {
                r.matches(
                    pid,
                    path,
                    event.hwnd,
                    Some(event.uid),
                    event.guid.as_deref(),
                )
            })?
            .version
    }

    fn owns_guid(
        &self,
        guid: &str,
        owner: Instance,
        explorer: Instance,
        path: &str,
        hwnd: usize,
    ) -> bool {
        hwnd != 0
            && !path.is_empty()
            && self.entries.iter().any(|r| {
                r.callback != 0
                    && r.owner == owner
                    && r.explorer == explorer
                    && r.hwnd == hwnd
                    && r.path.eq_ignore_ascii_case(path)
                    && r.guid
                        .as_deref()
                        .is_some_and(|known| known.eq_ignore_ascii_case(guid))
            })
    }

    fn changed(&self) {
        if let Some(tx) = &self.dirty {
            // One pending wakeup covers all changes until the writer snapshots.
            let _ = tx.try_send(());
        }
    }

    fn update(
        &mut self,
        event: &ParsedTrayEvent,
        path: &str,
        owner: Option<Instance>,
        explorer: Option<Instance>,
        accepted: bool,
    ) {
        let same = |r: &Registration| match (&event.guid, &r.guid) {
            (Some(a), Some(b)) => a == b,
            _ => event.hwnd == r.hwnd && event.uid == r.uid,
        };
        let index = self.entries.iter().position(same);
        if !accepted && (event.message != NIM_ADD || index.is_some() || event.hidden == Some(true))
        {
            return;
        }
        let old = index.map(|i| &self.entries[i]);
        let next = match (event.message, owner, explorer) {
            (NIM_ADD | NIM_MODIFY | NIM_SETVERSION, Some(owner), Some(explorer))
                if event.message == NIM_ADD || old.is_none() =>
            {
                // A rejected duplicate only identifies a candidate. Require
                // accepted callback and version updates before using it.
                Some(Registration {
                    explorer,
                    owner,
                    path: path.to_owned(),
                    hwnd: event.hwnd,
                    uid: event.uid,
                    guid: event.guid.clone(),
                    hidden: event.message != NIM_SETVERSION && event.hidden == Some(true),
                    callback: if accepted && event.message != NIM_SETVERSION {
                        event.callback_message.unwrap_or_default()
                    } else {
                        0
                    },
                    version: if accepted && event.message == NIM_ADD {
                        Some(0)
                    } else {
                        event.version
                    },
                })
            }
            (NIM_MODIFY | NIM_SETVERSION, Some(owner), Some(explorer)) => {
                old.filter(|r| {
                    r.owner == owner
                        && r.explorer == explorer
                        && r.hwnd == event.hwnd
                        && r.uid == event.uid
                        && r.guid == event.guid
                        && r.path.eq_ignore_ascii_case(path)
                })
                .map(|r| {
                    let mut next = r.clone();
                    // Visibility is independent of registration. SETVERSION can
                    // reuse an ADD packet with stale state bits.
                    if event.message == NIM_MODIFY
                        && let Some(hidden) = event.hidden
                    {
                        next.hidden = hidden;
                    }
                    if event.message == NIM_SETVERSION {
                        next.version = event.version;
                    } else if let Some(callback) = event.callback_message {
                        next.callback = callback;
                    }
                    next
                })
            }
            _ => None,
        };
        if old == next.as_ref() {
            return;
        }
        if let Some(i) = index {
            self.entries.swap_remove(i);
        }
        if let Some(r) = next {
            // Match the live store's preference for visible registrations.
            if accepted
                && !r.hidden
                && self.entries.len() >= MAX_LIVE_TRAY_ICONS
                && let Some(i) = self.entries.iter().position(|entry| entry.hidden)
            {
                self.entries.swap_remove(i);
            }
            if self.entries.len() < MAX_LIVE_TRAY_ICONS {
                self.entries.push(r);
            }
        }
        self.changed();
    }
}

pub(super) fn observe(
    event: &ParsedTrayEvent,
    pid: u32,
    path: &str,
    explorer: u32,
    accepted: bool,
) {
    if !matches!(
        event.message,
        NIM_ADD | NIM_MODIFY | NIM_DELETE | NIM_SETVERSION
    ) || (!accepted && event.message != NIM_ADD)
        || (event.message == NIM_MODIFY
            && event.callback_message.is_none()
            && event.hidden.is_none())
    {
        return;
    }
    let owner = instance(pid);
    let shell = instance(explorer);
    lock().update(event, path, owner, shell, accepted);
}

/// Protocol the app itself declared for this icon, now or before the Dock restarted.
pub(super) fn declared_version(event: &ParsedTrayEvent, pid: u32, path: &str) -> Option<u32> {
    lock().declared_version(event, pid, path)
}

/// Whether an accepted registration in this Explorer session already proves `guid`
/// belongs to `(pid, hwnd, path)` (avoids registry scans and covers dock restarts on Windows 10).
pub(super) fn owns_guid(guid: &str, pid: u32, explorer: u32, path: &str, hwnd: usize) -> bool {
    if pid == 0 || hwnd == 0 || path.is_empty() {
        return false;
    }
    let (Some(owner), Some(shell)) = (instance(pid), instance(explorer)) else {
        return false;
    };
    lock().owns_guid(guid, owner, shell, path, hwnd)
}

pub(super) fn clear() {
    let mut cache = lock();
    cache.entries.clear();
    cache.changed();
}

/// Resolve only an exact, still registered icon for a user gesture.
pub fn recovered_callback(
    pid: u32,
    path: &str,
    hwnd: usize,
    uid: Option<u32>,
    guid: Option<&str>,
) -> Option<LiveTrayIcon> {
    let record = lock().lookup(pid, path, hwnd, uid, guid)?;
    // GetRect can synchronously re-enter the observer. Never hold a lock
    // across Shell calls, and recheck for a concurrent delete or replacement.
    if !record.current(instance(native_tray::find()?.pid)?)
        || super::icon_is_gone(record.hwnd, Some(record.uid), record.guid.as_deref())
        || !lock().entries.contains(&record)
    {
        return None;
    }
    Some(record.icon())
}

fn cache_path() -> Option<PathBuf> {
    let session = instance(std::process::id())?.session;
    std::env::var_os("LOCALAPPDATA").filter(|p| Path::new(p).is_absolute())?;
    Some(
        opentaskbar_core::paths::shared_app_data_dir()
            .join(format!("tray-registration-v1-{session}.json")),
    )
}

fn load(path: &Path) -> Option<Vec<Registration>> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let records: Vec<Registration> = serde_json::from_slice(&bytes).ok()?;
    (records.len() <= MAX_LIVE_TRAY_ICONS).then_some(records)
}

fn save(path: &Path, records: &[Registration]) -> io::Result<()> {
    let bytes = serde_json::to_vec(records)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = File::create_new(&tmp)?;
    let result = file.write_all(&bytes);
    drop(file);
    result
        .and_then(|()| fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(tmp);
        })
}

pub(super) fn start() -> Option<JoinHandle<()>> {
    let path = cache_path()?;
    let mut entries = load(&path).unwrap_or_default();
    let shell = native_tray::find().and_then(|tray| instance(tray.pid));
    let before = entries.len();
    entries.retain(|r| shell.is_some_and(|s| r.current(s)));
    let pruned = before != entries.len();
    let destination = path.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    let writer = thread::Builder::new()
        .name("tray-cache".into())
        .spawn(move || {
            while rx.recv().is_ok() {
                thread::sleep(Duration::from_millis(150));
                let records: Vec<_> = lock()
                    .entries
                    .iter()
                    .filter(|r| r.usable())
                    .cloned()
                    .collect();
                if save(&destination, &records).is_err() {
                    // A stale file must not outlive a failed invalidation.
                    let _ = fs::remove_file(&destination);
                }
            }
        })
        .ok();
    if writer.is_none() {
        // Disable disk recovery when invalidations cannot be persisted.
        let _ = fs::remove_file(path);
        return None;
    }
    *lock() = Cache {
        entries,
        dirty: Some(tx),
    };
    if pruned {
        lock().changed();
    }
    writer
}

pub(super) fn stop(writer: Option<JoinHandle<()>>) {
    lock().dirty.take();
    if let Some(handle) = writer {
        let _ = handle.join();
    }
    lock().entries.clear();
}

#[cfg(test)]
#[path = "../../tests/unit/tray_recovery_tests.rs"]
mod tests;
