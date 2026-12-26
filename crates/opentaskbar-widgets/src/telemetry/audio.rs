#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::cast_lossless,
    clippy::map_unwrap_or,
    clippy::redundant_closure_for_method_calls
)]
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use windows_future::{AsyncOperationCompletedHandler, AsyncStatus, IAsyncOperation};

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
/// device *switch* can go stale, bounded by this TTL, and every write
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
    static CACHED_CAPTURE_ENDPOINT: std::cell::RefCell<
        Option<(std::time::Instant, IAudioEndpointVolume)>,
    > = const { std::cell::RefCell::new(None) };
    static CACHED_AUDIO_STATE: TtlMemo<(u32, bool)> = const { TtlMemo::new(STATE_CACHE_TTL) };
}

fn invalidate_cached_render_endpoint() {
    CACHED_RENDER_ENDPOINT.with(|cell| {
        *cell.borrow_mut() = None;
    });
    CACHED_CAPTURE_ENDPOINT.with(|cell| {
        *cell.borrow_mut() = None;
    });
    CACHED_AUDIO_STATE.with(TtlMemo::invalidate);
}

fn cached_capture_endpoint() -> Option<IAudioEndpointVolume> {
    CACHED_CAPTURE_ENDPOINT.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some((at, ep)) = slot.as_ref()
            && at.elapsed() < ENDPOINT_CACHE_TTL
        {
            return Some(ep.clone());
        }
        let ep = endpoint_volume_for(eCapture)?;
        *slot = Some((std::time::Instant::now(), ep.clone()));
        Some(ep)
    })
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

pub(crate) fn read_audio_state() -> (u32, bool) {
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
    read_mic_state()
}

pub(crate) fn read_mic_state() -> Option<(u32, bool)> {
    let _com = AudioComGuard::new();
    let ep = cached_capture_endpoint()?;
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
    let Some(ep) = cached_render_endpoint() else {
        return;
    };
    let (next_pct, next_muted) = unsafe {
        let next = (ep.GetMasterVolumeLevelScalar().unwrap_or(0.5) + delta_pct as f32 / 100.0)
            .clamp(0.0, 1.0);
        let _ = ep.SetMasterVolumeLevelScalar(next, std::ptr::null());
        let muted = if delta_pct > 0 {
            let _ = ep.SetMute(false, std::ptr::null());
            false
        } else {
            ep.GetMute().map(|b| b.as_bool()).unwrap_or(false)
        };
        ((next * 100.0).round() as u32, muted)
    };
    remember_audio_state((next_pct, next_muted));
}

/// Sets output volume (`0..=100`). When `unmute_if_increasing` is `false` (e.g. scrolling down
/// while muted), lowers the level without unmuting the endpoint.
pub fn set_audio_volume_preserving_mute(pct: u32, unmute_if_increasing: bool) {
    let _com = AudioComGuard::new();
    let Some(ep) = cached_render_endpoint() else {
        return;
    };
    let clamped = pct.min(100);
    let scalar = (clamped as f32) / 100.0;
    let next_muted = unsafe {
        let _ = ep.SetMasterVolumeLevelScalar(scalar, std::ptr::null());
        if unmute_if_increasing && clamped > 0 {
            let _ = ep.SetMute(false, std::ptr::null());
            false
        } else {
            ep.GetMute().map(|b| b.as_bool()).unwrap_or(false)
        }
    };
    remember_audio_state((clamped, next_muted));
}

pub fn set_audio_volume(pct: u32) {
    set_audio_volume_preserving_mute(pct, true);
}

pub fn toggle_audio_mute() {
    let _com = AudioComGuard::new();
    let Some(ep) = cached_render_endpoint() else {
        return;
    };
    let next_muted = unsafe {
        let muted = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        let _ = ep.SetMute(!muted, std::ptr::null());
        !muted
    };
    let vol = unsafe {
        (ep.GetMasterVolumeLevelScalar()
            .unwrap_or(0.0)
            .clamp(0.0, 1.0)
            * 100.0)
            .round() as u32
    };
    remember_audio_state((vol, next_muted));
}

