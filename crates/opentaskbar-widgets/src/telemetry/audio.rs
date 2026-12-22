#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::cast_lossless,
    clippy::map_unwrap_or,
    clippy::redundant_closure_for_method_calls
)]
use crate::telemetry::*;

pub struct AudioComGuard {
    pub(crate) initialized: bool,
}

impl AudioComGuard {
    pub(crate) fn new() -> Self {
        // SAFETY: no out-pointer; if the thread already initialized COM in another apartment
        // (`RPC_E_CHANGED_MODE`), `is_ok()` is false so `CoUninitialize` is skipped.
        let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
        Self { initialized }
    }
}

impl Drop for AudioComGuard {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: paired with the successful `CoInitializeEx` in `new()`.
            unsafe { CoUninitialize() };
        }
    }
}

pub fn endpoint_volume_for(flow: EDataFlow) -> Option<IAudioEndpointVolume> {
    unsafe {
        let en: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = en.GetDefaultAudioEndpoint(flow, eMultimedia).ok()?;
        dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}

pub fn default_audio_device_name(capture: bool) -> Option<String> {
    let _com = AudioComGuard::new();
    let flow = if capture { eCapture } else { eRender };
    unsafe {
        let en: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = en.GetDefaultAudioEndpoint(flow, eMultimedia).ok()?;
        let store = dev.OpenPropertyStore(STGM_READ).ok()?;
        let prop = store.GetValue(&PKEY_DEVICE_FRIENDLY_NAME).ok()?;
        let name = prop.to_string();
        (!name.trim().is_empty()).then_some(name.trim().to_owned())
    }
}

/// How long a cached render endpoint may be reused for *reads*. The 1 Hz
/// poll previously paid enumerator + endpoint activation on every call;
/// the endpoint object itself reports live volume/mute, so only a default
/// device *switch* can go stale — bounded by this TTL, and every write
/// path below invalidates immediately.
const ENDPOINT_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(5);

/// How long a cached `(volume, muted)` pair may be reused. Spec rebuilds and click
/// bursts read the same state several times per refresh; every write path below
/// invalidates immediately, so only externally changed volume can lag by this TTL.
const STATE_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(1);

thread_local! {
    static CACHED_RENDER_ENDPOINT: std::cell::RefCell<
        Option<(std::time::Instant, IAudioEndpointVolume)>,
    > = const { std::cell::RefCell::new(None) };
    static CACHED_AUDIO_STATE: TtlMemo<(u32, bool)> = const { TtlMemo::new(STATE_CACHE_TTL) };
}

fn invalidate_cached_render_endpoint() {
    CACHED_RENDER_ENDPOINT.with(|cell| {
        *cell.borrow_mut() = None;
    });
    CACHED_AUDIO_STATE.with(TtlMemo::invalidate);
}

fn cached_render_endpoint() -> Option<IAudioEndpointVolume> {
    CACHED_RENDER_ENDPOINT.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some((at, ep)) = slot.as_ref()
            && at.elapsed() < ENDPOINT_CACHE_TTL
        {
            return Some(ep.clone());
        }
        let ep = endpoint_volume_for(eRender)?;
        *slot = Some((std::time::Instant::now(), ep.clone()));
        Some(ep)
    })
}

pub fn get_audio_state() -> (u32, bool) {
    CACHED_AUDIO_STATE.with(|state| state.get_or_sample(read_audio_state))
}

fn read_audio_state() -> (u32, bool) {
    let _com = AudioComGuard::new();
    let Some(ep) = cached_render_endpoint() else {
        return (0, false);
    };
    unsafe {
        if let Ok(vol) = ep.GetMasterVolumeLevelScalar() {
            let muted = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
            return ((vol.clamp(0.0, 1.0) * 100.0).round() as u32, muted);
        }
    }
    // Stale endpoint (device removed/switched): drop the cache so the next
    // poll re-activates instead of reading a dead interface forever.
    invalidate_cached_render_endpoint();
    (0, false)
}

pub fn get_mic_state() -> Option<(u32, bool)> {
    let _com = AudioComGuard::new();
    let ep = endpoint_volume_for(eCapture)?;
    unsafe {
        let vol = ep
            .GetMasterVolumeLevelScalar()
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        let muted = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        Some(((vol * 100.0).round() as u32, muted))
    }
}

