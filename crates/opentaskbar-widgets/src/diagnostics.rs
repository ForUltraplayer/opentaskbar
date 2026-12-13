//! GPU snapshot and per-application audio mixer data providers (data layer only, no UI).
//!
//! GPU utilization, engine name and temperature come from `telemetry`; this module only assembles
//! them into `GpuSnapshot` for the stats flyout. Application audio sessions are enumerated through
//! WASAPI (`IMMDeviceEnumerator` -> `IAudioSessionManager2` -> `IAudioSessionEnumerator`) with
//! `ISimpleAudioVolume` for control.
//!
//! All COM objects are reference-counted `windows` interfaces and are released by their `Drop`
//! implementation. Strings returned by COM are freed with `CoTaskMemFree`, and COM initialization
//! is balanced by `ComGuard`.
#![allow(clippy::borrow_as_ptr)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(clippy::map_unwrap_or)]

use std::collections::{HashMap, HashSet};

use opentaskbar_core::i18n as loc;

use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, IAudioSessionControl, IAudioSessionControl2, IAudioSessionManager2,
    IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eConsole, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::core::{Interface, PWSTR};
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};

use opentaskbar_platform::core_audio::{
    AppAudioSession as CoreAppAudioSession, AppAudioSessionState, AudioEvent, AudioEventKind,
    find_app_session,
};

// ---------------------------------------------------------------------------
// Small pure helpers (also used by the unit tests at the bottom).
// ---------------------------------------------------------------------------

/// Clamps to `[0, 1]`; non-finite input becomes `0.0` rather than panicking.
fn clamp_unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Stable session key: `"<pid>:<exe-stem>"` (reference used `pid:hwn?`, which is not stable across restarts).
pub(crate) fn session_id(pid: u32, exe_stem: &str) -> String {
    format!("{pid}:{}", sanitize_stem(exe_stem))
}

fn parse_session_id(id: &str) -> Option<(u32, &str)> {
    let (pid, stem) = id.split_once(':')?;
    let pid = pid.parse::<u32>().ok()?;
    if stem.is_empty() || stem.contains(':') {
        return None;
    }
    Some((pid, stem))
}

fn sanitize_stem(stem: &str) -> String {
    stem.trim()
        .chars()
        .map(|c| if c == ':' || c.is_control() { '_' } else { c })
        .collect()
}

/// File-name stem without the `.exe` suffix (case-insensitive).
pub(crate) fn exe_stem(path: &str) -> &str {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path).trim();
    let Some(cut) = name.len().checked_sub(4) else {
        return name;
    };
    // `get()` also rejects a `cut` that lands inside a multi-byte UTF-8 character, where the
    // previous `name[name.len() - 4..]` slice panicked.
    match name.get(cut..) {
        Some(suffix) if suffix.eq_ignore_ascii_case(".exe") => &name[..cut],
        _ => name,
    }
}

// ---------------------------------------------------------------------------
// Per-application audio sessions (WASAPI)
// ---------------------------------------------------------------------------

/// One mixer row. `id` is the stable `"<pid>:<exe-stem>"` key used by the setters.
#[derive(Clone, Debug)]
pub struct AppAudioSession {
    pub id: String,
    pub label: String,
    pub exe_path: Option<String>,
    pub active: bool,
    pub volume: f32,
    pub muted: bool,
}

/// Balances `CoInitializeEx` for callers that are not already initialized on this thread.
struct ComGuard {
    initialized: bool,
}

impl ComGuard {
    fn new() -> Self {
        // SAFETY: no out-pointer; `RPC_E_CHANGED_MODE` is handled by skipping the matching uninit.
        let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
        Self { initialized }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: paired with a successful `CoInitializeEx` above.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Copies a COM-allocated `PWSTR` and frees it with `CoTaskMemFree`.
unsafe fn take_pwstr(text: PWSTR) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: COM owns a NUL-terminated wide string at this pointer.
    unsafe {
        let value = text.to_string().ok();
        CoTaskMemFree(Some(text.as_ptr().cast()));
        value.filter(|value| !value.is_empty())
    }
}

/// Reads a process' full executable image path with `QueryFullProcessImageNameW`.
fn exe_path_for_pid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    // SAFETY: `OpenProcess` returns a handle we close below; the buffer outlives the call.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut len) != 0;
        let _ = CloseHandle(process);
        if !ok || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buffer[..len as usize]);
        (!full.is_empty()).then_some(full)
    }
}