fn remember_audio_state(state: (u32, bool)) {
    CACHED_AUDIO_STATE.with(|memo| memo.store(state));
    super::audio_cache::note_audio_state(state);
}

/// Immediately updates the cached output volume/mute so slider UIs repaint
/// optimistically while the Core Audio write completes off the UI thread.
pub fn note_audio_volume_optimistic(pct: u32) {
    let clamped = pct.min(100);
    let (_, prev_muted) = super::audio_cache::audio_snapshot_peek().audio;
    let next_muted = if clamped > 0 { false } else { prev_muted };
    remember_audio_state((clamped, next_muted));
}

/// Immediately updates the cached mic volume/mute so slider UIs repaint
/// optimistically while the Core Audio write completes off the UI thread.
pub fn note_mic_volume_optimistic(pct: u32) {
    let clamped = pct.min(100);
    let prev_muted = super::audio_cache::audio_snapshot_peek()
        .mic
        .is_some_and(|(_, muted)| muted);
    let next_muted = if clamped > 0 { false } else { prev_muted };
    super::audio_cache::note_mic_state(Some((clamped, next_muted)));
}

pub fn set_mic_volume(pct: u32) {
    let _com = AudioComGuard::new();
    let Some(ep) = cached_capture_endpoint() else {
        return;
    };
    let clamped = pct.min(100);
    let scalar = (clamped as f32) / 100.0;
    let muted = unsafe {
        let _ = ep.SetMasterVolumeLevelScalar(scalar, std::ptr::null());
        if clamped > 0 {
            let _ = ep.SetMute(false, std::ptr::null());
            false
        } else {
            ep.GetMute().map(|b| b.as_bool()).unwrap_or(false)
        }
    };
    super::audio_cache::note_mic_state(Some((clamped, muted)));
}

pub fn toggle_mic_mute() {
    let _com = AudioComGuard::new();
    let Some(ep) = cached_capture_endpoint() else {
        return;
    };
    let (vol, next_muted) = unsafe {
        let muted = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        let _ = ep.SetMute(!muted, std::ptr::null());
        let vol = (ep
            .GetMasterVolumeLevelScalar()
            .unwrap_or(0.0)
            .clamp(0.0, 1.0)
            * 100.0)
            .round() as u32;
        (vol, !muted)
    };
    super::audio_cache::note_mic_state(Some((vol, next_muted)));
}

struct MtaGuard(bool);

impl MtaGuard {
    /// Enters an MTA apartment for the guard's lifetime. The media worker owns
    /// one long-lived guard for its whole thread; a seek made on that thread
    /// balances its own extra reference count. Completion-handler callbacks run
    /// on COM threads and touch no COM state, so they need no guard.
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

const MAX_PENDING_MEDIA_COMMANDS: usize = 8;

/// Pending work for the single media worker. Commands are bounded (the oldest
/// press is dropped when a burst overflows) and seeks coalesce to the latest
/// target, so a stuck operation can never grow the queue without limit.
#[derive(Default)]
struct MediaQueue {
    commands: std::collections::VecDeque<(u16, MediaCommand)>,
    pending_seek: Option<f64>,
}

impl MediaQueue {
    fn push_command(&mut self, vk: u16, command: MediaCommand) {
        if self.commands.len() >= MAX_PENDING_MEDIA_COMMANDS {
            self.commands.pop_front();
        }
        self.commands.push_back((vk, command));
    }

    fn set_seek(&mut self, target_secs: f64) {
        self.pending_seek = Some(target_secs);
    }