pub fn adjust_audio_volume(delta_pct: i32) {
    let _com = AudioComGuard::new();
    let Some(ep) = endpoint_volume_for(eRender) else {
        return;
    };
    unsafe {
        let next = (ep.GetMasterVolumeLevelScalar().unwrap_or(0.5) + delta_pct as f32 / 100.0)
            .clamp(0.0, 1.0);
        let _ = ep.SetMasterVolumeLevelScalar(next, std::ptr::null());
        if delta_pct > 0 {
            let _ = ep.SetMute(false, std::ptr::null());
        }
    }
    invalidate_cached_render_endpoint();
}

/// Sets output volume (`0..=100`). When `unmute_if_increasing` is `false` (e.g. scrolling down
/// while muted), lowers the level without unmuting the endpoint.
pub fn set_audio_volume_preserving_mute(pct: u32, unmute_if_increasing: bool) {
    let _com = AudioComGuard::new();
    let Some(ep) = endpoint_volume_for(eRender) else {
        return;
    };
    let scalar = (pct.min(100) as f32) / 100.0;
    unsafe {
        let _ = ep.SetMasterVolumeLevelScalar(scalar, std::ptr::null());
        if unmute_if_increasing && pct > 0 {
            let _ = ep.SetMute(false, std::ptr::null());
        }
    }
    invalidate_cached_render_endpoint();
}

pub fn set_audio_volume(pct: u32) {
    set_audio_volume_preserving_mute(pct, true);
}

pub fn toggle_audio_mute() {
    let _com = AudioComGuard::new();
    let Some(ep) = endpoint_volume_for(eRender) else {
        return;
    };
    unsafe {
        let muted = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        let _ = ep.SetMute(!muted, std::ptr::null());
    }
    invalidate_cached_render_endpoint();
}

pub fn set_mic_volume(pct: u32) {
    let _com = AudioComGuard::new();
    let Some(ep) = endpoint_volume_for(eCapture) else {
        return;
    };
    let scalar = (pct.min(100) as f32) / 100.0;
    unsafe {
        let _ = ep.SetMasterVolumeLevelScalar(scalar, std::ptr::null());
        if pct > 0 {
            let _ = ep.SetMute(false, std::ptr::null());
        }
    }
}

pub fn toggle_mic_mute() {
    let _com = AudioComGuard::new();
    let Some(ep) = endpoint_volume_for(eCapture) else {
        return;
    };
    unsafe {
        let muted = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        let _ = ep.SetMute(!muted, std::ptr::null());
    }
}

struct MtaGuard(bool);

impl MtaGuard {
    fn enter() -> Self {
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
        // SAFETY: paired with CoUninitialize only when S_OK or S_FALSE is returned.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self(hr.is_ok())
    }
}