/// Human/machine name of a session: system sounds, executable stem, or display name fallback.
unsafe fn session_stem(
    control: &IAudioSessionControl,
    ctl2: &IAudioSessionControl2,
    pid: u32,
    exe_path: Option<&str>,
) -> Option<String> {
    // SAFETY: all interfaces are live COM objects obtained from the session enumerator.
    unsafe {
        // `IsSystemSoundsSession()` returns `S_OK` (0) for system sounds and `S_FALSE` (1)
        // for normal apps; `S_FALSE.is_ok()` is true, so compare directly against `S_OK`.
        if pid == 0 || ctl2.IsSystemSoundsSession() == S_OK {
            return Some("SystemSounds".to_owned());
        }
        if let Some(path) = exe_path {
            let stem = exe_stem(path);
            if !stem.is_empty() {
                return Some(stem.to_owned());
            }
        }
        match control.GetDisplayName() {
            Ok(name) => take_pwstr(name),
            Err(_) => None,
        }
    }
}

unsafe fn session_from_control(
    control: &IAudioSessionControl,
    own_pid: u32,
) -> Option<AppAudioSession> {
    // SAFETY: `control` is a live `IAudioSessionControl` from `IAudioSessionEnumerator::GetSession`.
    unsafe {
        let state = control.GetState().ok()?.0;
        if !(0..=1).contains(&state) {
            return None; // inactive/active only; skip expired sessions.
        }
        let active = state == 1;
        let ctl2 = control.cast::<IAudioSessionControl2>().ok()?;
        let pid = ctl2.GetProcessId().unwrap_or(0);
        let is_system = pid == 0 || ctl2.IsSystemSoundsSession() == S_OK;
        if pid == own_pid && !is_system {
            return None;
        }
        let volume_interface = control.cast::<ISimpleAudioVolume>().ok()?;
        let volume = clamp_unit(volume_interface.GetMasterVolume().ok()?);
        let muted = volume_interface.GetMute().ok()?.as_bool();
        let exe_path = if is_system {
            None
        } else {
            exe_path_for_pid(pid)
        };
        let stem = session_stem(control, &ctl2, pid, exe_path.as_deref())
            .unwrap_or_else(|| format!("pid-{pid}"));
        let label = if stem == "SystemSounds" {
            loc::t("SystemSounds")
        } else {
            stem.clone()
        };
        Some(AppAudioSession {
            id: session_id(pid, &stem),
            label,
            exe_path,
            active,
            volume,
            muted,
        })
    }
}

/// Deduplicates per-app audio sessions so System Sounds appears at most once and multi-process
/// apps (e.g. Chrome/Discord) collapse into a single row preferring an active session.
pub(crate) fn deduplicate_audio_sessions(raw: Vec<AppAudioSession>) -> Vec<AppAudioSession> {
    let mut by_key: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<AppAudioSession> = Vec::new();
    for session in raw {
        let key = parse_session_id(&session.id)
            .map(|(_, stem)| stem.to_ascii_lowercase())
            .unwrap_or_else(|| session.label.to_ascii_lowercase());
        if let Some(&idx) = by_key.get(&key) {
            let replace = session.active && !out[idx].active;
            if replace {
                let fallback_path = out[idx].exe_path.clone();
                out[idx] = session;
                if out[idx].exe_path.is_none() {
                    out[idx].exe_path = fallback_path;
                }
            } else if out[idx].exe_path.is_none() {
                out[idx].exe_path = session.exe_path;
            }
        } else {
            by_key.insert(key, out.len());
            out.push(session);
        }
    }
    // Keep active apps first, inactive apps next, and System Sounds at the end.
    out.sort_by_key(|s| {
        let is_sys = parse_session_id(&s.id)
            .is_some_and(|(_, stem)| stem.eq_ignore_ascii_case("SystemSounds"));
        (is_sys, !s.active, s.label.to_ascii_lowercase())
    });
    out
}