    /// Commands are served before the coalesced seek so a key press is never
    /// delayed behind a scrub.
    fn take_op(&mut self) -> Option<MediaWorkerOp> {
        if let Some((vk, command)) = self.commands.pop_front() {
            Some(MediaWorkerOp::Command { vk, command })
        } else {
            self.pending_seek.take().map(MediaWorkerOp::Seek)
        }
    }
}

struct MediaWorker {
    queue: std::sync::Mutex<MediaQueue>,
    wake: std::sync::Condvar,
}

impl MediaWorker {
    /// Blocks until one operation is available. A poisoned lock means an
    /// earlier operation panicked while holding the queue; the data is still
    /// valid, so the worker recovers it instead of dying.
    fn next_op(&self) -> MediaWorkerOp {
        let mut guard = self
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            if let Some(op) = guard.take_op() {
                return op;
            }
            guard = self
                .wake
                .wait(guard)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

fn media_worker() -> Option<&'static std::sync::Arc<MediaWorker>> {
    use std::sync::{Arc, Condvar, Mutex, OnceLock};
    static WORKER: OnceLock<Option<Arc<MediaWorker>>> = OnceLock::new();
    WORKER
        .get_or_init(|| {
            let worker = Arc::new(MediaWorker {
                queue: Mutex::new(MediaQueue::default()),
                wake: Condvar::new(),
            });
            let bg = Arc::clone(&worker);
            std::thread::Builder::new()
                .name("media-command".to_owned())
                .spawn(move || run_media_worker(&bg))
                .ok()?;
            Some(worker)
        })
        .as_ref()
}

/// Upper bound for one SMTC/WinRT round-trip on the media worker.
const MEDIA_OPERATION_TIMEOUT: Duration = Duration::from_secs(2);

/// How long SMTC is skipped after a timed-out operation: a wedged player must
/// not make every queued press wait out the full timeout.
const SMTC_RETRY_DELAY: Duration = Duration::from_secs(5);

/// Outcome of a bounded wait. `TimedOut` is deliberately distinct from
/// `Canceled`: `Cancel` is only a request, and a provider may ignore it and
/// keep the call running in the background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WaitOutcome {
    Completed,
    Canceled,
    Error,
    TimedOut,
    Abandoned,
}

fn wait_for_completion(completion: &Receiver<AsyncStatus>, timeout: Duration) -> WaitOutcome {
    match completion.recv_timeout(timeout) {
        Ok(AsyncStatus::Completed) => WaitOutcome::Completed,
        Ok(AsyncStatus::Canceled) => WaitOutcome::Canceled,
        Ok(AsyncStatus::Error) => WaitOutcome::Error,
        // The handler never sends `Started`; any other value is a failure.
        Ok(_) => WaitOutcome::Error,
        Err(RecvTimeoutError::Timeout) => WaitOutcome::TimedOut,
        Err(RecvTimeoutError::Disconnected) => WaitOutcome::Abandoned,
    }
}

/// Waits for `operation` at most `timeout` without polling.
///
/// A completion handler signals a channel, so a hung provider costs no
/// periodic wakeups. On timeout the operation is cancelled on a best-effort
/// basis and `Err(TimedOut)` is returned: the call may still be running in
/// the background, and it is never reported as cancelled. The handler captures
/// only the sender (no reference cycle); a late completion sends into a
/// dropped channel and is ignored. `GetResults` is only called once the
/// operation reported completion.
pub(crate) fn wait_async_operation<T: windows::core::RuntimeType + 'static>(
    operation: &IAsyncOperation<T>,
    timeout: Duration,
) -> Result<T, WaitOutcome> {
    if operation.Status().map_err(|_| WaitOutcome::Error)? != AsyncStatus::Started {
        return operation.GetResults().map_err(|_| WaitOutcome::Error);
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let handler = AsyncOperationCompletedHandler::new(move |_operation, status| {
        let _ = tx.send(status);
        Ok(())
    });
    operation
        .SetCompleted(&handler)
        .map_err(|_| WaitOutcome::Error)?;
    match wait_for_completion(&rx, timeout) {
        WaitOutcome::Completed => operation.GetResults().map_err(|_| WaitOutcome::Error),
        WaitOutcome::TimedOut => {
            // Best effort only: Cancel does not guarantee the provider stops.
            let _ = operation.Cancel();
            Err(WaitOutcome::TimedOut)
        }
        outcome => Err(outcome),
    }
}

fn wait_media_operation<T: windows::core::RuntimeType + 'static>(
    operation: &IAsyncOperation<T>,
) -> Result<T, WaitOutcome> {
    wait_async_operation(operation, MEDIA_OPERATION_TIMEOUT)
}