impl Drop for MtaGuard {
    fn drop(&mut self) {
        if self.0 {
            use windows::Win32::System::Com::CoUninitialize;
            // SAFETY: balances a successful CoInitializeEx on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

enum MediaWorkerOp {
    Command { vk: u16, command: MediaCommand },
    Seek(f64),
}

struct MediaQueue {
    commands: std::collections::VecDeque<(u16, MediaCommand)>,
    pending_seek: Option<f64>,
}

struct MediaWorker {
    queue: std::sync::Mutex<MediaQueue>,
    wake: std::sync::Condvar,
}

const MAX_PENDING_MEDIA_COMMANDS: usize = 8;

fn media_worker() -> Option<&'static std::sync::Arc<MediaWorker>> {
    use std::sync::{Arc, Condvar, Mutex, OnceLock};
    static WORKER: OnceLock<Option<Arc<MediaWorker>>> = OnceLock::new();
    WORKER
        .get_or_init(|| {
            let state = Arc::new(MediaWorker {
                queue: Mutex::new(MediaQueue {
                    commands: std::collections::VecDeque::new(),
                    pending_seek: None,
                }),
                wake: Condvar::new(),
            });
            let bg = Arc::clone(&state);
            std::thread::Builder::new()
                .name("media-command".to_owned())
                .spawn(move || {
                    let _mta = MtaGuard::enter();
                    loop {
                        let op = {
                            let mut guard = bg
                                .queue
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            while guard.commands.is_empty() && guard.pending_seek.is_none() {
                                guard = bg
                                    .wake
                                    .wait(guard)
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                            }
                            if let Some((vk, command)) = guard.commands.pop_front() {
                                MediaWorkerOp::Command { vk, command }
                            } else if let Some(target_secs) = guard.pending_seek.take() {
                                MediaWorkerOp::Seek(target_secs)
                            } else {
                                continue;
                            }
                        };
                        match op {
                            MediaWorkerOp::Command { vk, command } => {
                                dispatch_media_command(vk, command);
                            }
                            MediaWorkerOp::Seek(target_secs) => {
                                let _ = media_seek_secs(target_secs);
                            }
                        }
                    }
                })
                .ok()?;
            Some(state)
        })
        .as_ref()
}

fn dispatch_media_command(vk: u16, command: MediaCommand) {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager;
    // SMTC is the precise path, but players without a registered session still
    // need the classic global media key.
    let handled = (|| {
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .and_then(|operation| operation.join())
            .ok()?;
        let session = select_smtc_session(&manager)?;
        let operation = match command {
            MediaCommand::TogglePlayback => session.TryTogglePlayPauseAsync(),
            MediaCommand::Previous => session.TrySkipPreviousAsync(),
            MediaCommand::Next => session.TrySkipNextAsync(),
        };
        operation.ok()?.join().ok()?;
        Some(())
    })();
    if handled.is_none() {
        send_media_key_input(vk);
    }
}

pub fn send_media_vk(vk: u16) {
    let command = match vk {
        VK_MEDIA_PLAY_PAUSE => MediaCommand::TogglePlayback,
        VK_MEDIA_PREV_TRACK => MediaCommand::Previous,
        VK_MEDIA_NEXT_TRACK => MediaCommand::Next,
        _ => return,
    };
    if let Some(worker) = media_worker() {
        let mut guard = worker
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.commands.len() >= MAX_PENDING_MEDIA_COMMANDS {
            guard.commands.pop_front();
        }
        guard.commands.push_back((vk, command));
        drop(guard);
        worker.wake.notify_one();
    } else {
        send_media_key_input(vk);
    }
}

/// Fallback for players that do not publish an SMTC session: inject the same
/// global media key the Windows taskbar uses.
fn send_media_key_input(vk: u16) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    };

    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [key(0), key(KEYEVENTF_KEYUP)];
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

/// Seeks the active SMTC session to `secs` from the start of the current track.
pub fn media_seek(secs: u64) -> bool {
    media_seek_secs(secs as f64)
}

/// Seeks the active SMTC session to fractional `secs` from the start of the current track,
/// honouring `StartTime`, `EndTime`, and `Controls().IsPlaybackPositionEnabled()`.
///
/// Blocking: never call this from the UI thread. Scrub/seek UI goes through
/// [`request_media_seek`], which runs this on a worker and coalesces requests.
pub fn media_seek_secs(secs: f64) -> bool {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager;
    if !secs.is_finite() || secs < 0.0 {
        return false;
    }
    let _mta = MtaGuard::enter();
    let manager = match GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
        .and_then(|op| op.join())
    {
        Ok(m) => m,
        Err(_) => return false,
    };
    let Some(session) = select_smtc_session(&manager) else {
        return false;
    };
    let can_seek = session
        .GetPlaybackInfo()
        .ok()
        .and_then(|info| info.Controls().ok())
        .and_then(|controls| controls.IsPlaybackPositionEnabled().ok())
        .unwrap_or(false);
    if !can_seek {
        return false;
    }
    let (start_ticks, end_ticks) = session
        .GetTimelineProperties()
        .ok()
        .map(|tl| {
            let start = tl.StartTime().map(|t| t.Duration.max(0)).unwrap_or(0);
            let end = tl.EndTime().map(|t| t.Duration.max(0)).unwrap_or(0);
            (start, end)
        })
        .unwrap_or((0, 0));
    let span_ticks = end_ticks.saturating_sub(start_ticks);
    let offset_ticks = (secs.min(u32::MAX as f64) * 10_000_000.0).round() as i64;
    let clamped_offset = if span_ticks > 0 {
        offset_ticks.clamp(0, span_ticks)
    } else {
        offset_ticks.max(0)
    };
    let ticks = start_ticks.saturating_add(clamped_offset);
    session
        .TryChangePlaybackPositionAsync(ticks)
        .and_then(|op| op.join())
        .unwrap_or(false)
}

/// Dispatches [`media_seek_secs`] onto the shared MTA media worker so the UI
/// thread never blocks on WinRT round-trips and rapid scrubs coalesce without
/// spawning a thread per sample.
pub fn request_media_seek(target_secs: f64) -> bool {
    let Some(worker) = media_worker() else {
        opentaskbar_core::log::warn("Media seek worker failed to start.");
        return false;
    };
    let mut guard = worker
        .queue
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.pending_seek = Some(target_secs);
    drop(guard);
    worker.wake.notify_one();
    true
}