/// Lists deduplicated app mixer rows, prioritizing the default render endpoint.
pub fn list_app_audio_sessions() -> Vec<AppAudioSession> {
    let _com = ComGuard::new();
    let mut raw = Vec::new();
    let mut seen_ids = HashSet::new();

    // SAFETY: COM interfaces manage their own reference counts and are released on Drop.
    unsafe {
        let Ok(enumerator) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return raw;
        };
        let own_pid = std::process::id();
        let collect_device = |device: &windows::Win32::Media::Audio::IMMDevice,
                              raw: &mut Vec<AppAudioSession>,
                              seen_ids: &mut HashSet<String>| {
            let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                return;
            };
            let Ok(session_enum) = manager.GetSessionEnumerator() else {
                return;
            };
            let Ok(session_count) = session_enum.GetCount() else {
                return;
            };
            for session_index in 0..session_count.clamp(0, 64) {
                let Ok(control) = session_enum.GetSession(session_index) else {
                    continue;
                };
                if let Some(session) = session_from_control(&control, own_pid)
                    && seen_ids.insert(session.id.clone())
                {
                    raw.push(session);
                }
            }
        };

        // Enumerate the default render endpoint first; only scan other endpoints if none found.
        if let Ok(default_dev) = enumerator.GetDefaultAudioEndpoint(eRender, eConsole) {
            collect_device(&default_dev, &mut raw, &mut seen_ids);
        }
        if raw.is_empty()
            && let Ok(devices) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            && let Ok(count) = devices.GetCount()
        {
            for device_index in 0..count.min(64) {
                if let Ok(device) = devices.Item(device_index) {
                    collect_device(&device, &mut raw, &mut seen_ids);
                }
            }
        }
    }
    deduplicate_audio_sessions(raw)
}

/// Locates all live `ISimpleAudioVolume` handles matching the grouped app stem (or PID+stem).
unsafe fn find_session_volumes(pid: u32, stem: &str) -> Vec<ISimpleAudioVolume> {
    let mut out = Vec::new();
    // SAFETY: all COM interfaces are owned by local variables and release on Drop.
    unsafe {
        let Ok(enumerator) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return out;
        };
        let Ok(devices) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
            return out;
        };
        let Ok(device_count) = devices.GetCount() else {
            return out;
        };
        for device_index in 0..device_count.min(64) {
            let Ok(device) = devices.Item(device_index) else {
                continue;
            };
            let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                continue;
            };
            let Ok(sessions) = manager.GetSessionEnumerator() else {
                continue;
            };
            let Ok(count) = sessions.GetCount() else {
                continue;
            };
            for session_index in 0..count.clamp(0, 64) {
                let Ok(control) = sessions.GetSession(session_index) else {
                    continue;
                };
                let Ok(ctl2) = control.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let sess_pid = ctl2.GetProcessId().unwrap_or(0);
                let exe_path = exe_path_for_pid(sess_pid);
                let matches = session_stem(&control, &ctl2, sess_pid, exe_path.as_deref())
                    .is_some_and(|name| sanitize_stem(&name).eq_ignore_ascii_case(stem))
                    || (sess_pid == pid && pid != 0);
                if matches && let Ok(volume) = control.cast::<ISimpleAudioVolume>() {
                    out.push(volume);
                }
            }
        }
    }
    out
}

/// Sets an app's volume in `[0, 1]`. Returns `false` for an unknown id or invalid value.
pub fn set_app_volume(id: &str, volume_01: f32) -> bool {
    if !volume_01.is_finite() {
        return false;
    }
    let Some((pid, stem)) = parse_session_id(id) else {
        return false;
    };
    let _com = ComGuard::new();
    let clamped = clamp_unit(volume_01);
    // SAFETY: `find_session_volumes` only returns live COM interfaces.
    unsafe {
        let volumes = find_session_volumes(pid, stem);
        let mut ok = false;
        for volume in volumes {
            if volume.SetMasterVolume(clamped, std::ptr::null()).is_ok() {
                ok = true;
            }
        }
        ok
    }
}

/// Mutes / unmutes an app session. Returns `false` for an unknown id.
pub fn set_app_mute(id: &str, muted: bool) -> bool {
    let Some((pid, stem)) = parse_session_id(id) else {
        return false;
    };
    let _com = ComGuard::new();
    // SAFETY: `find_session_volumes` only returns live COM interfaces.
    unsafe {
        let volumes = find_session_volumes(pid, stem);
        let mut ok = false;
        for volume in volumes {
            if volume.SetMute(muted, std::ptr::null()).is_ok() {
                ok = true;
            }
        }
        ok
    }
}

// ---------------------------------------------------------------------------
// Pure unit tests (no COM / PDH required).
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "../tests/unit/diagnostics_tests.rs"]
mod tests;

// ---------------------------------------------------------------------------
// session lifetime / optimistic volume rollback (core_audio based).
// ---------------------------------------------------------------------------

/// A single optimistic volume change with rollback support.
#[derive(Clone, Debug)]
pub struct VolumeRollback {
    pub session_key: String,
    pub previous_volume: f32,
    pub previous_mute: bool,
    pub requested_volume: f32,
    committed: bool,
}