/// Runs one media key through SMTC. `Err(TimedOut)` means the bounded wait
/// expired and the underlying call may still be running.
fn smtc_media_command(command: MediaCommand) -> Result<(), WaitOutcome> {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager;
    let operation = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
        .map_err(|_| WaitOutcome::Error)?;
    let manager = wait_media_operation(&operation)?;
    let session = select_smtc_session(&manager).ok_or(WaitOutcome::Error)?;
    let operation = match command {
        MediaCommand::TogglePlayback => session.TryTogglePlayPauseAsync(),
        MediaCommand::Previous => session.TrySkipPreviousAsync(),
        MediaCommand::Next => session.TrySkipNextAsync(),
    }
    .map_err(|_| WaitOutcome::Error)?;
    wait_media_operation(&operation).map(|_| ())
}

/// Runs until the process exits: the worker is process-lifetime and is never
/// joined, so a wedged provider can never block shutdown (the OS tears the
/// thread down). If a shutdown path is ever added, join it with
/// `opentaskbar_core::threads::join_with_deadline` to keep that bounded too.
fn run_media_worker(worker: &MediaWorker) -> ! {
    let _mta = MtaGuard::enter();
    let mut smtc_retry_at = Instant::now();
    loop {
        match worker.next_op() {
            MediaWorkerOp::Command { vk, command } => {
                if Instant::now() < smtc_retry_at {
                    send_media_key_input(vk);
                    continue;
                }
                // A panicking WinRT call must not take the only worker down.
                match catch_unwind(AssertUnwindSafe(|| dispatch_media_command(vk, command))) {
                    Ok(true) => smtc_retry_at = Instant::now() + SMTC_RETRY_DELAY,
                    Ok(false) => {}
                    Err(_) => {
                        opentaskbar_core::log::warn("Media command worker recovered from a panic.");
                    }
                }
            }
            MediaWorkerOp::Seek(target_secs) => {
                // Seek failures are already silent to the caller; a panic must
                // not kill the worker either.
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    let _ = media_seek_secs(target_secs);
                }));
            }
        }
    }
}

/// Dispatches one media key, falling back to the classic global key. Returns
/// `true` when the SMTC attempt timed out, so the worker can back off instead
/// of paying the timeout again for every queued press.
fn dispatch_media_command(vk: u16, command: MediaCommand) -> bool {
    // SMTC is the precise path, but players without a registered session still
    // need the classic global media key.
    let outcome = smtc_media_command(command);
    if outcome.is_err() {
        send_media_key_input(vk);
    }
    matches!(outcome, Err(WaitOutcome::TimedOut))
}