impl VolumeRollback {
    pub fn begin(
        session_key: &str,
        previous_volume: f32,
        previous_mute: bool,
        requested: f32,
    ) -> Self {
        Self {
            session_key: session_key.to_owned(),
            previous_volume,
            previous_mute,
            requested_volume: clamp_unit(requested),
            committed: false,
        }
    }

    /// Commits the change; returns the value the UI should show.
    pub fn commit(&mut self, write_ok: bool) -> f32 {
        self.committed = write_ok;
        if write_ok {
            self.requested_volume
        } else {
            self.previous_volume
        }
    }

    /// Restores the original level if the write failed (or the session vanished).
    pub fn rollback(&self) -> Option<(f32, bool)> {
        (!self.committed).then_some((self.previous_volume, self.previous_mute))
    }

    pub fn needs_rollback(&self) -> bool {
        !self.committed
    }
}

/// Maps mixer slider IDs to released session handles.
#[derive(Default)]
pub struct SessionRegistry {
    sessions: HashMap<u32, CoreAppAudioSession>,
    rollbacks: HashMap<u32, VolumeRollback>,
}

impl SessionRegistry {
    pub fn attach(&mut self, slider_id: u32, session: CoreAppAudioSession) {
        self.release(slider_id);
        self.sessions.insert(slider_id, session);
        self.rollbacks.remove(&slider_id);
    }

    /// Releases the COM session held by a slider. Idempotent (`Dispose` guard).
    /// Any pending optimistic rollback is dropped with the session so a reused
    /// slider cannot apply a stale level from a previous owner.
    pub fn release(&mut self, slider_id: u32) -> bool {
        let removed = self.sessions.remove(&slider_id).is_some();
        self.rollbacks.remove(&slider_id);
        removed
    }

    pub fn release_all(&mut self) {
        self.sessions.clear();
        self.rollbacks.clear();
    }

    pub fn get(&self, slider_id: u32) -> Option<&CoreAppAudioSession> {
        self.sessions.get(&slider_id)
    }

    /// Starts an optimistic volume change for a session.
    pub fn begin_volume_change(
        &mut self,
        slider_id: u32,
        requested: f32,
    ) -> Option<VolumeRollback> {
        let session = self.sessions.get(&slider_id)?;
        let rollback =
            VolumeRollback::begin(&session.name, session.volume, session.muted, requested);
        self.rollbacks.insert(slider_id, rollback.clone());
        Some(rollback)
    }

    /// Completes a volume change: on failure the original level is restored in the snapshot.
    pub fn finish_volume_change(&mut self, slider_id: u32, write_ok: bool) -> Option<f32> {
        let mut rollback = self.rollbacks.remove(&slider_id)?;
        // The session may have been released while the write was in flight.
        if !self.sessions.contains_key(&slider_id) {
            return None;
        }
        let shown = rollback.commit(write_ok);
        if !write_ok {
            if let Some(session) = self.sessions.get_mut(&slider_id) {
                session.volume = rollback.previous_volume;
                session.muted = rollback.previous_mute;
            }
        } else if let Some(session) = self.sessions.get_mut(&slider_id) {
            session.volume = shown;
        }
        Some(shown)
    }

    pub fn active_count(&self) -> usize {
        self.sessions.len()
    }

    /// Drops sessions whose audio event says the endpoint/app went away.
    pub fn on_events(&mut self, events: &[AudioEvent]) -> usize {
        let mut removed = 0usize;
        for event in events {
            if !matches!(
                event.kind,
                AudioEventKind::DefaultDeviceChanged
                    | AudioEventKind::DeviceRemoved
                    | AudioEventKind::DeviceStateChanged
            ) {
                continue;
            }
            let stale: Vec<u32> = self
                .sessions
                .iter()
                .filter(|(_, s)| s.state == AppAudioSessionState::Unavailable)
                .map(|(id, _)| *id)
                .collect();
            for id in stale {
                self.release(id);
                removed += 1;
            }
        }
        removed
    }
}

/// Picks the unambiguous session for a media source, then releases all rejected sessions.
pub fn select_and_release(
    sessions: Vec<CoreAppAudioSession>,
    source_id: &str,
) -> Option<CoreAppAudioSession> {
    let selected = find_app_session(&sessions, source_id);
    // In Rust, dropping the unused `CoreAppAudioSession` values releases their handles.
    drop(sessions);
    selected
}

#[cfg(test)]
#[path = "../tests/unit/diagnostics_ws_g_tests.rs"]
mod ws_g_tests;