pub fn send_media_vk(vk: u16) {
    let command = match vk {
        VK_MEDIA_PLAY_PAUSE => MediaCommand::TogglePlayback,
        VK_MEDIA_PREV_TRACK => MediaCommand::Previous,
        VK_MEDIA_NEXT_TRACK => MediaCommand::Next,
        _ => return,
    };
    if let Some(worker) = media_worker() {
        worker
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push_command(vk, command);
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
    let Ok(operation) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() else {
        return false;
    };
    let Ok(manager) = wait_media_operation(&operation) else {
        return false;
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
    let Ok(operation) = session.TryChangePlaybackPositionAsync(ticks) else {
        return false;
    };
    matches!(wait_media_operation(&operation), Ok(true))
}

/// Dispatches [`media_seek_secs`] onto the shared MTA media worker so the UI
/// thread never blocks on WinRT round-trips and rapid scrubs coalesce without
/// spawning a thread per sample.
pub fn request_media_seek(target_secs: f64) -> bool {
    let Some(worker) = media_worker() else {
        opentaskbar_core::log::warn("Media seek worker failed to start.");
        return false;
    };
    worker
        .queue
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .set_seek(target_secs);
    worker.wake.notify_one();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex, PoisonError};

    #[test]
    fn media_command_queue_is_bounded_and_drops_the_oldest() {
        let mut queue = MediaQueue::default();
        for vk in 0..(MAX_PENDING_MEDIA_COMMANDS as u16 + 3) {
            queue.push_command(vk, MediaCommand::Next);
        }
        for expected in 3..(MAX_PENDING_MEDIA_COMMANDS as u16 + 3) {
            assert!(matches!(
                queue.take_op(),
                Some(MediaWorkerOp::Command { vk, command: MediaCommand::Next }) if vk == expected
            ));
        }
        assert!(queue.take_op().is_none());
    }

    #[test]
    fn a_seek_request_coalesces_to_the_latest_target() {
        let mut queue = MediaQueue::default();
        queue.set_seek(10.0);
        queue.set_seek(25.5);
        assert!(matches!(queue.take_op(), Some(MediaWorkerOp::Seek(secs)) if secs == 25.5));
        assert!(queue.take_op().is_none());
    }

    #[test]
    fn queued_commands_are_served_before_a_pending_seek() {
        let mut queue = MediaQueue::default();
        queue.set_seek(5.0);
        queue.push_command(1, MediaCommand::Previous);
        assert!(matches!(
            queue.take_op(),
            Some(MediaWorkerOp::Command { .. })
        ));
        assert!(matches!(queue.take_op(), Some(MediaWorkerOp::Seek(5.0))));
    }

    #[test]
    fn a_wait_reports_every_completion_state() {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(AsyncStatus::Completed).unwrap();
        assert_eq!(
            wait_for_completion(&rx, Duration::from_millis(50)),
            WaitOutcome::Completed
        );

        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(AsyncStatus::Canceled).unwrap();
        assert_eq!(
            wait_for_completion(&rx, Duration::from_millis(50)),
            WaitOutcome::Canceled
        );

        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(AsyncStatus::Error).unwrap();
        assert_eq!(
            wait_for_completion(&rx, Duration::from_millis(50)),
            WaitOutcome::Error
        );
    }

    #[test]
    fn a_silent_operation_times_out_instead_of_blocking() {
        let (_tx, rx) = std::sync::mpsc::channel();
        assert_eq!(
            wait_for_completion(&rx, Duration::from_millis(20)),
            WaitOutcome::TimedOut
        );
    }

    #[test]
    fn a_dropped_completion_handler_is_reported_as_abandoned() {
        let (tx, rx) = std::sync::mpsc::channel::<AsyncStatus>();
        drop(tx);
        assert_eq!(
            wait_for_completion(&rx, Duration::from_millis(50)),
            WaitOutcome::Abandoned
        );
    }

    #[test]
    fn a_poisoned_queue_lock_still_serves_the_worker() {
        let queue = Arc::new(Mutex::new(MediaQueue::default()));
        let poisoned = Arc::clone(&queue);
        let _ = std::thread::spawn(move || {
            let _guard = poisoned.lock().unwrap();
            panic!("simulated panic while holding the media queue");
        })
        .join();
        assert!(queue.lock().is_err(), "the panic poisoned the lock");
        let op = {
            let mut guard = queue.lock().unwrap_or_else(PoisonError::into_inner);
            guard.push_command(7, MediaCommand::TogglePlayback);
            guard.take_op()
        };
        assert!(matches!(op, Some(MediaWorkerOp::Command { vk: 7, .. })));
    }
}
