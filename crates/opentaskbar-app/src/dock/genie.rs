//! Draws a disposable snapshot around the existing Win32 window action.

mod gpu;

use super::alt_tab_3d::trace;
use super::{DockEdge, DockSettings, DockState, effective_edge, layout};
use crate::platform::win32;
use gpu::{Capture, Gpu, Overlay, Snapshot};
use opentaskbar_shell::tracker;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    mpsc::{Receiver, TryRecvError, channel},
};
use std::time::{Duration, Instant};
use windows::Graphics::Capture::GraphicsCaptureSession;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
    DXGI_ERROR_DRIVER_INTERNAL_ERROR,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, MonitorFromWindow,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::{
    Foundation::RECT as RawRect,
    Graphics::Dwm::{
        DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_TRANSITIONS_FORCEDISABLED,
        DwmGetWindowAttribute, DwmSetWindowAttribute,
    },
    UI::WindowsAndMessaging::{
        GA_ROOTOWNER, GetAncestor, GetClassNameW, GetForegroundWindow, GetWindowDisplayAffinity,
        GetWindowPlacement, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
        SW_MINIMIZE, SW_RESTORE, SW_SHOWMAXIMIZED, ShowWindow, ShowWindowAsync, WDA_NONE,
        WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
    },
};

/// Budget for cold/warm snapshot capture before falling back to a plain minimize.
/// Warm captures finish in 15–40 ms; 450 ms accommodates cold WinRT WGC startup
/// and automatic fallback from window capture to monitor crop.
const PREPARE_LIMIT: Duration = Duration::from_millis(450);
/// Budget for capturing a single offscreen DWM thumbnail frame when restoring an
/// externally-minimized window that has no entry in `SHARED_CACHE`.
const RESTORE_CAPTURE_LIMIT: Duration = Duration::from_millis(380);
/// If `CreateForWindow` succeeds but yields no frame within this budget, fall
/// back to monitor-crop capture for the remainder of `PREPARE_LIMIT`.
const WINDOW_CAPTURE_FALLBACK: Duration = Duration::from_millis(140);
/// Grace window for cross-process `ShowWindow(SW_MINIMIZE)` to flip `IsIconic`.
const MINIMIZE_SETTLE: Duration = Duration::from_millis(180);
/// Grace window for a `WM_CLOSE`d window to actually destroy itself before a
/// close genie is treated as refused (save prompts and slow shutdowns land
/// here; the overlay only animates once the window is really gone).
const CLOSE_SETTLE_LIMIT: Duration = Duration::from_millis(700);
/// Safety upper bound for the post-restore VSync handoff so a window that
/// refuses to un-minimize can never strand the overlay or DWM suppression.
const RESTORE_HANDOFF_LIMIT: Duration = Duration::from_millis(120);
/// Minimum wall-clock hold after `!IsIconic` so high-refresh displays (144–360 Hz)
/// still give Chromium/VS Code/UWP time to composite underneath the overlay.
const RESTORE_HANDOFF_MIN_HOLD: Duration = Duration::from_millis(25);
/// Minimum number of VSync ticks to wait after `!IsIconic` so DWM composites the
/// restored window underneath the unwarped overlay before teardown.
const RESTORE_HANDOFF_VSYNC_FRAMES: u8 = 1;
const TRAVEL: Duration = Duration::from_millis(360);
/// How long a minimized window's snapshot can be reused for the restore genie.
const SNAPSHOT_LIFETIME: Duration = Duration::from_mins(5);
/// Keep snapshots for several windows so minimizing/restoring multiple apps in
/// a row does not evict the one the user restores next.
const SNAPSHOT_CACHE_MAX: usize = 8;
/// Process-wide soft VRAM cap across all monitors (~128 MB) so multi-monitor 4K
/// setups do not accumulate hundreds of megabytes of cached textures.
const SNAPSHOT_VRAM_BUDGET_BYTES: usize = 128 * 1024 * 1024;
/// Cap concurrent capture threads so a cancelled worker finishing `pool.Close()`
/// never blocks the next click, while still bounding worker count under rapid clicks.
const CAPTURE_WORKERS_MAX: usize = 2;
/// Hard cap on capture threads that are still alive, including workers whose
/// stale claim was reclaimed while a WinRT call never returned. A reclaimed
/// claim must not let detached stuck workers accumulate without limit: each one
/// keeps a thread, an MTA COM apartment and capture objects alive.
const CAPTURE_WORKERS_LIVE_MAX: usize = CAPTURE_WORKERS_MAX * 2;
/// Reclaim a capture slot if a WinRT WGC call wedges longer than this so stuck
/// workers can never disable Genie until restart.
const CAPTURE_STALE_LIMIT: Duration = Duration::from_secs(3);
/// Backoff before retrying a failed GPU renderer init.
const RENDERER_RETRY_BACKOFF: Duration = Duration::from_secs(3);
/// Longer budget before treating an in-progress cold GPU/shader init as stuck,
/// so a busy boot never clobbers a still-compiling `genie-renderer` thread.
const RENDERER_PREPARING_TIMEOUT: Duration = Duration::from_secs(12);
/// Deduplicate multi-monitor `resume_from_suspension` bursts calling `reset_renderer`.
const RENDERER_RESET_DEBOUNCE: Duration = Duration::from_millis(500);
/// How long the pooled Genie overlay (a full-window 3-buffer swap chain plus its
/// composition device and HWND) may sit idle before it is released. Long enough
/// to reuse it across a burst of window actions, short enough to give the GPU
/// memory back on an idle session; the next action just allocates a new one.
const OVERLAY_IDLE_LIMIT: Duration = Duration::from_secs(30);

// One process-wide generation for activation visuals, including queued cross-monitor work.
static ACTIVATION_GENERATION: AtomicUsize = AtomicUsize::new(0);

fn supersede_activation() -> usize {
    ACTIVATION_GENERATION
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1)
}

static CAPTURE_SLOTS: Mutex<CaptureSlots> = Mutex::new(CaptureSlots::new());
static RENDERER: Mutex<Renderer> = Mutex::new(Renderer::Disabled);
/// Last renderer preparation attempt, used to retry a failed or stuck init.
static RENDERER_LAST_ATTEMPT: Mutex<Option<Instant>> = Mutex::new(None);
/// Last explicit renderer reset timestamp, used to coalesce multi-monitor wakes.
static RENDERER_LAST_RESET: Mutex<Option<Instant>> = Mutex::new(None);
/// Shared process-wide snapshot cache so multi-monitor docks share snapshots
/// and device loss invalidates every monitor cleanly from one place.
static SHARED_CACHE: Mutex<Vec<CachedImage>> = Mutex::new(Vec::new());
/// Fast lock-free flag reflecting whether Genie is currently wanted globally.
static GENIE_GLOBALLY_ENABLED: AtomicBool = AtomicBool::new(false);
/// Present back-pressure (`DXGI_ERROR_WAS_STILL_DRAWING`) seen by the
/// minimize/close paths, which cannot retry without spinning because their
/// progress is wall-clock driven. Counted for diagnostics only.
static PRESENT_BACKPRESSURE: AtomicU32 = AtomicU32::new(0);

/// DPI-scaled margin around the funnel mouth so 200%-250% displays preserve
/// the same visual funnel width relative to dock icons.
pub(super) fn mouth_margin(dpi: f32) -> i32 {
    (20.0 * dpi.max(0.5)).ceil() as i32
}

/// Fast check for auxiliary windows (preview popup, WinEvent hooks) before
/// posting Genie actions to the dock UI thread.
pub(crate) fn is_genie_globally_enabled() -> bool {
    GENIE_GLOBALLY_ENABLED.load(Ordering::Relaxed)
}

fn is_device_lost_error(error: &windows::core::Error) -> bool {
    matches!(
        error.code(),
        DXGI_ERROR_DEVICE_REMOVED
            | DXGI_ERROR_DEVICE_RESET
            | DXGI_ERROR_DEVICE_HUNG
            | DXGI_ERROR_DRIVER_INTERNAL_ERROR
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GenieAction {
    Minimize,
    Restore,
    Switch,
}

#[derive(Clone, Copy)]
enum VisualIntent {
    Minimize { require_foreground: bool },
    Restore(PendingRestore),
}

impl GenieAction {
    fn toggle(minimized: bool, foreground: bool) -> Self {
        if minimized {
            Self::Restore
        } else if foreground {
            Self::Minimize
        } else {
            Self::Switch
        }
    }
}

fn verified_restore(hwnd: usize, dock: usize, foreground: usize) -> bool {
    hwnd != 0 && hwnd != dock && hwnd == foreground
}

fn foreground_hwnd() -> usize {
    // SAFETY: GetForegroundWindow takes no input pointers.
    unsafe { GetForegroundWindow() as usize }
}

/// Foreground application window captured before a Show Desktop operation,
/// excluding OpenTaskbar's own surfaces (dock, island, flyouts). Restored last
/// so focus returns where the user left it.
fn foreground_window_identity() -> Option<(usize, u32)> {
    let hwnd = foreground_hwnd();
    if hwnd == 0 {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: Win32 validates the handle and writes into a local PID.
    unsafe { GetWindowThreadProcessId(hwnd as _, &raw mut pid) };
    (pid != 0 && pid != std::process::id()).then_some((hwnd, pid))
}

fn is_own_process_window(hwnd: usize) -> bool {
    if hwnd == 0 {
        return false;
    }
    let mut pid = 0u32;
    // SAFETY: Win32 validates the handle and writes into a local PID.
    let thread = unsafe { GetWindowThreadProcessId(hwnd as _, &raw mut pid) };
    thread != 0 && pid == std::process::id()
}

fn root_owner_hwnd(hwnd: usize) -> usize {
    if hwnd == 0 {
        return 0;
    }
    // SAFETY: Win32 validates the handle and returns a window handle or null.
    unsafe { GetAncestor(hwnd as _, GA_ROOTOWNER) as usize }
}

fn foreground_for_target(hwnd: usize) -> usize {
    let foreground = foreground_hwnd();
    if foreground != 0 && root_owner_hwnd(foreground) == hwnd {
        hwnd
    } else {
        foreground
    }
}

enum Renderer {
    Disabled,
    Preparing(Receiver<windows::core::Result<Arc<Gpu>>>),
    Ready(Arc<Gpu>),
    Unavailable,
}

fn genie_wanted_with_os(
    settings: &opentaskbar_core::settings::DockSettings,
    os_animations_enabled: bool,
) -> bool {
    settings.genie_effect
        && settings.animations_enabled
        && !settings.focus_mode
        && os_animations_enabled
}

/// Whether the settings and OS reduced-motion preference ask for Genie at all.
pub(super) fn genie_wanted(settings: &opentaskbar_core::settings::DockSettings) -> bool {
    genie_wanted_with_os(settings, super::win32::client_area_animations_enabled())
}

/// Drops every entry whose expiry passed, and returns the spare capacity once the
/// cache is empty.
pub(super) fn evict_expired<T>(cache: &mut Vec<T>, now: Instant, expires: impl Fn(&T) -> Instant) {
    cache.retain(|entry| expires(entry) > now);
    if cache.is_empty() {
        cache.shrink_to_fit();
    }
}

pub(super) fn clear_shared_cache() {
    let mut cache = SHARED_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.clear();
    cache.shrink_to_fit();
}

fn shared_cache_forget_hwnd(hwnd: usize) {
    let mut cache = SHARED_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.retain(|cached| cached.window.hwnd != hwnd);
    if cache.is_empty() {
        cache.shrink_to_fit();
    }
}

fn shared_cache_forget_window(window: Window) {
    let mut cache = SHARED_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.retain(|cached| cached.window != window);
    if cache.is_empty() {
        cache.shrink_to_fit();
    }
}

fn shared_cache_evict_expired(now: Instant) {
    let mut cache = SHARED_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    evict_expired(&mut cache, now, |cached| cached.expires);
}

fn shared_cache_insert(window: Window, monitor: RECT, image: Image, expires: Instant) {
    let mut cache = SHARED_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.retain(|cached| cached.window != window);
    let incoming_bytes = image.snapshot.vram_bytes;
    // The eviction loop only runs while the cache is non-empty, so a single
    // entry larger than the whole budget used to be admitted after evicting
    // everything else and then exceed the cap by itself. Skip caching it; the
    // next restore falls back to a fresh capture instead.
    if incoming_bytes > SNAPSHOT_VRAM_BUDGET_BYTES {
        return;
    }
    let total_bytes = |entries: &[CachedImage]| -> usize {
        entries.iter().fold(0usize, |acc, item| {
            acc.saturating_add(item.image.snapshot.vram_bytes)
        })
    };
    while !cache.is_empty()
        && (cache.len() >= SNAPSHOT_CACHE_MAX
            || total_bytes(&cache).saturating_add(incoming_bytes) > SNAPSHOT_VRAM_BUDGET_BYTES)
    {
        cache.remove(0);
    }
    cache.push(CachedImage {
        window,
        monitor,
        image,
        expires,
    });
}

/// Clones a live cached snapshot (refreshing its LRU recency and TTL) rather
/// than deleting it, so an interrupted restore or rapid back-to-back click
/// never loses the window's snapshot.
fn shared_cache_get(window: Window, monitor: RECT, now: Instant) -> Option<Image> {
    let mut cache = SHARED_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    evict_expired(&mut cache, now, |cached| cached.expires);
    let index = cache.iter().position(|cached| {
        cached.window == window && cached.monitor == monitor && cached.expires > now
    })?;
    let mut entry = cache.remove(index);
    entry.expires = now + SNAPSHOT_LIFETIME;
    let image = entry.image.clone();
    cache.push(entry);
    drop(cache);
    Some(image)
}

pub(super) fn update_renderer(settings: &opentaskbar_core::settings::DockSettings) {
    let wanted = genie_wanted(settings);
    GENIE_GLOBALLY_ENABLED.store(wanted, Ordering::Relaxed);
    let mut renderer = RENDERER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !wanted {
        *renderer = Renderer::Disabled;
        return;
    }
    let now = Instant::now();
    // Poll a prepared result first: a completed init must not be mistaken for a
    // stalled one and restarted. Only an empty channel older than the backoff is
    // treated as stuck.
    if let Renderer::Preparing(receive) = &*renderer {
        match receive.try_recv() {
            Ok(Ok(gpu)) => *renderer = Renderer::Ready(gpu),
            Ok(Err(error)) => {
                log_error("preparing GPU", &error);
                *renderer = Renderer::Unavailable;
            }
            Err(TryRecvError::Disconnected) => *renderer = Renderer::Unavailable,
            Err(TryRecvError::Empty) => {}
        }
    }
    let elapsed = {
        let guard = RENDERER_LAST_ATTEMPT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (*guard).map(|attempt| now.duration_since(attempt))
    };
    match &*renderer {
        Renderer::Ready(_) => return,
        Renderer::Preparing(_)
            if elapsed.is_some_and(|duration| duration < RENDERER_PREPARING_TIMEOUT) =>
        {
            return;
        }
        Renderer::Unavailable
            if elapsed.is_some_and(|duration| duration < RENDERER_RETRY_BACKOFF) =>
        {
            return;
        }
        // Disabled, a stuck preparation, or a failed init past the backoff:
        // (re)start below.
        _ => {}
    }
    let (send, receive) = channel();
    *renderer = match std::thread::Builder::new()
        .name("genie-renderer".into())
        .spawn(move || {
            // SAFETY: this worker thread owns its COM apartment and balances init.
            let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() };
            let initialized = com.is_ok();
            // Pre-warm WinRT WGC activation factories alongside D3D11/shader
            // compilation so the very first click never stalls on cold DLL load.
            Gpu::warm_capture();
            let result = Gpu::new().map(Arc::new);
            drop(send.send(result));
            if initialized {
                // SAFETY: balances CoInitializeEx on this same worker thread.
                unsafe { CoUninitialize() };
            }
        }) {
        Ok(_) => Renderer::Preparing(receive),
        Err(error) => {
            opentaskbar_core::log::warn(format!("Genie: starting renderer preparation: {error}"));
            Renderer::Unavailable
        }
    };
    if let Ok(mut slot) = RENDERER_LAST_ATTEMPT.lock() {
        *slot = Some(now);
    }
}

/// Rebuilds the device after a display loss. Deduplicated across multi-monitor
/// `resume_from_suspension` bursts so waking N monitors only spawns one
/// `genie-renderer` thread.
pub(super) fn reset_renderer(settings: &opentaskbar_core::settings::DockSettings) {
    let now = Instant::now();
    {
        let mut last_reset = RENDERER_LAST_RESET
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if last_reset.is_some_and(|prev| now.duration_since(prev) < RENDERER_RESET_DEBOUNCE) {
            let guard = RENDERER
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if matches!(*guard, Renderer::Preparing(_) | Renderer::Ready(_)) {
                return;
            }
        }
        *last_reset = Some(now);
    }
    clear_shared_cache();
    *RENDERER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Renderer::Disabled;
    if let Ok(mut slot) = RENDERER_LAST_ATTEMPT.lock() {
        *slot = None;
    }
    update_renderer(settings);
}

enum RendererState {
    Ready(Arc<Gpu>),
    Preparing,
    Unavailable,
}

fn renderer_state() -> RendererState {
    let mut renderer = RENDERER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Renderer::Preparing(receive) = &*renderer {
        *renderer = match receive.try_recv() {
            Ok(Ok(gpu)) => Renderer::Ready(gpu),
            Ok(Err(error)) => {
                log_error("preparing GPU", &error);
                Renderer::Unavailable
            }
            Err(TryRecvError::Empty) => return RendererState::Preparing,
            Err(TryRecvError::Disconnected) => Renderer::Unavailable,
        };
    }
    match &*renderer {
        Renderer::Ready(gpu) => RendererState::Ready(Arc::clone(gpu)),
        Renderer::Preparing(_) => RendererState::Preparing,
        Renderer::Disabled | Renderer::Unavailable => RendererState::Unavailable,
    }
}

fn renderer() -> Option<Arc<Gpu>> {
    match renderer_state() {
        RendererState::Ready(gpu) => Some(gpu),
        RendererState::Preparing | RendererState::Unavailable => None,
    }
}

/// Reusable overlay held per dock UI thread to avoid allocating and tearing
/// down a 3-buffer swap chain, `IDCompositionDevice`, and `HWND` on every click.
/// Released again after `OVERLAY_IDLE_LIMIT` without a transition so an idle
/// session does not keep the full-window surface resident.
pub(super) struct PooledOverlay {
    gpu: Arc<Gpu>,
    overlay: Overlay,
    /// When the overlay was last returned to the pool.
    idle_since: Instant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Window {
    hwnd: usize,
    pid: u32,
}

/// A dock restore still owns the native request until the last frame. A click
/// on another monitor can supersede it even if our dock receives no messages.
#[derive(Clone, Copy)]
struct PendingRestore {
    generation: usize,
    foreground: usize,
    dock_hwnd: usize,
    ignored_foreground: usize,
}

impl PendingRestore {
    fn new(
        window: Window,
        dock_hwnd: usize,
        last_foreground: usize,
        ignored_foreground: usize,
    ) -> Self {
        let foreground = foreground_for_target(window.hwnd);
        Self {
            generation: supersede_activation(),
            foreground: if foreground == 0 || is_own_process_window(foreground) {
                restore_foreground_baseline(
                    window.hwnd,
                    last_foreground,
                    ignored_foreground,
                    |hwnd| {
                        // SAFETY: Win32 validates the borrowed HWND.
                        (unsafe { IsWindow(hwnd as _) != 0 && IsIconic(hwnd as _) == 0 })
                            && !is_own_process_window(hwnd)
                            && root_owner_hwnd(hwnd) != window.hwnd
                    },
                )
            } else {
                foreground
            },
            dock_hwnd,
            ignored_foreground,
        }
    }

    fn still_pending(
        &mut self,
        generation: usize,
        target: usize,
        minimized: bool,
        foreground: usize,
        own_foreground: bool,
    ) -> bool {
        self.generation == generation
            && minimized
            && !restore_interrupted_by_foreground(
                &mut self.foreground,
                foreground,
                own_foreground,
                self.dock_hwnd,
                target,
                self.ignored_foreground,
            )
    }

    fn current(&mut self, window: Window) -> bool {
        let foreground = foreground_for_target(window.hwnd);
        window.live()
            && self.still_pending(
                ACTIVATION_GENERATION.load(Ordering::Acquire),
                window.hwnd,
                window.minimized(),
                foreground,
                is_own_process_window(foreground),
            )
    }

    fn submit(mut self, window: Window) -> bool {
        // Drawing the final frame may block. Check again immediately before
        // handing off, including on the native fallback path.
        self.current(window)
            && matches!(
                tracker::activate_window_verified(window.hwnd, window.pid),
                tracker::Activation::Requested | tracker::Activation::Foreground
            )
    }

    /// Cached and newly captured images must follow the same order. If any
    /// step fails, the caller restores natively with suppression already gone.
    fn begin(
        mut self,
        window: Window,
        image: Image,
        geometry: Geometry,
        dock_anchor: usize,
        pool: &mut Option<PooledOverlay>,
    ) -> windows::core::Result<Option<Stage>> {
        if !self.current(window) {
            return Ok(None);
        }
        let suppression = TransitionSuppression::disable(window);
        if !suppression.safe() {
            genie_abort_log("restore", "suppression-unsafe", window);
            return Ok(None);
        }
        let overlay = acquire_overlay(pool, &image.gpu, geometry.surface())?;
        if !overlay.draw_first(
            &image.gpu,
            &image.snapshot,
            geometry.rect,
            geometry.point,
            geometry.edge,
            1.0,
            geometry.dpi,
        )? {
            genie_abort_log("restore", "first-frame-not-presented", window);
            return Ok(None);
        }
        if !self.current(window) {
            return Ok(None);
        }
        overlay.show_below(dock_anchor);
        Ok(Some(Stage::Restoring {
            request: self,
            image,
            overlay,
            _suppression: suppression,
            geometry,
            start: Instant::now(),
        }))
    }
}

/// A native request has already been issued. A delayed visual must never
/// reactivate the window or run after another foreground choice.
#[derive(Clone, Copy)]
pub(super) struct ActivationVisual {
    generation: usize,
    window: Window,
    was_minimized: bool,
    previous: usize,
    requested: Instant,
    /// Alt+Tab gesture that caused this visual (0 for ordinary Dock clicks).
    trace: usize,
}

impl ActivationVisual {
    pub(super) fn submit(hwnd: usize, pid: u32) -> (Self, super::tracker::Activation) {
        Self::request(hwnd, pid, 0, false)
    }

    /// Alt+Tab commits share the verified activation path with pointer actions.
    pub(super) fn submit_switcher(
        hwnd: usize,
        pid: u32,
        trace_id: usize,
    ) -> (Self, super::tracker::Activation) {
        Self::request(hwnd, pid, trace_id, true)
    }

    fn request(
        hwnd: usize,
        pid: u32,
        trace_id: usize,
        switcher: bool,
    ) -> (Self, super::tracker::Activation) {
        let window = Window { hwnd, pid };
        let visual = Self {
            generation: supersede_activation(),
            window,
            was_minimized: window.minimized(),
            previous: foreground_for_target(hwnd),
            requested: Instant::now(),
            trace: trace_id,
        };
        if trace_id != 0 || trace::relevant() {
            let mut fields = trace::foreground_fields();
            fields.push(("target", trace::hex(hwnd)));
            fields.push(("target_pid", pid.to_string()));
            fields.push((
                "identity",
                super::tracker::window_identity_matches(hwnd, pid).to_string(),
            ));
            fields.push(("live", window.live().to_string()));
            fields.push(("min_before", visual.was_minimized.to_string()));
            fields.push(("previous", trace::hex(visual.previous)));
            fields.push(("switcher", switcher.to_string()));
            trace::event(trace_id, "activation-submit", &fields);
        }
        let result = super::tracker::activate_window_verified(hwnd, pid);
        if trace_id != 0 || trace::relevant() {
            let mut fields = trace::foreground_fields();
            fields.extend(trace::window_fields(hwnd));
            fields.push(("target", trace::hex(hwnd)));
            fields.push(("result", trace::activation_name(result).to_owned()));
            fields.push(("min_after", window.minimized().to_string()));
            trace::event(trace_id, "activation-return", &fields);
        }
        (visual, result)
    }

    pub(super) fn foreground_status(self) -> super::tracker::Activation {
        use super::tracker::Activation;
        if self.generation != ACTIVATION_GENERATION.load(Ordering::Acquire)
            || self.requested.elapsed() >= RESTORE_CAPTURE_LIMIT
            || !self.window.live()
        {
            return Activation::Stale;
        }
        let current = foreground_for_target(self.window.hwnd);
        if current == self.window.hwnd {
            Activation::Foreground
        } else if current == 0 || current == self.previous || is_own_process_window(current) {
            Activation::Requested
        } else {
            Activation::Stale
        }
    }

    pub(super) fn hwnd(self) -> usize {
        self.window.hwnd
    }

    pub(super) fn trace(self) -> usize {
        self.trace
    }
}

/// Scope of one Show Desktop operation. The dock controls and the `Win+D`
/// shortcut share the engine but not the scope: the shortcut is always
/// monitor-local and only ever touches the current virtual desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShowDesktopScope {
    pub(crate) all_monitors: bool,
    pub(crate) current_desktop_only: bool,
}

impl ShowDesktopScope {
    /// Dock button / edge strip / context menu: the existing settings decide.
    pub(crate) fn for_dock(settings: &DockSettings) -> Self {
        Self {
            all_monitors: settings.show_desktop_all_monitors,
            current_desktop_only: settings.current_desktop_only,
        }
    }

    /// `Win+D`: exactly one monitor, never across virtual desktops.
    pub(crate) const fn shortcut() -> Self {
        Self {
            all_monitors: false,
            current_desktop_only: true,
        }
    }
}

/// One queued Show Desktop request waiting for a fresh worker snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShowDesktopRequest {
    pub(crate) monitor: usize,
    pub(crate) scope: ShowDesktopScope,
}

/// Identity of one window hidden by Show Desktop. The PID alone cannot rule
/// out a recycled HWND inside a still-running process, so the window class is
/// revalidated before a record is ever restored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HiddenWindow {
    pub(crate) hwnd: usize,
    pub(crate) pid: u32,
    class: u64,
}

impl HiddenWindow {
    pub(crate) fn capture(hwnd: usize, pid: u32) -> Self {
        Self {
            hwnd,
            pid,
            class: window_class_digest(hwnd),
        }
    }

    pub(crate) fn matches(self, hwnd: usize, pid: u32) -> bool {
        self.hwnd == hwnd && self.pid == pid
    }

    /// The HWND still belongs to the recorded process and window class.
    pub(crate) fn live(self) -> bool {
        let mut pid = 0u32;
        // SAFETY: the OS validates the handle and writes into a local PID.
        let thread = unsafe { GetWindowThreadProcessId(self.hwnd as _, &raw mut pid) };
        thread != 0
            && pid == self.pid
            && unsafe { IsWindow(self.hwnd as _) != 0 }
            && window_class_digest(self.hwnd) == self.class
    }

    pub(crate) fn minimized(self) -> bool {
        // SAFETY: Win32 accepts invalid handles and reports a false result.
        unsafe { IsIconic(self.hwnd as _) != 0 }
    }
}

/// Keep refused or still-pending windows available for a later Show Desktop
/// restore. Handles that have disappeared or been restored leave the set.
fn settle_hidden_window(hidden: &mut Vec<HiddenWindow>, current: HiddenWindow, still_hidden: bool) {
    if !still_hidden {
        hidden.retain(|entry| !entry.matches(current.hwnd, current.pid));
    } else if !hidden
        .iter()
        .any(|entry| entry.matches(current.hwnd, current.pid))
    {
        hidden.push(current);
    }
}

/// Class-name digest used only for in-process identity comparisons.
fn window_class_digest(hwnd: usize) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut buffer = [0u16; 64];
    // SAFETY: bounded UTF-16 buffer written by the OS for the given handle.
    let length = unsafe { GetClassNameW(hwnd as _, buffer.as_mut_ptr(), buffer.len() as i32) };
    let class = &buffer[..usize::try_from(length).unwrap_or(0).min(buffer.len())];
    let mut hasher = std::hash::DefaultHasher::new();
    class.hash(&mut hasher);
    hasher.finish()
}

/// Show Desktop restore ownership that survives a dock window rebuild. The
/// state is process-local: a normal application exit intentionally does not
/// persist a stale restore list to disk.
#[derive(Clone, Debug)]
pub(crate) struct ShowDesktopRestoreState {
    pub(crate) monitor_key: String,
    pub(crate) all_monitors: bool,
    pub(crate) windows: Vec<HiddenWindow>,
    /// Window that was foreground before the operation; restored last so it
    /// takes the foreground back.
    pub(crate) foreground: Option<(usize, u32)>,
}

static SHOW_DESKTOP_RESTORE_STATES: Mutex<Vec<ShowDesktopRestoreState>> = Mutex::new(Vec::new());
/// Dock states that may still be live while the UI thread unwinds from a
/// panic. Their raw addresses are registered only after the state is owned by
/// a stable `Box`; normal Drop removes them before the allocation is released.
static LIVE_SHOW_DESKTOP_STATES: Mutex<Vec<usize>> = Mutex::new(Vec::new());

pub(crate) fn register_live_show_desktop_state(state: *mut DockState) {
    let address = state as usize;
    let mut live = LIVE_SHOW_DESKTOP_STATES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !live.contains(&address) {
        live.push(address);
    }
}

pub(crate) fn unregister_live_show_desktop_state(state: &DockState) {
    let address = std::ptr::from_ref(state) as usize;
    let mut live = LIVE_SHOW_DESKTOP_STATES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    live.retain(|entry| *entry != address);
}

pub(crate) fn preserve_show_desktop_restore_state(
    monitor_key: &str,
    all_monitors: bool,
    windows: &[HiddenWindow],
    foreground: Option<(usize, u32)>,
) {
    if windows.is_empty() {
        return;
    }
    let mut states = SHOW_DESKTOP_RESTORE_STATES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(existing) = states
        .iter_mut()
        .find(|state| state.monitor_key == monitor_key && state.all_monitors == all_monitors)
    {
        existing.windows = windows.to_vec();
        existing.foreground = foreground;
    } else {
        states.push(ShowDesktopRestoreState {
            monitor_key: monitor_key.to_owned(),
            all_monitors,
            windows: windows.to_vec(),
            foreground,
        });
    }
}

pub(crate) fn clear_show_desktop_restore_state(monitor_key: &str, all_monitors: bool) {
    let mut states = SHOW_DESKTOP_RESTORE_STATES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    states.retain(|state| state.monitor_key != monitor_key || state.all_monitors != all_monitors);
}

pub(crate) fn take_show_desktop_restore_state(
    monitor_key: &str,
    all_monitors: bool,
    is_main: bool,
    allow_all_monitor_fallback: bool,
) -> Option<ShowDesktopRestoreState> {
    let mut states = SHOW_DESKTOP_RESTORE_STATES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let index = show_desktop_state_index(
        &states,
        monitor_key,
        all_monitors,
        is_main,
        allow_all_monitor_fallback,
    )?;
    Some(states.swap_remove(index))
}

/// Which stashed session a Dock adopts for `(monitor_key, scope)`: the exact
/// monitor + scope first, then the same monitor under the other scope, then
/// (main dock only) any all-monitor session. Never crosses monitors otherwise.
fn show_desktop_state_index(
    states: &[ShowDesktopRestoreState],
    monitor_key: &str,
    all_monitors: bool,
    is_main: bool,
    allow_all_monitor_fallback: bool,
) -> Option<usize> {
    states
        .iter()
        .position(|state| state.monitor_key == monitor_key && state.all_monitors == all_monitors)
        .or_else(|| {
            states
                .iter()
                .position(|state| state.monitor_key == monitor_key)
        })
        .or_else(|| {
            (is_main && allow_all_monitor_fallback)
                .then(|| states.iter().position(|state| state.all_monitors))
                .flatten()
        })
}

/// A stashed session still belongs to a connected display when its stable id
/// (or the GDI device-name fallback) is in the current monitor snapshot.
fn monitor_id_present(monitor_key: &str, current_ids: &[String]) -> bool {
    !monitor_key.trim().is_empty()
        && current_ids
            .iter()
            .any(|id| id.eq_ignore_ascii_case(monitor_key))
}

/// Best-effort restore of one hidden window: posted, never blocking on another
/// application's UI thread, and only while the window identity still matches
/// and the window is still minimized.
fn release_hidden_window(hidden: HiddenWindow) {
    if hidden.live() && hidden.minimized() {
        // SAFETY: the HWND/PID/class identity was just validated.
        unsafe { ShowWindowAsync(hidden.hwnd as _, SW_RESTORE) };
    }
}

/// Releases sessions whose monitor is no longer connected. The registry is
/// keyed by stable monitor identity, so a removed display would otherwise
/// strand its minimized windows until process exit. Restoring is the safe
/// direction: a still-present window is simply brought back.
pub(crate) fn release_show_desktop_for_missing_monitors(current_ids: &[String]) {
    let mut released = Vec::new();
    {
        let mut states = SHOW_DESKTOP_RESTORE_STATES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut index = 0;
        while index < states.len() {
            if monitor_id_present(&states[index].monitor_key, current_ids) {
                index += 1;
            } else {
                released.extend(states.swap_remove(index).windows);
            }
        }
        drop(states);
    }
    for hidden in released {
        release_hidden_window(hidden);
    }
}

/// On a normal process exit, release windows minimized by Show Desktop.
/// Dock rebuilds keep the registry instead so the next dock can restore them.
pub(crate) fn restore_show_desktop_on_exit() {
    let live_states = {
        let mut live = LIVE_SHOW_DESKTOP_STATES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *live)
    };
    for address in live_states {
        // SAFETY: the original Box::into_raw pointer is registered on the dock
        // UI thread and unregistered before deallocation. This cleanup runs on
        // that same thread after unwinding has released its state borrows.
        unsafe {
            let state = &mut *(address as *mut DockState);
            state.finish_show_desktop_for_shutdown();
            clear_show_desktop_restore_state(
                &state.show_desktop_restore_monitor_key,
                state.show_desktop_restore_all_monitors,
            );
            preserve_show_desktop_restore_state(
                &state.show_desktop_restore_monitor_key,
                state.show_desktop_restore_all_monitors,
                &state.show_desktop_hidden,
                state.show_desktop_foreground,
            );
        }
    }
    release_stashed_show_desktop_states();
}

/// Restores every session preserved for a dock rebuild or another dock and
/// empties the registry. Only called when no session can still adopt them:
/// a normal exit, or when `Win+D` interception is turned off.
fn release_stashed_show_desktop_states() {
    let states = {
        let mut states = SHOW_DESKTOP_RESTORE_STATES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *states)
    };
    for hidden in states.into_iter().flat_map(|state| state.windows) {
        release_hidden_window(hidden);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct WindowPlacementSnapshot {
    normal_position: RECT,
    work_area: RECT,
    maximized: bool,
}

/// Suppresses Windows' native DWM minimize/restore transition animation on a
/// target HWND while Genie drives the visual transition.
///
/// `DWMWA_TRANSITIONS_FORCEDISABLED` is write-only in DWM (`DwmGetWindowAttribute`
/// returns `E_INVALIDARG`), so we set `1` via `DwmSetWindowAttribute` and restore
/// `0` on drop when the target window is still live.
struct TransitionSuppression {
    window: Window,
    /// Whether OpenTaskbar disabled native transitions on `window` and must restore `0`.
    restore: bool,
    /// Whether native transitions were successfully suppressed for this animation.
    safe: bool,
}

impl TransitionSuppression {
    fn disable(window: Window) -> Self {
        let disabled: i32 = 1;
        // SAFETY: `DWMWA_TRANSITIONS_FORCEDISABLED` takes a 4-byte `BOOL`.
        let hr = unsafe {
            DwmSetWindowAttribute(
                window.hwnd().0,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                (&raw const disabled).cast(),
                std::mem::size_of::<i32>() as u32,
            )
        };
        let ok = hr >= 0;
        Self {
            window,
            restore: ok,
            safe: ok,
        }
    }

    fn safe(&self) -> bool {
        self.safe
    }
}

impl Drop for TransitionSuppression {
    fn drop(&mut self) {
        if !self.restore {
            return;
        }
        // Revalidate the HWND/PID pair before writing: the window may have been
        // destroyed or its handle reused while the animation owned the guard.
        if !self.window.live() {
            return;
        }
        let enabled: i32 = 0;
        // SAFETY: `DWMWA_TRANSITIONS_FORCEDISABLED` takes a 4-byte `BOOL`.
        unsafe {
            let _ = DwmSetWindowAttribute(
                self.window.hwnd().0,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                (&raw const enabled).cast(),
                std::mem::size_of::<i32>() as u32,
            );
        }
    }
}

fn monitor_rects_for_hwnd(hwnd: HWND) -> Option<(RECT, RECT)> {
    // SAFETY: read-only monitor queries; output struct is initialized.
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if hmon.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` has `cbSize` set to `size_of::<MONITORINFO>()`.
    let ok = unsafe { GetMonitorInfoW(hmon, &raw mut info) }.as_bool();
    ok.then_some((info.rcMonitor, info.rcWork))
}

fn monitor_rects_for_rect(rect: RECT) -> Option<(RECT, RECT)> {
    // SAFETY: read-only monitor queries; input rect and output struct are initialized.
    let hmon = unsafe { MonitorFromRect(&raw const rect, MONITOR_DEFAULTTONEAREST) };
    if hmon.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` has `cbSize` set to `size_of::<MONITORINFO>()`.
    let ok = unsafe { GetMonitorInfoW(hmon, &raw mut info) }.as_bool();
    ok.then_some((info.rcMonitor, info.rcWork))
}

/// Converts a `WINDOWPLACEMENT` into the expected screen-coordinate restore
/// rect and monitor rect when restoring a minimized window without a cached rect.
fn estimated_restore_rect_and_monitor(
    placement: WindowPlacementSnapshot,
    fallback_monitor: RECT,
) -> Option<(RECT, RECT)> {
    let (monitor, work) = monitor_rects_for_rect(placement.normal_position)
        .unwrap_or((fallback_monitor, placement.work_area));
    let raw = if placement.maximized {
        work
    } else {
        // Win32 `rcNormalPosition` is in workspace coordinates relative to
        // `(work.left - monitor.left, work.top - monitor.top)`.
        let dx = work.left - monitor.left;
        let dy = work.top - monitor.top;
        RECT {
            left: placement.normal_position.left + dx,
            top: placement.normal_position.top + dy,
            right: placement.normal_position.right + dx,
            bottom: placement.normal_position.bottom + dy,
        }
    };
    let (clamped, _) = clamp_window_rect_to_monitor(raw, monitor)?;
    Some((clamped, monitor))
}

impl Window {
    fn hwnd(self) -> HWND {
        HWND(self.hwnd as _)
    }

    fn live(self) -> bool {
        let mut pid = 0;
        // SAFETY: the OS validates the handle and writes into a local PID.
        let thread = unsafe { GetWindowThreadProcessId(self.hwnd().0, &raw mut pid) };
        thread != 0 && self.pid == pid && unsafe { IsWindow(self.hwnd().0) != 0 }
    }

    fn visible(self) -> bool {
        // SAFETY: Win32 accepts invalid handles and reports a false result.
        unsafe { IsWindowVisible(self.hwnd().0) != 0 }
    }

    fn minimized(self) -> bool {
        // SAFETY: Win32 accepts invalid handles and reports a false result.
        unsafe { IsIconic(self.hwnd().0) != 0 }
    }

    fn cloaked(self) -> bool {
        let mut cloaked: u32 = 0;
        // SAFETY: DWMWA_CLOAKED writes a 4-byte DWORD into `cloaked`.
        let status = unsafe {
            DwmGetWindowAttribute(
                self.hwnd().0,
                DWMWA_CLOAKED as u32,
                (&raw mut cloaked).cast(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        status >= 0 && cloaked != 0
    }

    fn foreground_for_toggle(self, dock_hwnd: usize, last_foreground: usize) -> bool {
        let live_fg = foreground_hwnd();
        let live_fg_is_own = live_fg != 0 && is_own_process_window(live_fg);
        let effective = if live_fg == 0 || live_fg == dock_hwnd || live_fg_is_own {
            last_foreground
        } else {
            live_fg
        };
        let effective_root_owner = root_owner_hwnd(effective);
        is_foreground_for_toggle(
            live_fg,
            live_fg_is_own,
            dock_hwnd,
            last_foreground,
            self.hwnd,
            effective_root_owner,
        )
    }

    fn capture_excluded(self) -> bool {
        let mut affinity = WDA_NONE;
        // SAFETY: Win32 validates the HWND and writes into a local value.
        let read = unsafe { GetWindowDisplayAffinity(self.hwnd().0, &raw mut affinity) };
        read != 0 && affinity != WDA_NONE
    }

    fn placement(self) -> Option<WindowPlacementSnapshot> {
        let mut placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: the structure is initialized to its documented size before Win32 fills it.
        let success = unsafe { GetWindowPlacement(self.hwnd().0, &raw mut placement) };
        if success == 0 {
            return None;
        }
        let rect = placement.rcNormalPosition;
        let normal_position = RECT {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        };
        let maximized = placement.showCmd == SW_SHOWMAXIMIZED as u32
            || (placement.flags & WPF_RESTORETOMAXIMIZED) != 0;
        let work_area = monitor_rects_for_rect(normal_position)
            .or_else(|| monitor_rects_for_hwnd(self.hwnd()))
            .map_or(RECT::default(), |(_, work)| work);
        Some(WindowPlacementSnapshot {
            normal_position,
            work_area,
            maximized,
        })
    }

    fn minimize(self, dock_hwnd: usize, last_foreground: usize, require_foreground: bool) {
        if self.live()
            && !self.minimized()
            && (!require_foreground || self.foreground_for_toggle(dock_hwnd, last_foreground))
        {
            // SAFETY: the HWND's process and current window state were just checked.
            let was_visible = unsafe { ShowWindow(self.hwnd().0, SW_MINIMIZE) } != 0;
            // A denied ShowWindow can return zero for a still-visible window.
            // Only retry a dock toggle that still owns the foreground. Leave
            // batch operations such as Show Desktop on their original path.
            if !was_visible
                && require_foreground
                && self.foreground_for_toggle(dock_hwnd, last_foreground)
            {
                tracker::minimize_via_system_menu(self.hwnd, self.pid);
            }
        }
    }

    fn class_name(self) -> String {
        let mut buf = [0u16; 128];
        // SAFETY: Win32 writes at most `buf.len()` UTF-16 units into the buffer.
        let len = unsafe { GetClassNameW(self.hwnd().0, buf.as_mut_ptr(), buf.len() as i32) };
        String::from_utf16_lossy(&buf[..len.max(0) as usize])
    }

    fn bounds(self) -> Option<RECT> {
        let mut bounds = RawRect::default();
        // SAFETY: the documented attribute writes a RECT into a local output buffer.
        let status = unsafe {
            DwmGetWindowAttribute(
                self.hwnd().0,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&raw mut bounds).cast(),
                std::mem::size_of::<RawRect>() as u32,
            )
        };
        (status >= 0 && bounds.left < bounds.right && bounds.top < bounds.bottom).then_some(RECT {
            left: bounds.left,
            top: bounds.top,
            right: bounds.right,
            bottom: bounds.bottom,
        })
    }
}

#[derive(Clone, Copy)]
struct Geometry {
    rect: RECT,
    point: (i32, i32),
    edge: DockEdge,
    dpi: f32,
}

impl Geometry {
    fn surface(self) -> RECT {
        // Leave DPI-scaled room around an icon outside the source bounds for the shader's neck.
        let margin = mouth_margin(self.dpi);
        let (x_margin, y_margin) = match self.edge {
            DockEdge::Bottom | DockEdge::Unknown => (margin, 0),
            DockEdge::Left | DockEdge::Right => (0, margin),
        };
        RECT {
            left: self.rect.left.min(self.point.0 - x_margin),
            top: self.rect.top.min(self.point.1 - y_margin),
            right: self.rect.right.max(self.point.0 + x_margin + 1),
            bottom: self.rect.bottom.max(self.point.1 + y_margin + 1),
        }
    }
}

#[derive(Clone)]
struct Image {
    gpu: Arc<Gpu>,
    snapshot: Snapshot,
    rect: RECT,
    placement: WindowPlacementSnapshot,
}

/// Sets the capture worker's cancel flag as soon as a capturing stage is dropped
/// (timeout, cancellation, or app switch) so the worker exits promptly.
struct CancelGuard(Arc<AtomicBool>);

impl Drop for CancelGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StageKind {
    AwaitingActivation,
    Capturing,
    CapturingRestore,
    AwaitingClose,
    Closing,
    Minimizing,
    Restoring,
    CompletingRestore,
}

/// `HSHELL_WINDOWDESTROYED` arrives right as a closed window destroys itself:
/// close stages are *waiting* for destruction and must stay alive so the close
/// Genie plays, whereas every other stage must cancel cleanly.
#[must_use]
fn should_preserve_genie_on_window_destroyed(kind: StageKind) -> bool {
    matches!(kind, StageKind::AwaitingClose | StageKind::Closing)
}

enum Stage {
    AwaitingActivation {
        visual: ActivationVisual,
        ignored_foreground: usize,
    },
    Capturing {
        result: Receiver<windows::core::Result<Option<Image>>>,
        _cancel: CancelGuard,
        geometry: Geometry,
        deadline: Instant,
        dock_hwnd: usize,
        dock_anchor: usize,
        last_foreground: usize,
        require_foreground: bool,
        /// The click asked to *close* the window, not minimize it: after a
        /// successful capture the window is closed and the snapshot animates
        /// into the icon once the window is confirmed destroyed.
        close_after: bool,
    },
    /// Capture a minimized window's DWM thumbnail when the cache misses.
    CapturingRestore {
        request: PendingRestore,
        result: Receiver<windows::core::Result<Option<Image>>>,
        _cancel: CancelGuard,
        geometry: Geometry,
        deadline: Instant,
        dock_anchor: usize,
    },
    /// Close posted, waiting for the window to actually destroy itself before
    /// the snapshot overlay is shown shrinking into the icon. A window that
    /// refuses to die (save prompt) aborts here and stays fully visible.
    AwaitingClose {
        image: Image,
        overlay: Overlay,
        _suppression: TransitionSuppression,
        geometry: Geometry,
        dock_anchor: usize,
        started: Instant,
        deadline: Instant,
    },
    /// The window is gone; the snapshot is traveling into the dock icon.
    Closing {
        image: Image,
        overlay: Overlay,
        _suppression: TransitionSuppression,
        geometry: Geometry,
        start: Instant,
    },
    Minimizing {
        image: Image,
        overlay: Overlay,
        /// Keeps native DWM minimize animation disabled while Genie animates.
        /// Declared after `overlay` so the overlay tears down before DWM
        /// transitions are re-enabled.
        _suppression: TransitionSuppression,
        geometry: Geometry,
        settle_start: Instant,
        /// Set once `minimized_confirmed` is true and 1 DWM settle frame has
        /// elapsed at `progress = 0.0`, preventing ghosting on slow apps.
        travel_start: Option<Instant>,
        minimized_confirmed: bool,
        /// Progress of the last frame the swap chain accepted. While the
        /// window minimize settles, progress stays pinned at `0.0`; without
        /// this the overlay redrew and presented the same frame on every
        /// VSync tick. `None` retries after back-pressure or a failed present.
        presented_progress: Option<f32>,
    },
    Restoring {
        request: PendingRestore,
        image: Image,
        overlay: Overlay,
        /// Keeps native DWM transitions disabled for the whole restore so the
        /// final un-minimize cannot play a second animation. Declared after
        /// `overlay` so the overlay tears down first.
        _suppression: TransitionSuppression,
        geometry: Geometry,
        start: Instant,
    },
    /// Holds the unwarped final (`progress = 0.0`) overlay frame and DWM
    /// transition suppression across the VSync composition frame where the real
    /// window un-minimizes, preventing Windows' native restore animation and
    /// ensuring a 1:1 geometric handoff.
    CompletingRestore {
        generation: usize,
        foreground: usize,
        ignored_foreground: usize,
        /// Declared before `_suppression` so the overlay hides/tears down while
        /// DWM transitions remain suppressed, then `_suppression` restores DWM.
        gpu: Arc<Gpu>,
        overlay: Overlay,
        _suppression: TransitionSuppression,
        started: Instant,
        unminimized_at: Option<Instant>,
        post_unminimize_frames: u8,
    },
}

impl Stage {
    fn activation_generation(&self) -> Option<usize> {
        match self {
            Self::AwaitingActivation { visual, .. } => Some(visual.generation),
            Self::CapturingRestore { request, .. } | Self::Restoring { request, .. } => {
                Some(request.generation)
            }
            Self::CompletingRestore { generation, .. } => Some(*generation),
            _ => None,
        }
    }

    fn pending_restore(&mut self) -> Option<&mut PendingRestore> {
        match self {
            Self::CapturingRestore { request, .. } | Self::Restoring { request, .. } => {
                Some(request)
            }
            _ => None,
        }
    }

    fn kind(&self) -> StageKind {
        match self {
            Self::AwaitingActivation { .. } => StageKind::AwaitingActivation,
            Self::Capturing { .. } => StageKind::Capturing,
            Self::CapturingRestore { .. } => StageKind::CapturingRestore,
            Self::AwaitingClose { .. } => StageKind::AwaitingClose,
            Self::Closing { .. } => StageKind::Closing,
            Self::Minimizing { .. } => StageKind::Minimizing,
            Self::Restoring { .. } => StageKind::Restoring,
            Self::CompletingRestore { .. } => StageKind::CompletingRestore,
        }
    }
}

/// Native fallback after a capture that will not animate: close when the
/// click asked for close, minimize when it asked for minimize. Both are
/// identity-verified posts, never force-kills.
fn capture_fallback(
    window: Window,
    close_after: bool,
    dock_hwnd: usize,
    last_foreground: usize,
    require_foreground: bool,
) {
    if close_after {
        super::tracker::close_window_verified(window.hwnd, window.pid);
    } else {
        window.minimize(dock_hwnd, last_foreground, require_foreground);
    }
}

fn genie_abort_log(stage: &str, reason: &str, window: Window) {
    opentaskbar_core::log::event(
        "GenieAbort",
        &[
            ("stage", stage.to_owned()),
            ("reason", reason.to_owned()),
            ("hwnd", format!("{:#x}", window.hwnd)),
            ("pid", window.pid.to_string()),
        ],
    );
}

/// Records a present the compositor rejected because the previous frame was
/// still queued. Logs the first few drops and then powers of two so a long
/// session cannot flood the log; the animation keeps its wall-clock progress
/// either way.
fn note_present_backpressure(presented: bool, stage: &str) {
    if presented {
        return;
    }
    let total = PRESENT_BACKPRESSURE.fetch_add(1, Ordering::Relaxed) + 1;
    if total <= 4 || total.is_power_of_two() {
        opentaskbar_core::log::event(
            "GeniePresentDropped",
            &[("stage", stage.to_owned()), ("total", total.to_string())],
        );
    }
}

enum StepOutcome {
    Continue(Stage),
    MinimizeComplete {
        image: Image,
        expires: Instant,
        recycled: Option<PooledOverlay>,
    },
    /// The transition will not animate, but a completed capture is worth
    /// keeping so the next restore can still use it.
    CacheOnly {
        image: Image,
        expires: Instant,
        recycled: Option<PooledOverlay>,
    },
    /// The window was confirmed restored and foreground handoff succeeded.
    RestoreComplete {
        recycled: Option<PooledOverlay>,
    },
    /// The animation or handoff failed. Only a pre-handoff stage can still
    /// own a native request, and no foreground success can be inferred here.
    RestoreAbandoned,
    /// Another foreground choice also cancels the rest of a Win+D restore.
    RestoreInterrupted,
    /// A close genie finished shrinking into the icon; nothing to cache
    /// for a destroyed window.
    CloseComplete {
        recycled: Option<PooledOverlay>,
    },
    RefusedMinimize {
        recycled: Option<PooledOverlay>,
    },
    Abort {
        recycled: Option<PooledOverlay>,
    },
}

pub(super) struct Transition {
    window: Window,
    /// Monitor that owns the animating window (may differ from `dock_monitor`
    /// in single-dock multi-monitor setups).
    monitor: RECT,
    /// Dock's own monitor snapshot used to detect display topology changes.
    dock_monitor: RECT,
    stage: Stage,
    /// When this transition started, used to abandon a stalled one instead of
    /// swallowing clicks forever.
    started: Instant,
}

/// A transition that has not finished in this time is treated as stalled (VSync
/// stopped, capture hung, window wedged) and a new click may replace it.
const TRANSITION_TIMEOUT: Duration = Duration::from_millis(1500);

/// Snapshot kept after a minimize so restoring the same window can animate.
pub(super) struct CachedImage {
    window: Window,
    monitor: RECT,
    image: Image,
    expires: Instant,
}

/// Pure foreground check matching `tracker::toggle_foreground`: treats a brief
/// NULL foreground (right after restore), the dock HWND, or any other OpenTaskbar
/// window as falling back to the last known external foreground app, and matches
/// owned dialogs/popups via their `GA_ROOTOWNER`.
#[must_use]
fn is_foreground_for_toggle(
    live_fg: usize,
    live_fg_is_own: bool,
    dock_hwnd: usize,
    last_foreground: usize,
    window_hwnd: usize,
    effective_root_owner: usize,
) -> bool {
    let effective = if live_fg == 0 || live_fg == dock_hwnd || live_fg_is_own {
        last_foreground
    } else {
        live_fg
    };
    effective != 0 && (effective == window_hwnd || effective_root_owner == window_hwnd)
}

/// Clamps a window rect onto `monitor`, accepting maximized/snapped/fractional-DPI
/// windows whose DWM extended bounds overhang the monitor by a few pixels (or
/// windows whose center or majority area lies on `monitor`). Returns
/// `Some((clamped_rect, was_clamped))`.
#[must_use]
fn clamp_window_rect_to_monitor(rect: RECT, monitor: RECT) -> Option<(RECT, bool)> {
    let w = i64::from(rect.right) - i64::from(rect.left);
    let h = i64::from(rect.bottom) - i64::from(rect.top);
    if w <= 0 || h <= 0 {
        return None;
    }
    let clamped = RECT {
        left: rect.left.max(monitor.left),
        top: rect.top.max(monitor.top),
        right: rect.right.min(monitor.right),
        bottom: rect.bottom.min(monitor.bottom),
    };
    let cw = i64::from(clamped.right) - i64::from(clamped.left);
    let ch = i64::from(clamped.bottom) - i64::from(clamped.top);
    if cw <= 0 || ch <= 0 {
        return None;
    }
    let cx = rect.left + ((w / 2) as i32);
    let cy = rect.top + ((h / 2) as i32);
    let center_inside =
        cx >= monitor.left && cx < monitor.right && cy >= monitor.top && cy < monitor.bottom;
    let majority_inside = cw * ch * 2 >= w * h;
    if !center_inside && !majority_inside {
        return None;
    }
    let was_clamped = clamped.left != rect.left
        || clamped.top != rect.top
        || clamped.right != rect.right
        || clamped.bottom != rect.bottom;
    Some((clamped, was_clamped))
}

/// Checks whether a cached snapshot's placement still matches the window's
/// current restore geometry. Maximized windows require an exact work-area match
/// (dock height/auto-hide changes resize them); normal windows require the same
/// `rcNormalPosition` and workspace origin.
#[must_use]
fn placement_matches_for_restore(
    cached: WindowPlacementSnapshot,
    current: WindowPlacementSnapshot,
) -> bool {
    if cached.normal_position != current.normal_position {
        return false;
    }
    if cached.maximized {
        cached.work_area == current.work_area
    } else {
        cached.work_area.left == current.work_area.left
            && cached.work_area.top == current.work_area.top
    }
}

/// Resolves the screen-space Genie target point for a slot. When the dock is
/// auto-hidden (`root_x`/`root_y` shifted off-screen), clamps the target onto
/// the corresponding monitor edge so `Win+1..9` and hotkey restores still play
/// Genie instead of dropping to `None`.
#[must_use]
fn resolve_genie_target_point(
    raw_x: i32,
    raw_y: i32,
    edge: DockEdge,
    dock_rect: (i32, i32, i32, i32),
    monitor: RECT,
    auto_hidden: bool,
) -> Option<(i32, i32)> {
    let (left, top, right, bottom) = dock_rect;
    let vis_left = left.max(monitor.left);
    let vis_right = right.min(monitor.right);
    let vis_top = top.max(monitor.top);
    let vis_bottom = bottom.min(monitor.bottom);
    if vis_left <= raw_x && raw_x < vis_right && vis_top <= raw_y && raw_y < vis_bottom {
        return Some((raw_x, raw_y));
    }
    if !auto_hidden || monitor.right <= monitor.left || monitor.bottom <= monitor.top {
        return None;
    }
    let max_x = monitor.right - 1;
    let max_y = monitor.bottom - 1;
    let clamped = match edge {
        DockEdge::Bottom | DockEdge::Unknown => (raw_x.clamp(monitor.left, max_x), max_y),
        DockEdge::Left => (monitor.left, raw_y.clamp(monitor.top, max_y)),
        DockEdge::Right => (max_x, raw_y.clamp(monitor.top, max_y)),
    };
    Some(clamped)
}

/// Projects a dock target point onto a secondary monitor's matching edge so
/// single-dock multi-monitor setups still animate secondary-monitor windows
/// without stretching an overlay across multiple displays.
#[must_use]
fn project_target_to_monitor(
    point: (i32, i32),
    edge: DockEdge,
    dock_monitor: RECT,
    window_monitor: RECT,
) -> (i32, i32) {
    let dw = (dock_monitor.right - dock_monitor.left).max(1) as f32;
    let dh = (dock_monitor.bottom - dock_monitor.top).max(1) as f32;
    let ww = (window_monitor.right - window_monitor.left).max(1);
    let wh = (window_monitor.bottom - window_monitor.top).max(1);
    match edge {
        DockEdge::Bottom | DockEdge::Unknown => {
            let ratio = ((point.0 - dock_monitor.left) as f32 / dw).clamp(0.05, 0.95);
            let x = window_monitor.left + (ratio * ww as f32).round() as i32;
            (
                x.clamp(window_monitor.left, window_monitor.right - 1),
                window_monitor.bottom - 1,
            )
        }
        DockEdge::Left => {
            let ratio = ((point.1 - dock_monitor.top) as f32 / dh).clamp(0.05, 0.95);
            let y = window_monitor.top + (ratio * wh as f32).round() as i32;
            (
                window_monitor.left,
                y.clamp(window_monitor.top, window_monitor.bottom - 1),
            )
        }
        DockEdge::Right => {
            let ratio = ((point.1 - dock_monitor.top) as f32 / dh).clamp(0.05, 0.95);
            let y = window_monitor.top + (ratio * wh as f32).round() as i32;
            (
                window_monitor.right - 1,
                y.clamp(window_monitor.top, window_monitor.bottom - 1),
            )
        }
    }
}

/// If the dock took focus on mouse-down, keep the last known app as the
/// baseline. Only an in-flight minimize needs to adopt its successor.
fn restore_foreground_baseline(
    target: usize,
    last: usize,
    ignored: usize,
    eligible: impl FnOnce(usize) -> bool,
) -> usize {
    if ignored != 0 {
        ignored
    } else if last != 0 && last != target && eligible(last) {
        last
    } else {
        0
    }
}

/// Pure foreground-interrupt decision during `Stage::Restoring`:
/// - `0`, `dock_hwnd`, any OpenTaskbar process window (`current_is_own`),
///   `target_hwnd`, or `ignored_hwnd` (a window we just asked `cancel_genie(true)`
///   to minimize) never abort a restore.
/// - If `tracked` started at `0`, `dock_hwnd`, or `ignored_hwnd`, adopt the
///   first real background window once Windows finishes transferring focus.
/// - Switching to a different real app afterwards interrupts the restore.
#[must_use]
fn restore_interrupted_by_foreground(
    tracked: &mut usize,
    current: usize,
    current_is_own: bool,
    dock_hwnd: usize,
    target_hwnd: usize,
    ignored_hwnd: usize,
) -> bool {
    if current == 0
        || current == dock_hwnd
        || current_is_own
        || current == target_hwnd
        || (ignored_hwnd != 0 && current == ignored_hwnd)
    {
        return false;
    }
    if *tracked == 0 || *tracked == dock_hwnd || (ignored_hwnd != 0 && *tracked == ignored_hwnd) {
        *tracked = current;
        return false;
    }
    current != *tracked
}

/// Before the target takes focus, its predecessor can legitimately remain
/// foreground. After it takes focus, even a switch back is a new choice.
fn handoff_interrupted_by_foreground(
    tracked: &mut usize,
    current: usize,
    current_is_own: bool,
    target: usize,
    ignored: usize,
) -> bool {
    if current == target {
        *tracked = target;
    }
    let ignored = if *tracked == target { 0 } else { ignored };
    restore_interrupted_by_foreground(tracked, current, current_is_own, 0, target, ignored)
}

/// A cancelled `AwaitingActivation` is the usual end of a failed Alt+Tab
/// handoff; record which dock dropped it and whether a pending restore was
/// still requested so a leaked stage is distinguishable from a clean exit.
fn log_awaiting_activation_cancel(dock: usize, visual: ActivationVisual, finish_pending: bool) {
    if visual.trace == 0 {
        return;
    }
    let mut fields = trace::foreground_fields();
    fields.push(("dock", trace::hex(dock)));
    fields.push(("target", trace::hex(visual.window.hwnd)));
    fields.push(("finish_pending", finish_pending.to_string()));
    fields.push((
        "elapsed_ms",
        visual.requested.elapsed().as_millis().to_string(),
    ));
    trace::gesture_event(visual.trace, "genie-cancel", &fields);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MinimizeSettle {
    Continue { confirmed: bool },
    RestoredExternally,
    Refused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloseSettle {
    Destroyed,
    Refused,
    Wait,
}

/// Pure settle policy for a genie close: the window must actually be gone
/// before the snapshot starts shrinking (a save prompt keeps it alive and
/// must abort the animation, never hide the prompt behind the overlay).
#[must_use]
fn close_settle_decision(destroyed: bool, elapsed: Duration) -> CloseSettle {
    if destroyed {
        CloseSettle::Destroyed
    } else if elapsed >= CLOSE_SETTLE_LIMIT {
        CloseSettle::Refused
    } else {
        CloseSettle::Wait
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RestoreFrame {
    Traveling,
    Presented,
    NotPresented,
    Cancelled,
}

/// The real HWND must stay iconic until the exact, unwarped frame is accepted.
/// A failed presentation falls back outside the renderer, after dropping the
/// overlay and its DWM guard. A denied or stale request must never be retried.
fn render_restore_frame(
    elapsed: Duration,
    draw: impl FnOnce(f32, bool) -> windows::core::Result<bool>,
    submit: impl FnOnce() -> bool,
) -> windows::core::Result<RestoreFrame> {
    if elapsed < TRAVEL {
        let progress = 1.0 - ease_in_out(elapsed.as_secs_f32() / TRAVEL.as_secs_f32());
        let presented = draw(progress, false)?;
        note_present_backpressure(presented, "restore");
        return Ok(RestoreFrame::Traveling);
    }
    if !draw(0.0, true)? {
        return Ok(RestoreFrame::NotPresented);
    }
    Ok(if submit() {
        RestoreFrame::Presented
    } else {
        RestoreFrame::Cancelled
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RestoreHandoff {
    Continue {
        unminimized_seen: bool,
        post_unminimize_frames: u8,
    },
    /// The window is confirmed un-minimized after a full composition frame and
    /// minimum wall-clock hold.
    Complete,
    /// The window is still iconic at the safety cap.
    TimedOut,
    /// The window un-minimized and then became iconic again: a newer user
    /// action superseded this handoff, so it must not restore or record anything.
    Cancelled,
}

/// Pure handoff policy after verified activation at the end of a Genie
/// restore: hold the unwarped `progress = 0.0` overlay and DWM transition
/// suppression until the window is non-iconic AND at least
/// `RESTORE_HANDOFF_VSYNC_FRAMES` VSync tick AND `RESTORE_HANDOFF_MIN_HOLD`
/// have elapsed (bounded by `RESTORE_HANDOFF_LIMIT`) so high-refresh displays
/// (144–360 Hz) never tear down the overlay before the app composites.
#[must_use]
fn restore_handoff_decision(
    unminimized_seen: bool,
    is_minimized_now: bool,
    post_unminimize_frames: u8,
    elapsed: Duration,
    post_unminimize_elapsed: Duration,
) -> RestoreHandoff {
    if !is_minimized_now {
        if unminimized_seen {
            let next_frames = post_unminimize_frames.saturating_add(1);
            if next_frames >= RESTORE_HANDOFF_VSYNC_FRAMES
                && (post_unminimize_elapsed >= RESTORE_HANDOFF_MIN_HOLD
                    || elapsed >= RESTORE_HANDOFF_LIMIT)
            {
                RestoreHandoff::Complete
            } else {
                RestoreHandoff::Continue {
                    unminimized_seen: true,
                    post_unminimize_frames: next_frames,
                }
            }
        } else {
            RestoreHandoff::Continue {
                unminimized_seen: true,
                post_unminimize_frames: 0,
            }
        }
    } else if unminimized_seen {
        // It was restored under us and then minimized again; the current state
        // belongs to a newer user action, not to this restore.
        RestoreHandoff::Cancelled
    } else if elapsed >= RESTORE_HANDOFF_LIMIT {
        RestoreHandoff::TimedOut
    } else {
        RestoreHandoff::Continue {
            unminimized_seen: false,
            post_unminimize_frames,
        }
    }
}

/// Pure settle policy for cross-process `ShowWindow(SW_MINIMIZE)`: tolerate brief
/// async latency before `IsIconic` flips, abort if the window is restored after
/// becoming iconic, or abort as refused if it never becomes iconic in time.
#[must_use]
/// Whether the minimizing overlay must draw for `progress`.
///
/// `presented` is the progress of the last frame the swap chain accepted. While
/// the minimize settles, progress is pinned at `0.0`; redrawing that identical
/// frame every VSync tick is wasted work. A dropped or failed present is not
/// recorded, so the same progress is retried on the next tick.
fn minimize_present_needed(progress: f32, presented: Option<f32>) -> bool {
    presented != Some(progress)
}

/// Records a minimizing-overlay present. Only an accepted frame advances the
/// state; a dropped one keeps the previous value so the next tick retries.
fn record_minimize_present(progress: f32, presented: Option<f32>, accepted: bool) -> Option<f32> {
    if accepted { Some(progress) } else { presented }
}

fn minimize_settle_decision(
    was_confirmed: bool,
    is_minimized_now: bool,
    elapsed: Duration,
) -> MinimizeSettle {
    if is_minimized_now {
        MinimizeSettle::Continue { confirmed: true }
    } else if was_confirmed {
        MinimizeSettle::RestoredExternally
    } else if elapsed >= MINIMIZE_SETTLE {
        MinimizeSettle::Refused
    } else {
        MinimizeSettle::Continue { confirmed: false }
    }
}

struct CaptureSlots {
    slots: [Option<(u64, Instant)>; CAPTURE_WORKERS_MAX],
    next_generation: u64,
    /// Threads that hold a permit and have not exited yet, including workers
    /// whose claim was already reclaimed. Never decremented by a reclaim, only
    /// by the owning permit's `Drop`, so it is a real live-thread bound.
    live: usize,
}

impl CaptureSlots {
    const fn new() -> Self {
        Self {
            slots: [None; CAPTURE_WORKERS_MAX],
            next_generation: 1,
            live: 0,
        }
    }

    fn try_acquire(&mut self, now: Instant) -> Option<(usize, u64, bool)> {
        // Stale claims are reclaimed so wedged WinRT calls cannot disable Genie
        // forever, but the wedged thread is still alive and holds resources.
        // Refuse new workers once the hard live bound is reached.
        if self.live >= CAPTURE_WORKERS_LIVE_MAX {
            return None;
        }
        let (index, reclaimed) = if let Some(idx) = self.slots.iter().position(Option::is_none) {
            (idx, false)
        } else {
            // Reclaim the oldest slot once a wedged WinRT capture call outlives
            // `CAPTURE_STALE_LIMIT`, so stuck workers cannot disable Genie forever.
            let stale = self
                .slots
                .iter()
                .enumerate()
                .filter_map(|(idx, entry)| {
                    let (_, started) = (*entry)?;
                    (now.duration_since(started) >= CAPTURE_STALE_LIMIT).then_some((idx, started))
                })
                .min_by_key(|(_, started)| *started);
            (stale?.0, true)
        };
        let generation = self.next_generation;
        self.next_generation = self.next_generation.wrapping_add(1).max(1);
        self.slots[index] = Some((generation, now));
        self.live += 1;
        Some((index, generation, reclaimed))
    }

    fn release(&mut self, index: usize, generation: u64) {
        // Every worker exits exactly once, so the live count drops even when the
        // claim was reclaimed and the slot now belongs to a newer generation.
        self.live = self.live.saturating_sub(1);
        if let Some(slot) = self.slots.get_mut(index)
            && slot.is_some_and(|(slot_gen, _)| slot_gen == generation)
        {
            *slot = None;
        }
    }
}

fn try_acquire_capture_slot() -> Option<CapturePermit> {
    let mut slots = CAPTURE_SLOTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (index, generation, reclaimed) = slots.try_acquire(Instant::now())?;
    drop(slots);
    if reclaimed {
        opentaskbar_core::log::warn("Genie: reclaiming stalled capture worker slot");
    }
    Some(CapturePermit { index, generation })
}

struct CapturePermit {
    index: usize,
    generation: u64,
}

impl Drop for CapturePermit {
    fn drop(&mut self) {
        CAPTURE_SLOTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .release(self.index, self.generation);
    }
}

fn start_capture(
    window: Window,
    rect: RECT,
    dock_hwnd: usize,
    last_foreground: usize,
    require_foreground: bool,
    deadline: Instant,
) -> Option<(Receiver<windows::core::Result<Option<Image>>>, CancelGuard)> {
    let initial_gpu = match renderer_state() {
        RendererState::Ready(gpu) => Some(gpu),
        // Still compiling shaders on startup: let the capture worker wait briefly
        // within `deadline` instead of failing the very first click immediately.
        RendererState::Preparing => None,
        RendererState::Unavailable => {
            opentaskbar_core::log::info("Genie: renderer unavailable");
            return None;
        }
    };
    let Some(permit) = try_acquire_capture_slot() else {
        opentaskbar_core::log::info("Genie: capture worker limit reached");
        return None;
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let (send, receive) = channel();
    let worker = std::thread::Builder::new()
        .name("genie-capture".into())
        .spawn(move || {
            let _permit = permit;
            // SAFETY: this thread owns the COM apartment and balances successful initialization.
            let apartment = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() };
            let initialized = apartment.is_ok();
            let gpu = initial_gpu.or_else(|| wait_for_renderer(&worker_cancel, deadline));
            let Some(gpu) = gpu else {
                drop(send.send(Ok(None)));
                if initialized {
                    // SAFETY: balances CoInitializeEx on the same thread.
                    unsafe { CoUninitialize() };
                }
                return;
            };
            let result = apartment.and_then(|()| {
                capture_image(
                    gpu,
                    window,
                    rect,
                    dock_hwnd,
                    last_foreground,
                    require_foreground,
                    &worker_cancel,
                    deadline,
                    &send,
                )
            });
            // If `capture_image` returned an error or `None`, deliver it now.
            // (On success `capture_image` already sent the snapshot before closing WGC.)
            if let Err(error) = result {
                drop(send.send(Err(error)));
            } else if result.as_ref().is_ok_and(|sent| !*sent) {
                drop(send.send(Ok(None)));
            }
            if initialized {
                // SAFETY: balances CoInitializeEx on the same thread after the capture closed.
                unsafe { CoUninitialize() };
            }
        });
    match worker {
        Ok(_) => Some((receive, CancelGuard(cancel))),
        Err(error) => {
            opentaskbar_core::log::warn(format!("Genie: could not start capture worker: {error}"));
            None
        }
    }
}

fn start_restore_thumbnail_capture(
    window: Window,
    rect: RECT,
    placement: WindowPlacementSnapshot,
    deadline: Instant,
) -> Option<(Receiver<windows::core::Result<Option<Image>>>, CancelGuard)> {
    let initial_gpu = match renderer_state() {
        RendererState::Ready(gpu) => Some(gpu),
        RendererState::Preparing => None,
        RendererState::Unavailable => return None,
    };
    let permit = try_acquire_capture_slot()?;
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let (send, receive) = channel();
    let worker = std::thread::Builder::new()
        .name("genie-restore-capture".into())
        .spawn(move || {
            let _permit = permit;
            // SAFETY: this thread owns the COM apartment and balances successful initialization.
            let apartment = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() };
            let initialized = apartment.is_ok();
            let gpu = initial_gpu.or_else(|| wait_for_renderer(&worker_cancel, deadline));
            let Some(gpu) = gpu else {
                drop(send.send(Ok(None)));
                if initialized {
                    // SAFETY: balances CoInitializeEx on the same thread.
                    unsafe { CoUninitialize() };
                }
                return;
            };
            let result = apartment.and_then(|()| {
                if worker_cancel.load(Ordering::Acquire)
                    || Instant::now() >= deadline
                    || !window.live()
                    || !window.minimized()
                    || window.capture_excluded()
                {
                    return Ok(None);
                }
                let Some(snapshot) =
                    gpu::capture_window_thumbnail(&gpu, window.hwnd(), &worker_cancel, deadline)?
                else {
                    return Ok(None);
                };
                Ok(Some(Image {
                    gpu: Arc::clone(&gpu),
                    snapshot,
                    rect,
                    placement,
                }))
            });
            drop(send.send(result));
            if initialized {
                // SAFETY: balances CoInitializeEx on the same thread.
                unsafe { CoUninitialize() };
            }
        });
    match worker {
        Ok(_) => Some((receive, CancelGuard(cancel))),
        Err(error) => {
            opentaskbar_core::log::warn(format!(
                "Genie: could not start restore capture worker: {error}"
            ));
            None
        }
    }
}

fn wait_for_renderer(cancel: &AtomicBool, deadline: Instant) -> Option<Arc<Gpu>> {
    while Instant::now() < deadline && !cancel.load(Ordering::Acquire) {
        match renderer_state() {
            RendererState::Ready(gpu) => return Some(gpu),
            RendererState::Unavailable => return None,
            RendererState::Preparing => std::thread::sleep(Duration::from_millis(4)),
        }
    }
    renderer()
}

/// Captures a frame and sends `Ok(Some(image))` over `send` BEFORE tearing down
/// the WGC `Capture` session so `session.Close()`/`pool.Close()` latency never
/// delays the UI thread. Returns `Ok(true)` when an image was sent.
#[allow(clippy::too_many_arguments)]
fn capture_image(
    gpu: Arc<Gpu>,
    window: Window,
    rect: RECT,
    dock_hwnd: usize,
    last_foreground: usize,
    require_foreground: bool,
    cancel: &AtomicBool,
    deadline: Instant,
    send: &std::sync::mpsc::Sender<windows::core::Result<Option<Image>>>,
) -> windows::core::Result<bool> {
    if !GraphicsCaptureSession::IsSupported()? {
        return Ok(false);
    }
    if cancel.load(Ordering::Acquire)
        || Instant::now() >= deadline
        || !window.live()
        || (require_foreground && !window.foreground_for_toggle(dock_hwnd, last_foreground))
        || window.minimized()
        || window.cloaked()
        || window.capture_excluded()
    {
        return Ok(false);
    }
    let Some(placement) = window.placement() else {
        return Ok(false);
    };
    // Try window capture even when `was_clamped` (maximized/snapped windows) so
    // the Dock and Dynamic Island are not baked into the snapshot; only UWP
    // `ApplicationFrameWindow` prefers monitor capture directly.
    let use_monitor = window
        .class_name()
        .eq_ignore_ascii_case("ApplicationFrameWindow");
    let poll_capture =
        |capture: &Capture, until: Instant| -> windows::core::Result<Option<Image>> {
            while Instant::now() < until && !cancel.load(Ordering::Acquire) {
                if let Some(snapshot) = capture.snapshot(&gpu)? {
                    return Ok(Some(Image {
                        gpu: Arc::clone(&gpu),
                        snapshot,
                        rect,
                        placement,
                    }));
                }
                capture.wait_frame(cancel, until);
            }
            Ok(None)
        };
    if !use_monitor {
        match Capture::start(&gpu, window.hwnd()) {
            Ok(capture) => {
                let window_deadline = (Instant::now() + WINDOW_CAPTURE_FALLBACK).min(deadline);
                if let Some(image) = poll_capture(&capture, window_deadline)? {
                    drop(send.send(Ok(Some(image))));
                    drop(capture);
                    return Ok(true);
                }
                drop(capture);
                if cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
                    return Ok(false);
                }
                opentaskbar_core::log::info(
                    "Genie: window capture produced no frame; falling back to monitor crop",
                );
            }
            Err(error) => {
                log_error("window capture; trying monitor capture", &error);
            }
        }
    }
    if !require_foreground {
        // Never crop a background window out of the monitor surface (that would
        // capture whatever foreground window sits on top of it).
        return Ok(false);
    }
    if cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
        return Ok(false);
    }
    let capture = Capture::start_monitor(&gpu, window.hwnd(), rect)?;
    if let Some(image) = poll_capture(&capture, deadline)? {
        drop(send.send(Ok(Some(image))));
        drop(capture);
        return Ok(true);
    }
    Ok(false)
}

/// Smoothstep time curve shared from `opentaskbar_design::tokens`.
use opentaskbar_design::tokens::ease_in_out_f32 as ease_in_out;

fn acquire_overlay(
    pool: &mut Option<PooledOverlay>,
    gpu: &Arc<Gpu>,
    bounds: RECT,
) -> windows::core::Result<Overlay> {
    if let Some(mut pooled) = pool.take()
        && Arc::ptr_eq(&pooled.gpu, gpu)
        && pooled.overlay.reconfigure(gpu, bounds).is_ok()
    {
        return Ok(pooled.overlay);
    }
    Overlay::new(gpu, bounds)
}

fn recycle_overlay(gpu: Arc<Gpu>, overlay: Overlay) -> Option<PooledOverlay> {
    overlay.hide();
    Some(PooledOverlay {
        gpu,
        overlay,
        idle_since: Instant::now(),
    })
}

impl DockState {
    pub(crate) fn finish_show_desktop_for_shutdown(&mut self) {
        self.cancel_pending_show_desktop_snapshot();
        let restoring = self.show_desktop_restoring;
        let pending = if restoring {
            std::mem::take(&mut self.show_desktop_pending)
        } else {
            Vec::new()
        };
        if restoring {
            self.show_desktop_hidden.extend(pending);
            if let Some(current) = self.show_desktop_current {
                self.show_desktop_hidden.push(current);
            }
        }
        if self.show_desktop_current.is_some() {
            self.cancel_genie(true);
        }
        let mut retained = Vec::with_capacity(self.show_desktop_hidden.len());
        for hidden in self.show_desktop_hidden.drain(..) {
            if retained
                .iter()
                .any(|kept: &HiddenWindow| kept.matches(hidden.hwnd, hidden.pid))
            {
                continue;
            }
            if hidden.live() && hidden.minimized() {
                retained.push(hidden);
            }
        }
        self.show_desktop_hidden = retained;
        self.show_desktop_foreground = self.show_desktop_foreground.filter(|&(hwnd, pid)| {
            self.show_desktop_hidden
                .iter()
                .any(|h| h.matches(hwnd, pid))
        });
        self.show_desktop_pending.clear();
        self.show_desktop_current = None;
        self.show_desktop_restoring = false;
    }
    fn genie_enabled(&self) -> bool {
        self.settings.genie_effect
            && self.animations_effective()
            && super::win32::client_area_animations_enabled()
            && !self.is_suspended()
    }

    fn genie_monitor(&self) -> RECT {
        RECT {
            left: self.monitor.left,
            top: self.monitor.top,
            right: self.monitor.right,
            bottom: self.monitor.bottom,
        }
    }

    fn dock_overlay_anchor(&self, target_monitor: RECT) -> usize {
        if target_monitor == self.genie_monitor()
            && !self.target_hidden
            && self.hide_motion.value <= 0.05
        {
            self.hwnd
        } else {
            0
        }
    }

    fn genie_target(&self, index: usize) -> Option<((i32, i32), DockEdge)> {
        let slot = self.slots.get(index)?;
        let (pill_left, pill_top, pill_width, pill_height) = self.live_pill_geometry();
        let pill = (
            pill_left,
            pill_top,
            pill_left + pill_width,
            pill_top + pill_height,
        );
        let edge = effective_edge(&self.settings);
        let axis = layout::axis_for_edge(edge);
        let scroll = self.live_scroll_metrics();
        let center = self.slot_centers(&scroll, false)[index] + slot.slide_x;
        if slot.is_exiting() || center < scroll.vp_left || center > scroll.vp_right {
            return None;
        }
        let icon_size = self.size_profile().icon;
        let (cross_start, cross_end) = axis.cross_span(pill);
        let cross_center = if axis == layout::DockAxis::Vertical {
            (cross_start + cross_end) * 0.5
                + layout::bounce_direction(edge) * self.slot_lift(slot.scale, pill_top, pill_height)
        } else {
            let (_, icon_bottom, _) =
                super::app_icon_vertical_metrics(pill_top, pill_height, icon_size);
            icon_bottom
                - self.slot_lift(slot.scale, pill_top, pill_height)
                - icon_size * slot.scale * 0.5
        };
        let dock_rect = self.dock_screen_rect();
        let (local_x, local_y) = axis.point(center, cross_center);
        let raw_x = dock_rect.0
            + ((local_x * self.dpi).round() + self.dcomp.root_x.get().unwrap_or(0.0)) as i32;
        let raw_y = dock_rect.1
            + ((local_y * self.dpi).round() + self.dcomp.root_y.get().unwrap_or(0.0)) as i32;
        let monitor = self.genie_monitor();
        let auto_hidden = self.target_hidden || self.hide_motion.value > 0.05;
        resolve_genie_target_point(raw_x, raw_y, edge, dock_rect, monitor, auto_hidden)
            .map(|pt| (pt, edge))
    }

    /// Fallback anchor for a window that is not represented by this dock's
    /// slots. This is used by the all-monitor Show Desktop mode when a dock
    /// owns only a monitor-local subset of the running applications.
    fn show_desktop_anchor(&self, hwnd: usize) -> ((i32, i32), DockEdge) {
        if let Some(index) = self.find_slot_index_for_hwnd(hwnd)
            && let Some(anchor) = self.genie_target(index)
        {
            return anchor;
        }
        let edge = effective_edge(&self.settings);
        let (left, top, right, bottom) = self.dock_screen_rect();
        let point = match edge {
            DockEdge::Bottom | DockEdge::Unknown => ((left + right) / 2, top),
            DockEdge::Left => (right, (top + bottom) / 2),
            DockEdge::Right => (left, (top + bottom) / 2),
        };
        (point, edge)
    }

    fn show_desktop_candidates(
        &self,
        target_monitor: usize,
        scope: ShowDesktopScope,
    ) -> Vec<HiddenWindow> {
        // `window_snapshot_previous` is the unfiltered worker result. Using it
        // here keeps the Show Desktop click off the UI-thread EnumWindows /
        // COM/OpenProcess path while still allowing a local or all-monitor
        // filter independent of this dock's slot list.
        // An empty worker result is still a valid fresh snapshot. Only use the
        // startup slot snapshot before the first worker reply; otherwise falling
        // back to `running_windows` would resurrect stale windows on a click.
        let windows: &[tracker::RunningWindow] = if self.last_window_snapshot.is_some() {
            &self.window_snapshot_previous
        } else {
            &self.running_windows
        };
        let target_monitor = if target_monitor == 0 {
            self.monitor.handle
        } else {
            target_monitor
        };
        windows
            .iter()
            .filter(|window| {
                let candidate = Window {
                    hwnd: window.hwnd,
                    pid: window.pid,
                };
                candidate.live()
                    && candidate.visible()
                    && !candidate.minimized()
                    && (!scope.current_desktop_only || tracker::is_on_current_desktop(window.hwnd))
                    && (scope.all_monitors
                        || win32::is_window_on_monitor(window.hwnd, target_monitor))
            })
            .map(|window| HiddenWindow::capture(window.hwnd, window.pid))
            .collect()
    }

    fn show_desktop_monitor_key(&self, target_monitor: usize) -> String {
        let target_monitor = if target_monitor == 0 {
            self.monitor.handle
        } else {
            target_monitor
        };
        self.all_monitors
            .iter()
            .find(|monitor| monitor.handle == target_monitor)
            .map_or_else(
                || self.monitor.settings_id().to_owned(),
                |monitor| monitor.settings_id().to_owned(),
            )
    }

    /// Starts the next window in a Show Desktop Genie batch. A batch uses the
    /// existing single-window engine one transition at a time, which bounds GPU
    /// surfaces and keeps the compositor work identical to ordinary dock clicks.
    fn start_show_desktop_next(&mut self) {
        while let Some(hidden) = self.show_desktop_pending.pop() {
            let window = Window {
                hwnd: hidden.hwnd,
                pid: hidden.pid,
            };
            if !hidden.live() {
                self.show_desktop_hidden
                    .retain(|entry| !entry.matches(hidden.hwnd, hidden.pid));
                continue;
            }
            if self.show_desktop_restoring {
                if !window.minimized() {
                    self.show_desktop_hidden
                        .retain(|entry| !entry.matches(hidden.hwnd, hidden.pid));
                    continue;
                }
            } else if window.minimized() || !window.visible() {
                self.show_desktop_hidden
                    .retain(|entry| !entry.matches(hidden.hwnd, hidden.pid));
                continue;
            }

            let (point, edge) = self.show_desktop_anchor(hidden.hwnd);
            self.show_desktop_current = Some(hidden);
            if !self.show_desktop_restoring {
                self.show_desktop_hidden.push(hidden);
            }
            let started = if self.show_desktop_restoring {
                self.genie_enabled() && self.try_genie(window, point, edge, false, true)
            } else {
                self.genie_enabled() && self.try_genie(window, point, edge, true, false)
            };
            if started && self.genie.is_some() {
                return;
            }
            if !started && self.show_desktop_restoring {
                tracker::activate_window_verified(hidden.hwnd, hidden.pid);
            }
            // No completion frame will arrive for a denied native request.
            // Resolve it here as well as the no-animation path, without retry.
            self.resolve_show_desktop_current(window, !started);
        }
        if self.show_desktop_restoring {
            // The restore batch is complete: every reachable window was
            // handled (failures stayed in `show_desktop_hidden`).
            self.show_desktop_foreground = None;
        }
        self.show_desktop_restoring = false;
        self.show_desktop_current = None;
    }

    /// Completes the current Show Desktop transition after an external state
    /// change. Returns false when another action already owns the transition.
    fn resolve_show_desktop_current(&mut self, window: Window, fallback: bool) -> bool {
        let Some(current) = self
            .show_desktop_current
            .filter(|current| current.matches(window.hwnd, window.pid))
        else {
            return false;
        };
        if fallback && !self.show_desktop_restoring && current.live() {
            // Restores are submitted once by the transition. An asynchronous
            // SW_RESTORE may still report IsIconic here, even after success.
            window.minimize(self.hwnd, self.keyboard_target_hwnd, false);
        }
        settle_hidden_window(
            &mut self.show_desktop_hidden,
            current,
            current.live() && current.minimized(),
        );
        self.show_desktop_current = None;
        true
    }

    /// Completes the current transition and advances the bounded one-window
    /// batch.
    fn finish_show_desktop_current(&mut self, window: Window, fallback: bool) {
        if !self.resolve_show_desktop_current(window, fallback) {
            return;
        }
        self.start_show_desktop_next();
    }

    /// Cancels the current transition without starting another animation. The
    /// windows already hidden by the operation remain in the restore set, so
    /// a later Show Desktop click can finish the interrupted operation.
    fn abort_show_desktop_current(&mut self, window: Window, finish_pending: bool) {
        if !self.resolve_show_desktop_current(window, finish_pending) {
            return;
        }
        if self.show_desktop_restoring {
            self.show_desktop_hidden
                .append(&mut self.show_desktop_pending);
        } else {
            self.show_desktop_pending.clear();
        }
        self.show_desktop_restoring = false;
    }

    fn adopt_show_desktop_restore_state(&mut self, target_monitor: usize, scope: ShowDesktopScope) {
        if !self.show_desktop_hidden.is_empty() || !self.show_desktop_pending.is_empty() {
            return;
        }
        let monitor_key = self.show_desktop_monitor_key(target_monitor);
        let Some(state) = super::genie::take_show_desktop_restore_state(
            &monitor_key,
            scope.all_monitors,
            !self.is_secondary,
            scope.all_monitors,
        ) else {
            return;
        };
        self.show_desktop_restore_monitor_key = state.monitor_key;
        self.show_desktop_restore_all_monitors = state.all_monitors;
        self.show_desktop_hidden = state.windows;
        self.show_desktop_foreground = state.foreground;
    }

    fn stash_show_desktop_restore_state(&mut self) {
        if self.show_desktop_hidden.is_empty() {
            return;
        }
        super::genie::preserve_show_desktop_restore_state(
            &self.show_desktop_restore_monitor_key,
            self.show_desktop_restore_all_monitors,
            &self.show_desktop_hidden,
            self.show_desktop_foreground,
        );
        self.show_desktop_hidden.clear();
        self.show_desktop_pending.clear();
        self.show_desktop_current = None;
        self.show_desktop_restoring = false;
        self.show_desktop_foreground = None;
    }

    pub(crate) fn cancel_pending_show_desktop_snapshot(&mut self) {
        self.show_desktop_snapshot_pending = None;
        self.show_desktop_snapshot_force_refresh = false;
    }

    fn queue_show_desktop_snapshot(&mut self, target_monitor: usize, scope: ShowDesktopScope) {
        self.show_desktop_snapshot_pending = Some(ShowDesktopRequest {
            monitor: target_monitor,
            scope,
        });
        if self.window_snapshot_in_flight {
            // The current reply may have been captured before the click. Keep
            // it for slot reconciliation, then force one fresh worker pass.
            self.show_desktop_snapshot_force_refresh = true;
            self.window_snapshot_dirty = true;
            return;
        }
        self.show_desktop_snapshot_force_refresh = false;
        if !self.request_window_snapshot(true) {
            self.cancel_pending_show_desktop_snapshot();
            opentaskbar_core::log::warn(
                "Show Desktop skipped because a fresh window snapshot could not be queued",
            );
        }
    }

    pub(crate) fn start_pending_show_desktop_after_snapshot(&mut self) {
        if self.show_desktop_snapshot_pending.is_none() {
            return;
        }
        if self.is_suspended()
            || self.light_strip
            || self.show_desktop_restoring
            || self.show_desktop_current.is_some()
            || self.genie.is_some()
            || self.window_snapshot_in_flight
            || self.show_desktop_snapshot_force_refresh
        {
            if self.is_suspended() || self.light_strip || self.genie.is_some() {
                self.cancel_pending_show_desktop_snapshot();
            }
            return;
        }
        let Some(request) = self.show_desktop_snapshot_pending.take() else {
            return;
        };
        self.start_show_desktop_minimize(request.monitor, request.scope);
    }

    fn start_show_desktop_minimize(&mut self, target_monitor: usize, scope: ShowDesktopScope) {
        self.show_desktop_restore_monitor_key = self.show_desktop_monitor_key(target_monitor);
        self.show_desktop_restore_all_monitors = scope.all_monitors;
        self.show_desktop_pending = self.show_desktop_candidates(target_monitor, scope);
        self.show_desktop_hidden.clear();
        self.show_desktop_restoring = false;
        self.show_desktop_foreground = foreground_window_identity();
        self.start_show_desktop_next();
    }

    /// Toggles Show Desktop on the clicked monitor. The default mode only
    /// affects windows assigned to that monitor. All-monitor mode is owned by
    /// the main dock so a click on either dock shares one restore set.
    pub(crate) fn toggle_show_desktop(&mut self) {
        self.toggle_show_desktop_for_monitor(0);
    }

    pub(crate) fn toggle_show_desktop_for_monitor(&mut self, target_monitor: usize) {
        let scope = ShowDesktopScope::for_dock(&self.settings);
        self.toggle_show_desktop_scoped(target_monitor, scope);
    }

    /// `Win+D`: always monitor-local and limited to the current virtual
    /// desktop, independent of the dock button's all-monitor option.
    pub(crate) fn toggle_show_desktop_from_shortcut(&mut self, target_monitor: usize) {
        // A light strip has no engine of its own; it forwards to the main dock.
        // Keep the shortcut scope there instead of replaying the dock-button
        // message, which would apply the all-monitor / cross-desktop settings.
        if self.is_secondary && self.light_strip {
            let target = if target_monitor == 0 {
                self.monitor.handle
            } else {
                target_monitor
            };
            if !super::run::post_show_desktop_shortcut_to_main(target, self.hwnd) {
                opentaskbar_core::log::warn(
                    "Could not route the light-strip Win+D Show Desktop to the main dock",
                );
            }
            return;
        }
        self.toggle_show_desktop_scoped(target_monitor, ShowDesktopScope::shortcut());
    }

    /// Restores every outstanding session when `Win+D` stops being intercepted
    /// (the mode switched back to the Windows default). Native Show Desktop
    /// does not know about the windows this engine minimized, so leaving them
    /// hidden would strand them behind a shortcut that can no longer restore
    /// them.
    pub(crate) fn restore_show_desktop_after_mode_change(&mut self) {
        // Settles the in-flight animation: a minimizing window finishes
        // minimizing into the hidden set, a restoring one goes back to it.
        self.cancel_genie(true);
        let hidden = std::mem::take(&mut self.show_desktop_hidden);
        self.show_desktop_pending.clear();
        self.show_desktop_current = None;
        self.show_desktop_restoring = false;
        self.show_desktop_foreground = None;
        for window in hidden {
            release_hidden_window(window);
        }
        release_stashed_show_desktop_states();
    }

    fn toggle_show_desktop_scoped(&mut self, target_monitor: usize, scope: ShowDesktopScope) {
        if self.is_suspended() {
            return;
        }
        let routed_target = if target_monitor == 0 {
            self.monitor.handle
        } else {
            target_monitor
        };
        if self.is_secondary && self.light_strip {
            let target = if scope.all_monitors { 0 } else { routed_target };
            if !super::run::post_show_desktop_to_main(target) {
                opentaskbar_core::log::warn(
                    "Could not route the light-strip Show Desktop click to the main dock",
                );
            }
            return;
        }
        if scope.all_monitors && self.is_secondary {
            if !super::run::post_show_desktop_to_main(0) {
                opentaskbar_core::log::warn("Could not route Show Desktop to the main dock");
            }
            return;
        }
        if self.light_strip {
            return;
        }
        if self.show_desktop_restoring {
            return;
        }
        if self.show_desktop_snapshot_pending.is_some() {
            // A second click while the fresh worker pass is pending cancels
            // that click instead of replaying Show Desktop after the reply.
            self.cancel_pending_show_desktop_snapshot();
            return;
        }
        supersede_activation();
        self.cancel_genie(true);
        self.show_desktop_hidden.retain(|hidden| {
            hidden.live()
                && hidden.minimized()
                && (!scope.current_desktop_only || tracker::is_on_current_desktop(hidden.hwnd))
        });
        let target_key = self.show_desktop_monitor_key(target_monitor);
        let current_matches_target = !self.show_desktop_hidden.is_empty()
            && (self.show_desktop_restore_monitor_key == target_key
                || (self.show_desktop_restore_all_monitors && scope.all_monitors));
        if !self.show_desktop_hidden.is_empty() && !current_matches_target {
            self.stash_show_desktop_restore_state();
        }
        self.adopt_show_desktop_restore_state(target_monitor, scope);
        if !self.show_desktop_hidden.is_empty() || !self.show_desktop_pending.is_empty() {
            self.show_desktop_pending = std::mem::take(&mut self.show_desktop_hidden);
            self.show_desktop_restoring = true;
            // `pop()` restores from the end: the window that was foreground
            // before the operation goes first so it is restored last and takes
            // the foreground back without activating every other window after it.
            if let Some(foreground) = self.show_desktop_foreground
                && let Some(index) = self
                    .show_desktop_pending
                    .iter()
                    .position(|hidden| hidden.matches(foreground.0, foreground.1))
            {
                let hidden = self.show_desktop_pending.remove(index);
                self.show_desktop_pending.insert(0, hidden);
            }
            self.start_show_desktop_next();
            return;
        }

        self.queue_show_desktop_snapshot(target_monitor, scope);
    }

    fn resolve_window_bounds_and_monitor(&self, window: Window) -> Option<(RECT, RECT)> {
        let bounds = window.bounds()?;
        let dock_mon = self.genie_monitor();
        if let Some((clamped, _)) = clamp_window_rect_to_monitor(bounds, dock_mon) {
            return Some((clamped, dock_mon));
        }
        // Single-dock multi-monitor support: animate windows residing on a
        // secondary monitor using that monitor's own bounds and projected target.
        let (win_mon, _) = monitor_rects_for_hwnd(window.hwnd())?;
        let (clamped, _) = clamp_window_rect_to_monitor(bounds, win_mon)?;
        Some((clamped, win_mon))
    }

    fn resolve_target_for_monitor(
        &self,
        window_monitor: RECT,
        dock_point: (i32, i32),
        edge: DockEdge,
    ) -> ((i32, i32), f32, usize) {
        let dock_mon = self.genie_monitor();
        if window_monitor == dock_mon {
            (dock_point, self.dpi, self.dock_overlay_anchor(dock_mon))
        } else {
            let projected = project_target_to_monitor(dock_point, edge, dock_mon, window_monitor);
            let dpi = self
                .all_monitors
                .iter()
                .find(|m| {
                    m.left == window_monitor.left
                        && m.top == window_monitor.top
                        && m.right == window_monitor.right
                        && m.bottom == window_monitor.bottom
                })
                .map_or(self.dpi, |m| m.dpi_scale);
            (projected, dpi, 0)
        }
    }

    fn record_restored_foreground(&mut self, hwnd: usize) {
        if !verified_restore(hwnd, self.hwnd, foreground_for_target(hwnd)) {
            return;
        }
        self.keyboard_target_hwnd = hwnd;
        if !super::dynamic_island::is_modal_flyout_active() {
            self.widget_runtime.set_keyboard_target_hwnd(hwnd);
        }
    }

    pub(super) fn cancel_genie(&mut self, finish_pending: bool) {
        self.cancel_pending_show_desktop_snapshot();
        self.cancel_genie_internal(finish_pending, false);
    }

    fn cancel_genie_and_continue_show_desktop(&mut self, finish_pending: bool) {
        self.cancel_genie_internal(finish_pending, true);
    }

    fn cancel_genie_internal(&mut self, finish_pending: bool, continue_show_desktop: bool) {
        if let Some(mut transition) = self.genie.take() {
            let transition_window = transition.window;
            if finish_pending {
                let pending = transition.stage.pending_restore().copied();
                match transition.stage {
                    Stage::Capturing {
                        dock_hwnd,
                        last_foreground,
                        require_foreground,
                        close_after,
                        ..
                    } => {
                        capture_fallback(
                            transition.window,
                            close_after,
                            dock_hwnd,
                            last_foreground,
                            require_foreground,
                        );
                    }
                    Stage::AwaitingActivation { visual, .. } => {
                        log_awaiting_activation_cancel(self.hwnd, visual, finish_pending);
                    }
                    Stage::CapturingRestore { .. } => {}
                    Stage::AwaitingClose {
                        image,
                        overlay,
                        _suppression,
                        ..
                    }
                    | Stage::Closing {
                        image,
                        overlay,
                        _suppression,
                        ..
                    } => {
                        self.genie_overlay = recycle_overlay(image.gpu, overlay);
                        drop(_suppression);
                    }
                    Stage::Restoring {
                        image,
                        overlay,
                        _suppression,
                        ..
                    }
                    | Stage::Minimizing {
                        image,
                        overlay,
                        _suppression,
                        ..
                    } => {
                        self.genie_overlay = recycle_overlay(image.gpu, overlay);
                        drop(_suppression);
                    }
                    Stage::CompletingRestore {
                        gpu,
                        overlay,
                        _suppression,
                        ..
                    } => {
                        self.genie_overlay = recycle_overlay(gpu, overlay);
                        drop(_suppression);
                        if transition.window.live() && !transition.window.minimized() {
                            self.record_restored_foreground(transition.window.hwnd);
                        }
                    }
                }
                // Only a still-current click can finish early after a settings
                // or display change. Interrupted Win+D batches retain their
                // hidden windows for the next restore or shutdown.
                if let Some(request) = pending
                    && (!self.show_desktop_restoring || continue_show_desktop)
                    && !self.session_locked
                    && !self.display_off
                    && self.restore_natively(
                        transition_window,
                        request,
                        continue_show_desktop && self.genie_enabled(),
                    )
                {
                    return;
                }
            } else {
                match transition.stage {
                    Stage::AwaitingClose {
                        image,
                        overlay,
                        _suppression,
                        ..
                    }
                    | Stage::Closing {
                        image,
                        overlay,
                        _suppression,
                        ..
                    }
                    | Stage::Minimizing {
                        image,
                        overlay,
                        _suppression,
                        ..
                    }
                    | Stage::Restoring {
                        image,
                        overlay,
                        _suppression,
                        ..
                    } => {
                        self.genie_overlay = recycle_overlay(image.gpu, overlay);
                        drop(_suppression);
                    }
                    Stage::CompletingRestore {
                        gpu,
                        overlay,
                        _suppression,
                        ..
                    } => {
                        self.genie_overlay = recycle_overlay(gpu, overlay);
                        drop(_suppression);
                    }
                    Stage::AwaitingActivation { visual, .. } => {
                        log_awaiting_activation_cancel(self.hwnd, visual, finish_pending);
                    }
                    Stage::Capturing { .. } | Stage::CapturingRestore { .. } => {}
                }
            }
            if self.show_desktop_current.is_some_and(|current| {
                current.matches(transition_window.hwnd, transition_window.pid)
            }) {
                if continue_show_desktop {
                    self.finish_show_desktop_current(transition_window, finish_pending);
                } else {
                    self.abort_show_desktop_current(transition_window, finish_pending);
                }
            }
        }
    }

    /// Frees minimize snapshots whose TTL passed. Each one holds a full-window
    /// D3D11 texture (tens of MB at 4K), which otherwise stayed allocated until a
    /// later capture happened to evict it. Also drops the pooled overlay once it
    /// has been idle long enough, giving back its 3-buffer swap chain.
    pub(crate) fn evict_expired_genie_snapshots(&mut self, now: Instant) {
        shared_cache_evict_expired(now);
        if self.genie.is_none()
            && self.genie_overlay.as_ref().is_some_and(|pooled| {
                now.saturating_duration_since(pooled.idle_since) >= OVERLAY_IDLE_LIMIT
            })
        {
            self.genie_overlay = None;
        }
    }

    /// Releases every cached snapshot and pooled overlay right away once Genie
    /// is turned off.
    pub(crate) fn release_genie_snapshots_if_disabled(&mut self) {
        if !genie_wanted(&self.settings) {
            clear_shared_cache();
            self.genie_overlay = None;
        }
    }

    pub(super) fn forget_genie_window(&mut self, hwnd: usize) {
        if self.genie.as_ref().is_some_and(|transition| {
            transition.window.hwnd == hwnd
                && !should_preserve_genie_on_window_destroyed(transition.stage.kind())
        }) {
            self.cancel_genie(false);
        }
        shared_cache_forget_hwnd(hwnd);
    }

    /// Captures a background snapshot when an external action (`-`, `Win+Down`,
    /// `Win+M`, `Win+D`) starts minimizing a window so restoring it from the
    /// dock animates immediately from `SHARED_CACHE`.
    pub(crate) fn capture_external_minimize_snapshot(&self, hwnd: usize) {
        if hwnd == 0 || !self.genie_enabled() || is_own_process_window(hwnd) {
            return;
        }
        if self
            .genie
            .as_ref()
            .is_some_and(|transition| transition.window.hwnd == hwnd)
        {
            return;
        }
        let mut pid = 0u32;
        // SAFETY: Win32 validates the HWND and writes the owning PID.
        let thread = unsafe { GetWindowThreadProcessId(hwnd as _, &raw mut pid) };
        if thread == 0 || pid == 0 {
            return;
        }
        let window = Window { hwnd, pid };
        if !window.live() || !window.visible() || window.cloaked() || window.capture_excluded() {
            return;
        }
        let Some(placement) = window.placement() else {
            return;
        };
        let (rect, monitor) = if let Some(pair) = self.resolve_window_bounds_and_monitor(window) {
            pair
        } else if let Some(pair) =
            estimated_restore_rect_and_monitor(placement, self.genie_monitor())
        {
            pair
        } else {
            return;
        };
        let Some(gpu) = renderer() else {
            return;
        };
        let Some(permit) = try_acquire_capture_slot() else {
            return;
        };
        let deadline = Instant::now() + RESTORE_CAPTURE_LIMIT;
        drop(
            std::thread::Builder::new()
                .name("genie-external-snapshot".into())
                .spawn(move || {
                    let _permit = permit;
                    // SAFETY: this thread owns its COM apartment and balances init.
                    let apartment = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() };
                    let initialized = apartment.is_ok();
                    if apartment.is_ok() {
                        let cancel = AtomicBool::new(false);
                        let captured = if !window.minimized() {
                            Capture::start(&gpu, window.hwnd())
                                .ok()
                                .and_then(|capture| {
                                    let window_deadline =
                                        (Instant::now() + Duration::from_millis(90)).min(deadline);
                                    while Instant::now() < window_deadline {
                                        if let Ok(Some(snapshot)) = capture.snapshot(&gpu) {
                                            return Some(snapshot);
                                        }
                                        capture.wait_frame(&cancel, window_deadline);
                                    }
                                    None
                                })
                        } else {
                            None
                        };
                        let snapshot = captured.or_else(|| {
                            gpu::capture_window_thumbnail(&gpu, window.hwnd(), &cancel, deadline)
                                .ok()
                                .flatten()
                        });
                        if let Some(snapshot) = snapshot {
                            let image = Image {
                                gpu: Arc::clone(&gpu),
                                snapshot,
                                rect,
                                placement,
                            };
                            shared_cache_insert(
                                window,
                                monitor,
                                image,
                                Instant::now() + SNAPSHOT_LIFETIME,
                            );
                        }
                    }
                    if initialized {
                        // SAFETY: balances CoInitializeEx on this same thread.
                        unsafe { CoUninitialize() };
                    }
                }),
        );
    }

    /// Picks the next window for a multi-window group using the same cycle order
    /// as `tracker::cycle_windows`, and uses Genie when that target is minimized.
    pub(crate) fn cycle_dock_windows_with_genie(
        &mut self,
        index: usize,
        windows: &[(usize, u32)],
        forward: bool,
    ) -> bool {
        let live: Vec<(usize, u32)> = windows
            .iter()
            .copied()
            .filter(|&(hwnd, pid)| {
                let w = Window { hwnd, pid };
                w.live() && w.visible()
            })
            .collect();
        if live.is_empty() {
            return false;
        }
        let fg = foreground_hwnd();
        let next = match live.iter().position(|&(h, _)| h == fg) {
            Some(pos) => {
                if forward {
                    live[(pos + 1) % live.len()]
                } else {
                    live[(pos + live.len() - 1) % live.len()]
                }
            }
            None => live[0],
        };
        self.activate_window_with_genie(next.0, next.1, Some(index))
    }

    /// Activates a specific minimized or background window with Genie
    /// without toggle-minimizing an already-foreground window.
    pub(crate) fn activate_window_with_genie(
        &mut self,
        hwnd: usize,
        pid: u32,
        slot_index: Option<usize>,
    ) -> bool {
        supersede_activation();
        super::alt_tab_3d::cancel_pending_visual();
        let window = Window { hwnd, pid };
        if !window.live() {
            return false;
        }
        if self.genie_enabled()
            && let Some(idx) = slot_index.or_else(|| self.find_slot_index_for_hwnd(hwnd))
            && let Some((point, edge)) = self.genie_target(idx)
            && self.try_genie(window, point, edge, false, true)
        {
            return true;
        }
        self.cancel_genie(true);
        let result = super::tracker::activate_window_verified(hwnd, pid);
        if result == tracker::Activation::Foreground {
            self.record_restored_foreground(hwnd);
        }
        self.note_external_foreground();
        true
    }

    /// Activates or toggles a specific window with Genie (restores if minimized,
    /// minimizes if foreground, activates if visible background).
    pub(crate) fn activate_or_toggle_window_with_genie(
        &mut self,
        hwnd: usize,
        pid: u32,
        slot_index: Option<usize>,
    ) -> bool {
        supersede_activation();
        super::alt_tab_3d::cancel_pending_visual();
        let idx = slot_index.or_else(|| self.find_slot_index_for_hwnd(hwnd));
        if let Some(idx) = idx {
            return self.activate_dock_windows(idx, &[(hwnd, pid)]);
        }
        self.cancel_genie(true);
        let handled =
            super::tracker::activate_or_toggle_verified(&[(hwnd, pid)], self.keyboard_target_hwnd);
        self.note_external_foreground();
        handled
    }

    /// Explicitly minimizes a specific window using Genie when possible (e.g.
    /// from the dock right-click context menu).
    pub(crate) fn minimize_window_with_genie(
        &mut self,
        hwnd: usize,
        pid: u32,
        slot_index: Option<usize>,
    ) -> bool {
        supersede_activation();
        super::alt_tab_3d::cancel_pending_visual();
        let window = Window { hwnd, pid };
        if !window.live() {
            return false;
        }
        if window.minimized() {
            return true;
        }
        if self.genie_enabled()
            && let Some(idx) = slot_index.or_else(|| self.find_slot_index_for_hwnd(hwnd))
            && let Some((point, edge)) = self.genie_target(idx)
            && self.try_genie(window, point, edge, true, false)
        {
            return true;
        }
        self.cancel_genie(true);
        window.minimize(self.hwnd, self.keyboard_target_hwnd, false);
        true
    }

    /// Explicitly restores a specific window using Genie when minimized (e.g.
    /// from the dock right-click context menu).
    pub(crate) fn restore_window_with_genie(
        &mut self,
        hwnd: usize,
        pid: u32,
        slot_index: Option<usize>,
    ) -> bool {
        self.activate_window_with_genie(hwnd, pid, slot_index)
    }

    /// Closes a specific window with Genie if possible; returns `false` when
    /// the caller should perform a direct native close.
    pub(crate) fn close_window_with_genie(
        &mut self,
        hwnd: usize,
        pid: u32,
        slot_index: Option<usize>,
    ) -> bool {
        let Some(idx) = slot_index.or_else(|| self.find_slot_index_for_hwnd(hwnd)) else {
            return false;
        };
        self.close_dock_window(idx, hwnd, pid)
    }

    pub(super) fn activate_dock_windows(&mut self, index: usize, windows: &[(usize, u32)]) -> bool {
        supersede_activation();
        super::alt_tab_3d::cancel_pending_visual();
        use super::tracker::WindowIntent;
        if windows.is_empty() && self.activate_existing_on_other_monitor(index) {
            return true;
        }
        let Some(intent) =
            super::tracker::resolve_window_intent(windows, self.keyboard_target_hwnd)
        else {
            return false;
        };
        let (hwnd, pid, minimize) = match intent {
            WindowIntent::Activate { hwnd, pid } => (hwnd, pid, false),
            WindowIntent::Minimize { hwnd, pid } => (hwnd, pid, true),
        };
        if self.genie_enabled()
            && let Some((point, edge)) = self.genie_target(index)
            && self.try_genie_intent(
                Window { hwnd, pid },
                point,
                edge,
                true,
                true,
                Some(minimize),
            )
        {
            return true;
        }
        // Do not resolve the group again after cancelling an animation.
        self.cancel_genie(true);
        let handled = super::tracker::execute_window_intent(intent);
        self.note_external_foreground();
        handled
    }

    /// Genie close for a single dock window (middle-click close, hover preview
    /// close, and the context-menu Close action). Returns false when no usable
    /// snapshot path exists or the window is already minimized, in which case
    /// the caller closes natively without flashing an overlay.
    pub(super) fn close_dock_window(&mut self, index: usize, hwnd: usize, pid: u32) -> bool {
        supersede_activation();
        if !self.genie_enabled() {
            return false;
        }
        let Some((dock_point, edge)) = self.genie_target(index) else {
            return false;
        };
        let window = Window { hwnd, pid };
        if !window.live() {
            return false;
        }
        let now = Instant::now();
        // Only swallow duplicate clicks while a *close* Genie is already running
        // for this window; an active minimize/restore must cancel so Close works.
        if let Some(transition) = &self.genie
            && transition.window == window
            && matches!(
                transition.stage,
                Stage::AwaitingClose { .. } | Stage::Closing { .. }
            )
            && now.duration_since(transition.started) < TRANSITION_TIMEOUT
        {
            return true;
        }
        if let Some(transition) = &self.genie {
            let different_window = transition.window != window;
            self.cancel_genie(different_window);
        }
        // Already-minimized windows close directly without flashing a fullscreen
        // overlay on screen.
        if window.minimized() {
            shared_cache_forget_hwnd(hwnd);
            return false;
        }
        let dock_hwnd = self.hwnd;
        let dock_monitor = self.genie_monitor();
        // Visible-window capture only makes sense for the foreground window
        // (occluded captures would animate a stale frame).
        if !window.foreground_for_toggle(dock_hwnd, self.keyboard_target_hwnd) {
            opentaskbar_core::log::debug(format!(
                "Genie: close skipped for background window {hwnd:#x}"
            ));
            return false;
        }
        if window.cloaked() || window.capture_excluded() {
            genie_abort_log("close", "cloaked-or-excluded", window);
            return false;
        }
        let Some((rect, monitor)) = self.resolve_window_bounds_and_monitor(window) else {
            genie_abort_log("close", "bounds-unavailable", window);
            return false;
        };
        let (point, dpi, dock_anchor) = self.resolve_target_for_monitor(monitor, dock_point, edge);
        let geometry = Geometry {
            rect,
            point,
            edge,
            dpi,
        };
        let deadline = now + PREPARE_LIMIT;
        let Some((result, cancel)) =
            start_capture(window, rect, dock_hwnd, window.hwnd, true, deadline)
        else {
            genie_abort_log("close", "capture-start-failed", window);
            return false;
        };
        self.genie = Some(Transition {
            window,
            monitor,
            dock_monitor,
            stage: Stage::Capturing {
                result,
                _cancel: cancel,
                geometry,
                deadline,
                dock_hwnd,
                dock_anchor,
                last_foreground: window.hwnd,
                require_foreground: true,
                close_after: true,
            },
            started: now,
        });
        opentaskbar_core::log::event(
            "GenieStart",
            &[
                ("direction", "close".to_owned()),
                ("hwnd", format!("{:#x}", window.hwnd)),
                ("pid", window.pid.to_string()),
            ],
        );
        self.last_frame.get_or_insert(now);
        self.set_animating(true);
        true
    }

    fn try_genie(
        &mut self,
        window: Window,
        dock_point: (i32, i32),
        edge: DockEdge,
        allow_minimize: bool,
        require_foreground_for_minimize: bool,
    ) -> bool {
        self.try_genie_intent(
            window,
            dock_point,
            edge,
            allow_minimize,
            require_foreground_for_minimize,
            None,
        )
    }

    fn try_genie_intent(
        &mut self,
        window: Window,
        dock_point: (i32, i32),
        edge: DockEdge,
        allow_minimize: bool,
        require_foreground_for_minimize: bool,
        resolved_minimize: Option<bool>,
    ) -> bool {
        let now = Instant::now();
        let minimized = window.minimized();
        let dock_hwnd = self.hwnd;
        let last_foreground = self.keyboard_target_hwnd;
        let action = match resolved_minimize {
            Some(true) => GenieAction::Minimize,
            Some(false) => {
                if minimized {
                    GenieAction::Restore
                } else {
                    GenieAction::Switch
                }
            }
            None => GenieAction::toggle(
                minimized,
                !require_foreground_for_minimize
                    || (!minimized && window.foreground_for_toggle(dock_hwnd, last_foreground)),
            ),
        };
        if action == GenieAction::Minimize && !allow_minimize {
            return false;
        }
        // Compare the new resolved action with the *existing* animation before
        // coalescing it. A background Activate after an in-flight Minimize must
        // supersede that Minimize, even if the target is not yet IsIconic.
        if let Some(transition) = &mut self.genie
            && transition.window == window
            && now.duration_since(transition.started) < TRANSITION_TIMEOUT
        {
            match &mut transition.stage {
                Stage::AwaitingActivation {
                    visual: ActivationVisual { generation, .. },
                    ..
                }
                | Stage::CompletingRestore { generation, .. }
                    if action == GenieAction::Restore =>
                {
                    *generation = ACTIVATION_GENERATION.load(Ordering::Acquire);
                    return true;
                }
                Stage::Capturing {
                    close_after: false, ..
                }
                | Stage::Minimizing { .. }
                    if action == GenieAction::Minimize && !minimized =>
                {
                    return true;
                }
                Stage::CapturingRestore { request, .. } | Stage::Restoring { request, .. }
                    if action == GenieAction::Restore =>
                {
                    // A second click on this same minimized window renews the
                    // request without restarting its animation.
                    *request = PendingRestore::new(
                        window,
                        dock_hwnd,
                        last_foreground,
                        request.ignored_foreground,
                    );
                    return true;
                }
                _ => {}
            }
        }
        // Track any previously-minimizing window we are about to finish via
        // `cancel_genie(true)` so its async `SW_MINIMIZE` focus transfer is
        // never misread by `Stage::Restoring` as a user app-switch interrupt.
        let ignored_foreground = self
            .genie
            .as_ref()
            .filter(|transition| {
                transition.window != window
                    && matches!(
                        transition.stage,
                        Stage::Capturing {
                            close_after: false,
                            ..
                        } | Stage::Minimizing { .. }
                    )
            })
            .map_or(0, |transition| transition.window.hwnd);
        if let Some(transition) = &self.genie {
            let different_window = transition.window != window;
            self.cancel_genie(different_window);
        }
        if action == GenieAction::Restore {
            let request =
                PendingRestore::new(window, dock_hwnd, last_foreground, ignored_foreground);
            if !window.live() || !window.minimized() {
                return true;
            }
            if !self.begin_genie_visual(window, dock_point, edge, VisualIntent::Restore(request)) {
                self.restore_natively(window, request, true);
            }
            return true;
        }
        if action == GenieAction::Switch {
            self.submit_native_activation(window, ignored_foreground, None);
            // Never turn denial or a disappearing target into a second native request.
            return true;
        }
        self.begin_genie_visual(
            window,
            dock_point,
            edge,
            VisualIntent::Minimize {
                require_foreground: require_foreground_for_minimize,
            },
        )
    }

    /// Returns true when the batch must pause (waiting for foreground), or
    /// stop (superseded). Without an active frame loop, do not start a wait.
    fn restore_natively(
        &mut self,
        window: Window,
        mut request: PendingRestore,
        wait: bool,
    ) -> bool {
        if !request.current(window) {
            self.abort_show_desktop_current(window, false);
            return true;
        }
        if wait {
            self.submit_native_activation(
                window,
                request.ignored_foreground,
                Some(request.foreground),
            );
            self.genie.is_some()
        } else {
            tracker::activate_window_verified(window.hwnd, window.pid);
            false
        }
    }

    /// An accepted SW_RESTORE can be asynchronous. Wait before starting
    /// another restore so that the previous foreground change cannot cancel it.
    fn submit_native_activation(
        &mut self,
        window: Window,
        ignored_foreground: usize,
        baseline: Option<usize>,
    ) {
        let (mut visual, result) = ActivationVisual::submit(window.hwnd, window.pid);
        if let Some(previous) = baseline {
            visual.previous = previous;
        }
        if matches!(
            result,
            tracker::Activation::Requested | tracker::Activation::Foreground
        ) {
            self.await_activation(visual, ignored_foreground);
        }
    }

    pub(super) fn animate_activated_window(&mut self, visual: ActivationVisual) {
        let window = visual.window;
        let reason = if !self.genie_enabled() {
            Some("disabled")
        } else if visual.generation != ACTIVATION_GENERATION.load(Ordering::Acquire) {
            Some("superseded")
        } else if !window.live() {
            Some("stale")
        } else if visual.requested.elapsed() >= RESTORE_CAPTURE_LIMIT {
            Some("expired")
        } else if self
            .genie
            .as_ref()
            .is_some_and(|current| current.started > visual.requested)
        {
            Some("superseded")
        } else {
            None
        };
        if let Some(reason) = reason {
            // A rejected visual must not leave its own pending activation stage
            // behind - but a newer visual's stage must survive: rejecting an
            // older one is exactly the "superseded" case.
            self.cancel_awaiting_activation_for(visual.requested);
            if visual.trace != 0 {
                let mut fields = trace::foreground_fields();
                fields.push(("dock", trace::hex(self.hwnd)));
                fields.push(("target", trace::hex(window.hwnd)));
                fields.push(("reason", reason.to_owned()));
                trace::gesture_event(visual.trace, "genie-rejected", &fields);
            }
            return;
        }
        self.cancel_genie(false);
        // Alt+Tab already handed the real window to the foreground. Do not
        // replay a restore over it, even if the window used to be minimized.
        self.await_activation(visual, 0);
    }

    fn await_activation(&mut self, visual: ActivationVisual, ignored_foreground: usize) {
        let dock_monitor = self.genie_monitor();
        if visual.trace != 0 {
            let mut fields = trace::foreground_fields();
            fields.extend(trace::window_fields(visual.window.hwnd));
            fields.push(("dock", trace::hex(self.hwnd)));
            fields.push(("dock_mon", trace::hex(trace::monitor_of(self.hwnd))));
            fields.push(("target", trace::hex(visual.window.hwnd)));
            fields.push(("target_pid", visual.window.pid.to_string()));
            fields.push(("ignored", trace::hex(ignored_foreground)));
            trace::gesture_event(visual.trace, "genie-await", &fields);
        }
        self.genie = Some(Transition {
            window: visual.window,
            monitor: dock_monitor,
            dock_monitor,
            started: visual.requested,
            stage: Stage::AwaitingActivation {
                visual,
                ignored_foreground,
            },
        });
        self.last_frame.get_or_insert(visual.requested);
        self.set_animating(true);
    }

    /// Drops the `AwaitingActivation` (and its show-desktop bookkeeping) only
    /// when it belongs to the rejected visual `requested`; a newer pending
    /// activation must not be cancelled by an older visual's rejection.
    fn cancel_awaiting_activation_for(&mut self, requested: Instant) {
        if self.genie.as_ref().is_some_and(|transition| {
            transition.started == requested
                && matches!(transition.stage, Stage::AwaitingActivation { .. })
        }) {
            self.cancel_genie(false);
        }
    }

    pub(super) fn on_genie_activation_event(&mut self) {
        let awaiting = self
            .genie
            .as_ref()
            .and_then(|transition| match &transition.stage {
                Stage::AwaitingActivation { visual, .. } => Some(visual.trace),
                _ => None,
            });
        if let Some(trace_id) = awaiting {
            if trace_id != 0 {
                let mut fields = trace::foreground_fields();
                fields.push(("dock", trace::hex(self.hwnd)));
                trace::gesture_event(trace_id, "genie-foreground-tick", &fields);
            }
            self.tick_genie();
        }
    }

    fn begin_genie_visual(
        &mut self,
        window: Window,
        dock_point: (i32, i32),
        edge: DockEdge,
        intent: VisualIntent,
    ) -> bool {
        let now = Instant::now();
        let dock_monitor = self.genie_monitor();
        let dock_hwnd = self.hwnd;
        // Retry a failed GPU init, throttled by the renderer itself.
        update_renderer(&self.settings);
        let (monitor, stage) = if let VisualIntent::Restore(request) = intent {
            if window.capture_excluded() || window.cloaked() {
                genie_abort_log("restore", "capture-excluded", window);
                return false;
            }
            let Some(current_placement) = window.placement() else {
                genie_abort_log("restore", "placement-unavailable", window);
                return false;
            };
            // The iconic HWND can be parked off-screen. Use its restore
            // placement for both the target monitor and the cache key.
            let Some((est_rect, target_monitor)) =
                estimated_restore_rect_and_monitor(current_placement, dock_monitor)
            else {
                return false;
            };
            let (point, dpi, dock_anchor) =
                self.resolve_target_for_monitor(target_monitor, dock_point, edge);
            let cached = shared_cache_get(window, target_monitor, now)
                .filter(|img| placement_matches_for_restore(img.placement, current_placement));
            if let Some(image) = cached {
                let geometry = Geometry {
                    rect: image.rect,
                    point,
                    edge,
                    dpi,
                };
                match request.begin(
                    window,
                    image,
                    geometry,
                    dock_anchor,
                    &mut self.genie_overlay,
                ) {
                    Ok(Some(stage)) => (target_monitor, stage),
                    Ok(None) => return false,
                    Err(error) => {
                        log_error("preparing restore", &error);
                        if is_device_lost_error(&error) {
                            self.handle_device_lost();
                        }
                        return false;
                    }
                }
            } else {
                // Capture only the target surface, even when other windows cover it.
                let geometry = Geometry {
                    rect: est_rect,
                    point,
                    edge,
                    dpi,
                };
                let deadline = now + RESTORE_CAPTURE_LIMIT;
                let Some((result, cancel)) =
                    start_restore_thumbnail_capture(window, est_rect, current_placement, deadline)
                else {
                    opentaskbar_core::log::info("Genie: no cached snapshot for restore");
                    genie_abort_log("restore", "no-snapshot", window);
                    return false;
                };
                (
                    target_monitor,
                    Stage::CapturingRestore {
                        request,
                        result,
                        _cancel: cancel,
                        geometry,
                        deadline,
                        dock_anchor,
                    },
                )
            }
        } else {
            let require_foreground_for_minimize = matches!(
                intent,
                VisualIntent::Minimize {
                    require_foreground: true
                }
            );
            if window.cloaked() || window.capture_excluded() {
                genie_abort_log("minimize", "cloaked-or-excluded", window);
                return false;
            }
            let Some((rect, target_monitor)) = self.resolve_window_bounds_and_monitor(window)
            else {
                genie_abort_log("minimize", "bounds-unavailable", window);
                return false;
            };
            let (point, dpi, dock_anchor) =
                self.resolve_target_for_monitor(target_monitor, dock_point, edge);
            let geometry = Geometry {
                rect,
                point,
                edge,
                dpi,
            };
            let deadline = now + PREPARE_LIMIT;
            let Some((result, cancel)) = start_capture(
                window,
                rect,
                dock_hwnd,
                window.hwnd,
                require_foreground_for_minimize,
                deadline,
            ) else {
                genie_abort_log("minimize", "capture-start-failed", window);
                return false;
            };
            (
                target_monitor,
                Stage::Capturing {
                    result,
                    _cancel: cancel,
                    geometry,
                    deadline,
                    dock_hwnd,
                    dock_anchor,
                    last_foreground: window.hwnd,
                    require_foreground: require_foreground_for_minimize,
                    close_after: false,
                },
            )
        };
        self.genie = Some(Transition {
            window,
            monitor,
            dock_monitor,
            stage,
            started: now,
        });
        opentaskbar_core::log::event(
            "GenieStart",
            &[
                (
                    "direction",
                    match intent {
                        VisualIntent::Restore(_) => "restore",
                        VisualIntent::Minimize { .. } => "minimize",
                    }
                    .to_owned(),
                ),
                ("hwnd", format!("{:#x}", window.hwnd)),
                ("pid", window.pid.to_string()),
            ],
        );
        // Drive frames from the dock's VSync producer (DwmFlush / monitor refresh
        // rate) instead of a fixed 10 ms timer.
        self.last_frame.get_or_insert(now);
        self.set_animating(true);
        true
    }

    fn handle_device_lost(&mut self) {
        clear_shared_cache();
        self.genie_overlay = None;
        *RENDERER
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Renderer::Disabled;
        if let Ok(mut slot) = RENDERER_LAST_ATTEMPT.lock() {
            *slot = None;
        }
        update_renderer(&self.settings);
    }

    pub(super) fn tick_genie(&mut self) {
        let Some(mut transition) = self.genie.take() else {
            return;
        };
        let window = transition.window;
        let generation = transition.stage.activation_generation();
        let superseded =
            || generation.is_some_and(|old| old != ACTIVATION_GENERATION.load(Ordering::Acquire));
        // Supersession wins even if this window also closed. Advancing its
        // stale batch could take focus back from a click on another display.
        if superseded() {
            self.abort_show_desktop_current(window, false);
            return;
        }
        // Close stages wait for the target's destruction. For all other
        // stages, skip a closed window and let the batch advance.
        if !should_preserve_genie_on_window_destroyed(transition.stage.kind()) && !window.live() {
            self.finish_show_desktop_current(window, false);
            return;
        }
        let now = Instant::now();
        let pending = if let Some(request) = transition.stage.pending_restore() {
            if !request.current(window) {
                // A newer choice cancels the rest of a Show Desktop restore too.
                self.abort_show_desktop_current(window, false);
                return;
            }
            Some(*request)
        } else {
            None
        };
        if self.genie_monitor() != transition.dock_monitor
            || (pending.is_some() && now.duration_since(transition.started) >= TRANSITION_TIMEOUT)
            || !self.genie_enabled()
        {
            self.genie = Some(transition);
            self.cancel_genie_and_continue_show_desktop(!self.session_locked && !self.display_off);
            return;
        }
        let Transition {
            monitor,
            dock_monitor,
            stage,
            started,
            ..
        } = transition;
        let was_capturing = matches!(stage, Stage::Capturing { .. });
        let show_desktop_current = self
            .show_desktop_current
            .is_some_and(|current| current.matches(window.hwnd, window.pid));
        let result = step(window, monitor, stage, now, &mut self.genie_overlay);
        if let Err(error) = &result {
            log_error("rendering transition", error);
            if is_device_lost_error(error) {
                self.handle_device_lost();
            }
        }
        // A draw can block while another dock handles a click. Never advance
        // this batch on behalf of the superseded action.
        if superseded() {
            self.abort_show_desktop_current(window, false);
            return;
        }
        if let Some(request) = pending
            && matches!(result, Err(_) | Ok(StepOutcome::RestoreAbandoned))
            && self.restore_natively(window, request, true)
        {
            return;
        }
        match result {
            Ok(StepOutcome::MinimizeComplete {
                image,
                expires,
                recycled,
            }) => {
                if recycled.is_some() {
                    self.genie_overlay = recycled;
                }
                shared_cache_insert(window, monitor, image, expires);
                if show_desktop_current {
                    self.finish_show_desktop_current(window, false);
                }
            }
            Ok(StepOutcome::CacheOnly {
                image,
                expires,
                recycled,
            }) => {
                if recycled.is_some() {
                    self.genie_overlay = recycled;
                }
                shared_cache_insert(window, monitor, image, expires);
                if show_desktop_current {
                    self.finish_show_desktop_current(window, !window.minimized());
                }
            }
            Ok(StepOutcome::CloseComplete { recycled }) => {
                if recycled.is_some() {
                    self.genie_overlay = recycled;
                }
            }
            Ok(StepOutcome::RestoreComplete { recycled }) => {
                if recycled.is_some() {
                    self.genie_overlay = recycled;
                }
                self.record_restored_foreground(window.hwnd);
                if show_desktop_current {
                    self.finish_show_desktop_current(window, false);
                }
            }
            Ok(StepOutcome::RestoreAbandoned) => {
                // The handoff never confirmed a restored window; only native
                // resources were cleaned up, so do not report a foreground change.
                if show_desktop_current {
                    self.finish_show_desktop_current(window, false);
                }
            }
            Ok(StepOutcome::RestoreInterrupted) => {
                self.abort_show_desktop_current(window, false);
            }
            Ok(StepOutcome::RefusedMinimize { recycled }) => {
                if recycled.is_some() {
                    self.genie_overlay = recycled;
                }
                shared_cache_forget_window(window);
                if show_desktop_current {
                    self.show_desktop_hidden
                        .retain(|entry| !entry.matches(window.hwnd, window.pid));
                    self.finish_show_desktop_current(window, false);
                }
            }
            Ok(StepOutcome::Continue(stage)) => {
                if was_capturing && let Stage::Minimizing { image, .. } = &stage {
                    // Cache when the minimize starts, so restoring during or right
                    // after the animation always finds a snapshot.
                    shared_cache_insert(window, monitor, image.clone(), now + SNAPSHOT_LIFETIME);
                }
                self.genie = Some(Transition {
                    window,
                    monitor,
                    dock_monitor,
                    stage,
                    started,
                });
            }
            Ok(StepOutcome::Abort { recycled }) => {
                if recycled.is_some() {
                    self.genie_overlay = recycled;
                }
                if show_desktop_current {
                    // A different foreground during the final present cancels
                    // the batch. A refused request only skips this window.
                    if pending.is_some_and(|mut request| !request.current(window)) {
                        self.abort_show_desktop_current(window, false);
                    } else {
                        self.finish_show_desktop_current(window, true);
                    }
                }
            }
            Err(_) => {
                if show_desktop_current {
                    self.finish_show_desktop_current(window, true);
                }
            }
        }
    }
}

fn step_awaiting_activation(
    mut visual: ActivationVisual,
    ignored_foreground: usize,
    now: Instant,
    current: usize,
    current_is_own: bool,
    ready: impl FnOnce() -> bool,
) -> StepOutcome {
    let window = visual.window;
    let timed_out = now.duration_since(visual.requested) >= RESTORE_CAPTURE_LIMIT;
    let interrupted = restore_interrupted_by_foreground(
        &mut visual.previous,
        current,
        current_is_own,
        0,
        window.hwnd,
        ignored_foreground,
    );
    if timed_out || interrupted {
        if visual.trace != 0 {
            let mut fields = trace::foreground_fields();
            fields.extend(trace::window_fields(window.hwnd));
            fields.push(("timed_out", timed_out.to_string()));
            fields.push(("interrupted", interrupted.to_string()));
            fields.push(("current", trace::hex(current)));
            fields.push(("previous", trace::hex(visual.previous)));
            fields.push(("ignored", trace::hex(ignored_foreground)));
            trace::gesture_event(visual.trace, "genie-abandon", &fields);
        }
        return if interrupted {
            StepOutcome::RestoreInterrupted
        } else {
            StepOutcome::RestoreAbandoned
        };
    }
    if current == window.hwnd && ready() {
        if visual.trace != 0 {
            let mut fields = trace::foreground_fields();
            fields.push(("target", trace::hex(window.hwnd)));
            fields.push(("was_minimized", visual.was_minimized.to_string()));
            trace::gesture_event(visual.trace, "genie-ready", &fields);
        }
        return StepOutcome::RestoreComplete { recycled: None };
    }
    StepOutcome::Continue(Stage::AwaitingActivation {
        visual,
        ignored_foreground,
    })
}

fn step(
    window: Window,
    monitor: RECT,
    stage: Stage,
    now: Instant,
    overlay_pool: &mut Option<PooledOverlay>,
) -> windows::core::Result<StepOutcome> {
    match stage {
        Stage::AwaitingActivation {
            visual,
            ignored_foreground,
        } => {
            let current = foreground_for_target(window.hwnd);
            Ok(step_awaiting_activation(
                visual,
                ignored_foreground,
                now,
                current,
                is_own_process_window(current),
                || !window.minimized() && window.visible() && !window.cloaked(),
            ))
        }
        Stage::Capturing {
            result,
            _cancel,
            mut geometry,
            deadline,
            dock_hwnd,
            dock_anchor,
            last_foreground,
            require_foreground,
            close_after,
        } => {
            // A close click keeps its intent even if focus moved during the
            // capture; a toggle minimize click whose foreground was lost is aborted.
            if !close_after
                && ((require_foreground
                    && !window.foreground_for_toggle(dock_hwnd, last_foreground))
                    || window.minimized())
            {
                genie_abort_log("capturing", "foreground-lost", window);
                return Ok(StepOutcome::Abort { recycled: None });
            }
            if window.cloaked() || window.capture_excluded() {
                genie_abort_log("capturing", "capture-excluded", window);
                capture_fallback(
                    window,
                    close_after,
                    dock_hwnd,
                    last_foreground,
                    require_foreground,
                );
                return Ok(StepOutcome::Abort { recycled: None });
            }
            match result.try_recv() {
                Ok(Ok(Some(mut image))) => {
                    let Some((bounds_rect, _)) = window
                        .bounds()
                        .and_then(|bounds| clamp_window_rect_to_monitor(bounds, monitor))
                    else {
                        genie_abort_log("capturing", "bounds-unavailable", window);
                        capture_fallback(
                            window,
                            close_after,
                            dock_hwnd,
                            last_foreground,
                            require_foreground,
                        );
                        return Ok(StepOutcome::CacheOnly {
                            image,
                            expires: now + SNAPSHOT_LIFETIME,
                            recycled: None,
                        });
                    };
                    let captured_size = (
                        geometry.rect.right - geometry.rect.left,
                        geometry.rect.bottom - geometry.rect.top,
                    );
                    let current_size = (
                        bounds_rect.right - bounds_rect.left,
                        bounds_rect.bottom - bounds_rect.top,
                    );
                    if captured_size != current_size {
                        genie_abort_log("capturing", "size-changed", window);
                        capture_fallback(
                            window,
                            close_after,
                            dock_hwnd,
                            last_foreground,
                            require_foreground,
                        );
                        return Ok(StepOutcome::CacheOnly {
                            image,
                            expires: now + SNAPSHOT_LIFETIME,
                            recycled: None,
                        });
                    }
                    // Keep both active geometry and cached image rect in sync
                    // with post-settle bounds so restore lands 1:1.
                    geometry.rect = bounds_rect;
                    image.rect = bounds_rect;
                    if let Some(placement) = window.placement() {
                        image.placement = placement;
                    }
                    // Suppress Windows' native DWM transition BEFORE creating or
                    // showing the overlay so an unsafe target (e.g. UIPI) never
                    // flashes a 1-frame overlay.
                    let suppression = TransitionSuppression::disable(window);
                    if !suppression.safe() {
                        genie_abort_log("capturing", "suppression-unsafe", window);
                        capture_fallback(
                            window,
                            close_after,
                            dock_hwnd,
                            last_foreground,
                            require_foreground,
                        );
                        return Ok(StepOutcome::CacheOnly {
                            image,
                            expires: now + SNAPSHOT_LIFETIME,
                            recycled: None,
                        });
                    }
                    let first_frame = acquire_overlay(overlay_pool, &image.gpu, geometry.surface())
                        .and_then(|overlay| {
                            overlay
                                .draw_first(
                                    &image.gpu,
                                    &image.snapshot,
                                    geometry.rect,
                                    geometry.point,
                                    geometry.edge,
                                    0.0,
                                    geometry.dpi,
                                )
                                .map(|presented| presented.then_some(overlay))
                        });
                    let overlay = match first_frame {
                        Ok(Some(overlay)) => overlay,
                        Ok(None) => {
                            genie_abort_log("capturing", "first-frame-not-presented", window);
                            drop(suppression);
                            capture_fallback(
                                window,
                                close_after,
                                dock_hwnd,
                                last_foreground,
                                require_foreground,
                            );
                            return Ok(StepOutcome::CacheOnly {
                                image,
                                expires: now + SNAPSHOT_LIFETIME,
                                recycled: None,
                            });
                        }
                        Err(error) => {
                            drop(suppression);
                            capture_fallback(
                                window,
                                close_after,
                                dock_hwnd,
                                last_foreground,
                                require_foreground,
                            );
                            return Err(error);
                        }
                    };
                    if close_after {
                        // Keep the overlay HIDDEN during `AwaitingClose` so save
                        // prompts ("Save changes?") are never obscured for 700 ms;
                        // `overlay.show_below` runs only once `CloseSettle::Destroyed`.
                        super::tracker::close_window_verified(window.hwnd, window.pid);
                        let close_start = Instant::now();
                        return Ok(StepOutcome::Continue(Stage::AwaitingClose {
                            image,
                            overlay,
                            _suppression: suppression,
                            geometry,
                            dock_anchor,
                            started: close_start,
                            deadline: close_start + CLOSE_SETTLE_LIMIT,
                        }));
                    }
                    overlay.show_below(dock_anchor);
                    window.minimize(dock_hwnd, last_foreground, require_foreground);
                    // Hold `progress = 0.0` until `IsIconic` flips and 1 DWM
                    // settle frame completes so slow apps never ghost behind
                    // a prematurely warping overlay.
                    Ok(StepOutcome::Continue(Stage::Minimizing {
                        image,
                        overlay,
                        _suppression: suppression,
                        geometry,
                        settle_start: Instant::now(),
                        travel_start: None,
                        minimized_confirmed: window.minimized(),
                        presented_progress: None,
                    }))
                }
                Err(TryRecvError::Empty) => {
                    if now >= deadline {
                        opentaskbar_core::log::info("Genie: capture aborted (deadline)");
                        genie_abort_log("capturing", "capture-deadline", window);
                        capture_fallback(
                            window,
                            close_after,
                            dock_hwnd,
                            last_foreground,
                            require_foreground,
                        );
                        return Ok(StepOutcome::Abort { recycled: None });
                    }
                    Ok(StepOutcome::Continue(Stage::Capturing {
                        result,
                        _cancel,
                        geometry,
                        deadline,
                        dock_hwnd,
                        dock_anchor,
                        last_foreground,
                        require_foreground,
                        close_after,
                    }))
                }
                Ok(Err(error)) => {
                    capture_fallback(
                        window,
                        close_after,
                        dock_hwnd,
                        last_foreground,
                        require_foreground,
                    );
                    Err(error)
                }
                Ok(Ok(None)) | Err(TryRecvError::Disconnected) => {
                    genie_abort_log("capturing", "capture-produced-no-frame", window);
                    capture_fallback(
                        window,
                        close_after,
                        dock_hwnd,
                        last_foreground,
                        require_foreground,
                    );
                    Ok(StepOutcome::Abort { recycled: None })
                }
            }
        }
        Stage::CapturingRestore {
            request,
            result,
            _cancel,
            geometry,
            deadline,
            dock_anchor,
        } => match result.try_recv() {
            Ok(Ok(Some(image))) => Ok(request
                .begin(window, image, geometry, dock_anchor, overlay_pool)?
                .map_or(StepOutcome::RestoreAbandoned, StepOutcome::Continue)),
            Err(TryRecvError::Empty) => {
                if now >= deadline {
                    genie_abort_log("restore", "thumbnail-capture-deadline", window);
                    return Ok(StepOutcome::RestoreAbandoned);
                }
                Ok(StepOutcome::Continue(Stage::CapturingRestore {
                    request,
                    result,
                    _cancel,
                    geometry,
                    deadline,
                    dock_anchor,
                }))
            }
            Ok(Err(error)) => Err(error),
            Ok(Ok(None)) | Err(TryRecvError::Disconnected) => {
                genie_abort_log("restore", "no-snapshot", window);
                Ok(StepOutcome::RestoreAbandoned)
            }
        },
        Stage::Minimizing {
            image,
            overlay,
            _suppression,
            geometry,
            settle_start,
            mut travel_start,
            minimized_confirmed,
            presented_progress,
        } => {
            let settle_elapsed = now.duration_since(settle_start);
            let confirmed = match minimize_settle_decision(
                minimized_confirmed,
                window.minimized(),
                settle_elapsed,
            ) {
                MinimizeSettle::Continue { confirmed } => confirmed,
                MinimizeSettle::RestoredExternally => {
                    let recycled = recycle_overlay(image.gpu, overlay);
                    drop(_suppression);
                    return Ok(StepOutcome::Abort { recycled });
                }
                MinimizeSettle::Refused => {
                    let recycled = recycle_overlay(image.gpu, overlay);
                    drop(_suppression);
                    return Ok(StepOutcome::RefusedMinimize { recycled });
                }
            };
            let progress = if !confirmed {
                // Keep the unwarped snapshot pinned over the real window until
                // `IsIconic` confirms the window has left the desktop.
                0.0
            } else if let Some(t0) = travel_start {
                let elapsed = now.duration_since(t0);
                if elapsed >= TRAVEL {
                    let recycled = recycle_overlay(Arc::clone(&image.gpu), overlay);
                    drop(_suppression);
                    return Ok(StepOutcome::MinimizeComplete {
                        image,
                        expires: now + SNAPSHOT_LIFETIME,
                        recycled,
                    });
                }
                ease_in_out(elapsed.as_secs_f32() / TRAVEL.as_secs_f32())
            } else {
                // First confirmed tick: give DWM 1 full settle frame at 0.0
                // before starting the warp curve.
                travel_start = Some(now);
                0.0
            };
            // The settle phase pins progress at 0.0 until `IsIconic` flips; a
            // repeated identical draw would just burn a VSync worth of GPU and
            // CPU. Retry when the last present was dropped or rejected.
            let presented = if !minimize_present_needed(progress, presented_progress) {
                true
            } else {
                let presented = overlay.draw(
                    &image.gpu,
                    &image.snapshot,
                    geometry.rect,
                    geometry.point,
                    geometry.edge,
                    progress,
                    geometry.dpi,
                )?;
                note_present_backpressure(presented, "minimize");
                presented
            };
            Ok(StepOutcome::Continue(Stage::Minimizing {
                image,
                overlay,
                _suppression,
                geometry,
                settle_start,
                travel_start,
                minimized_confirmed: confirmed,
                presented_progress: record_minimize_present(
                    progress,
                    presented_progress,
                    presented,
                ),
            }))
        }
        Stage::AwaitingClose {
            image,
            overlay,
            _suppression,
            geometry,
            dock_anchor,
            started,
            deadline,
        } => {
            let elapsed = now.duration_since(started);
            match close_settle_decision(!window.live(), elapsed) {
                CloseSettle::Destroyed => {
                    overlay.show_below(dock_anchor);
                    Ok(StepOutcome::Continue(Stage::Closing {
                        image,
                        overlay,
                        _suppression,
                        geometry,
                        start: now,
                    }))
                }
                CloseSettle::Refused => {
                    genie_abort_log("closing", "close-refused", window);
                    let recycled = recycle_overlay(Arc::clone(&image.gpu), overlay);
                    drop(_suppression);
                    Ok(StepOutcome::CacheOnly {
                        image,
                        expires: now + SNAPSHOT_LIFETIME,
                        recycled,
                    })
                }
                CloseSettle::Wait => Ok(StepOutcome::Continue(Stage::AwaitingClose {
                    image,
                    overlay,
                    _suppression,
                    geometry,
                    dock_anchor,
                    started,
                    deadline,
                })),
            }
        }
        Stage::Closing {
            image,
            overlay,
            _suppression,
            geometry,
            start,
        } => {
            let elapsed = now.duration_since(start);
            if elapsed >= TRAVEL {
                let recycled = recycle_overlay(image.gpu, overlay);
                drop(_suppression);
                return Ok(StepOutcome::CloseComplete { recycled });
            }
            let progress = ease_in_out(elapsed.as_secs_f32() / TRAVEL.as_secs_f32());
            let presented = overlay.draw(
                &image.gpu,
                &image.snapshot,
                geometry.rect,
                geometry.point,
                geometry.edge,
                progress,
                geometry.dpi,
            )?;
            note_present_backpressure(presented, "close");
            Ok(StepOutcome::Continue(Stage::Closing {
                image,
                overlay,
                _suppression,
                geometry,
                start,
            }))
        }
        Stage::Restoring {
            request,
            image,
            overlay,
            _suppression,
            geometry,
            start,
        } => {
            let frame = render_restore_frame(
                now.duration_since(start),
                |progress, final_frame| {
                    let draw = if final_frame {
                        Overlay::draw_first
                    } else {
                        Overlay::draw
                    };
                    draw(
                        &overlay,
                        &image.gpu,
                        &image.snapshot,
                        geometry.rect,
                        geometry.point,
                        geometry.edge,
                        progress,
                        geometry.dpi,
                    )
                },
                || request.submit(window),
            );
            match frame {
                Ok(RestoreFrame::Traveling) => Ok(StepOutcome::Continue(Stage::Restoring {
                    request,
                    image,
                    overlay,
                    _suppression,
                    geometry,
                    start,
                })),
                Ok(RestoreFrame::Presented) => {
                    Ok(StepOutcome::Continue(Stage::CompletingRestore {
                        generation: request.generation,
                        foreground: if foreground_for_target(window.hwnd) == window.hwnd {
                            window.hwnd
                        } else {
                            request.foreground
                        },
                        ignored_foreground: request.ignored_foreground,
                        gpu: image.gpu,
                        overlay,
                        _suppression,
                        started: Instant::now(),
                        unminimized_at: (!window.minimized()).then(Instant::now),
                        post_unminimize_frames: 0,
                    }))
                }
                Ok(RestoreFrame::Cancelled) => {
                    let recycled = recycle_overlay(image.gpu, overlay);
                    drop(_suppression);
                    Ok(StepOutcome::Abort { recycled })
                }
                Ok(RestoreFrame::NotPresented) => {
                    genie_abort_log("restore", "final-frame-not-presented", window);
                    drop(overlay);
                    drop(_suppression);
                    Ok(StepOutcome::RestoreAbandoned)
                }
                Err(error) => {
                    drop(overlay);
                    drop(_suppression);
                    Err(error)
                }
            }
        }
        Stage::CompletingRestore {
            generation,
            mut foreground,
            ignored_foreground,
            gpu,
            overlay,
            _suppression,
            started,
            unminimized_at,
            post_unminimize_frames,
        } => {
            let elapsed = now.duration_since(started);
            let post_elapsed = unminimized_at.map_or(Duration::ZERO, |t0| now.duration_since(t0));
            let current = foreground_for_target(window.hwnd);
            let handoff = if handoff_interrupted_by_foreground(
                &mut foreground,
                current,
                is_own_process_window(current),
                window.hwnd,
                ignored_foreground,
            ) {
                RestoreHandoff::Cancelled
            } else {
                restore_handoff_decision(
                    unminimized_at.is_some(),
                    window.minimized(),
                    post_unminimize_frames,
                    elapsed,
                    post_elapsed,
                )
            };
            match handoff {
                RestoreHandoff::Complete => {
                    let recycled = recycle_overlay(gpu, overlay);
                    drop(_suppression);
                    Ok(StepOutcome::RestoreComplete { recycled })
                }
                RestoreHandoff::Continue {
                    unminimized_seen,
                    post_unminimize_frames,
                } => Ok(StepOutcome::Continue(Stage::CompletingRestore {
                    generation,
                    foreground,
                    ignored_foreground,
                    gpu,
                    overlay,
                    _suppression,
                    started,
                    unminimized_at: if unminimized_seen {
                        Some(unminimized_at.unwrap_or_else(Instant::now))
                    } else {
                        None
                    },
                    post_unminimize_frames,
                })),
                RestoreHandoff::TimedOut => {
                    // A timeout cannot renew the user's foreground permission.
                    drop(overlay);
                    drop(_suppression);
                    Ok(StepOutcome::RestoreAbandoned)
                }
                RestoreHandoff::Cancelled => {
                    *overlay_pool = recycle_overlay(gpu, overlay);
                    drop(_suppression);
                    Ok(StepOutcome::RestoreInterrupted)
                }
            }
        }
    }
}

fn log_error(operation: &str, error: &windows::core::Error) {
    opentaskbar_core::log::warn(format!("Genie: {operation} ({:#010x})", error.code().0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genie_surface_includes_the_neck_outside_the_source_bounds() {
        let rect = RECT {
            left: -400,
            top: 30,
            right: -200,
            bottom: 180,
        };
        let bottom = Geometry {
            rect,
            point: (-450, 220),
            edge: DockEdge::Bottom,
            dpi: 1.0,
        }
        .surface();
        assert!(bottom.left < -450 && bottom.bottom > 220);
        let side = Geometry {
            rect,
            point: (-470, 195),
            edge: DockEdge::Left,
            dpi: 1.0,
        }
        .surface();
        assert!(side.left <= -470 && side.bottom > 195 + 19);
    }

    #[test]
    fn genie_scissor_includes_off_center_and_snapped_mouth_bounds() {
        // Right-half snapped window animating toward an icon on the left side of a bottom dock.
        let rect = RECT {
            left: 960,
            top: 0,
            right: 1920,
            bottom: 1020,
        };
        let target = (240, 1060);
        let geom = Geometry {
            rect,
            point: target,
            edge: DockEdge::Bottom,
            dpi: 1.0,
        };
        let bounds = geom.surface();
        let width = bounds.right - bounds.left;
        let height = bounds.bottom - bounds.top;
        let scissor = gpu::genie_scissor(
            rect,
            target,
            DockEdge::Bottom,
            0.5,
            1.0,
            bounds,
            width,
            height,
        );
        // Must cover from target.0 - margin all the way to rect.right (never neck-clipped at rect.left).
        let mouth_local_x = target.0 - bounds.left;
        assert!(scissor.left <= mouth_local_x - mouth_margin(1.0));
        assert_eq!(scissor.right, rect.right - bounds.left);

        // Side dock (Left): window in bottom half animating to a top icon at 200% DPI.
        let side_rect = RECT {
            left: 80,
            top: 540,
            right: 1200,
            bottom: 1080,
        };
        let side_target = (20, 120);
        let side_geom = Geometry {
            rect: side_rect,
            point: side_target,
            edge: DockEdge::Left,
            dpi: 2.0,
        };
        let side_bounds = side_geom.surface();
        let side_scissor = gpu::genie_scissor(
            side_rect,
            side_target,
            DockEdge::Left,
            0.6,
            2.0,
            side_bounds,
            side_bounds.right - side_bounds.left,
            side_bounds.bottom - side_bounds.top,
        );
        let mouth_local_y = side_target.1 - side_bounds.top;
        assert!(side_scissor.top <= mouth_local_y - mouth_margin(2.0));
        assert_eq!(side_scissor.bottom, side_rect.bottom - side_bounds.top);
    }

    #[test]
    fn forget_genie_window_preserves_close_stages_and_cancels_other_stages() {
        assert!(should_preserve_genie_on_window_destroyed(
            StageKind::AwaitingClose
        ));
        assert!(should_preserve_genie_on_window_destroyed(
            StageKind::Closing
        ));
        assert!(!should_preserve_genie_on_window_destroyed(
            StageKind::Capturing
        ));
        assert!(!should_preserve_genie_on_window_destroyed(
            StageKind::CapturingRestore
        ));
        assert!(!should_preserve_genie_on_window_destroyed(
            StageKind::Minimizing
        ));
        assert!(!should_preserve_genie_on_window_destroyed(
            StageKind::Restoring
        ));
        assert!(!should_preserve_genie_on_window_destroyed(
            StageKind::CompletingRestore
        ));
    }

    #[test]
    fn clamp_window_rect_accepts_maximized_overhang_and_rejects_other_monitors() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        // Fully contained window: untouched.
        let inner = RECT {
            left: 100,
            top: 100,
            right: 900,
            bottom: 700,
        };
        assert_eq!(
            clamp_window_rect_to_monitor(inner, monitor),
            Some((inner, false))
        );
        // Maximized / fractional-DPI window overhanging monitor edges by 8 px: clamped.
        let maximized = RECT {
            left: -8,
            top: -8,
            right: 1928,
            bottom: 1088,
        };
        assert_eq!(
            clamp_window_rect_to_monitor(maximized, monitor),
            Some((monitor, true))
        );
        // Window on a secondary monitor: rejected.
        let other = RECT {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1080,
        };
        assert_eq!(clamp_window_rect_to_monitor(other, monitor), None);
    }

    #[test]
    fn foreground_toggle_falls_back_on_null_or_dock_foreground() {
        const DOCK: usize = 0x10;
        const OWN_FLYOUT: usize = 0x11;
        const APP: usize = 0x20;
        const APP_DIALOG: usize = 0x21;
        const OTHER: usize = 0x30;
        assert!(is_foreground_for_toggle(APP, false, DOCK, OTHER, APP, APP));
        assert!(is_foreground_for_toggle(0, false, DOCK, APP, APP, APP));
        assert!(is_foreground_for_toggle(DOCK, true, DOCK, APP, APP, APP));
        assert!(is_foreground_for_toggle(
            OWN_FLYOUT, true, DOCK, APP, APP, APP
        ));
        assert!(is_foreground_for_toggle(
            APP_DIALOG, false, DOCK, OTHER, APP, APP
        ));
        assert!(!is_foreground_for_toggle(
            OTHER, false, DOCK, APP, APP, OTHER
        ));
        assert!(!is_foreground_for_toggle(0, false, DOCK, 0, APP, 0));
    }

    #[test]
    fn hidden_window_identity_never_matches_a_recycled_handle() {
        // A dead handle reports no owner, so it can never be "live".
        let hidden = HiddenWindow::capture(0, 0);
        assert!(hidden.matches(0, 0));
        assert!(!hidden.matches(0, 1));
        assert!(!hidden.matches(1, 0));
        assert!(!hidden.live());
        assert!(!hidden.minimized());
    }

    #[test]
    fn show_desktop_scope_of_the_shortcut_is_monitor_local_and_desktop_bound() {
        let shortcut = ShowDesktopScope::shortcut();
        assert!(!shortcut.all_monitors);
        assert!(shortcut.current_desktop_only);

        let settings = DockSettings::default();
        let dock = ShowDesktopScope::for_dock(&settings);
        assert_eq!(dock.all_monitors, settings.show_desktop_all_monitors);
        assert_eq!(dock.current_desktop_only, settings.current_desktop_only);
    }

    #[test]
    fn restore_state_selection_prefers_exact_monitor_and_scope() {
        let state = |key: &str, all: bool| ShowDesktopRestoreState {
            monitor_key: key.to_owned(),
            all_monitors: all,
            windows: Vec::new(),
            foreground: None,
        };
        let states = vec![state("A", true), state("B", false)];
        // Exact monitor + scope wins.
        assert_eq!(
            show_desktop_state_index(&states, "B", false, false, false),
            Some(1)
        );
        // Same monitor under the other scope is the next choice.
        assert_eq!(
            show_desktop_state_index(&states, "A", false, false, false),
            Some(0)
        );
        // Only the main dock may fall back to an all-monitor session.
        assert_eq!(
            show_desktop_state_index(&states, "C", false, true, true),
            Some(0)
        );
        assert_eq!(
            show_desktop_state_index(&states, "C", false, false, false),
            None
        );
    }

    #[test]
    fn only_connected_monitor_ids_match_a_stashed_session() {
        let ids = vec!["MONITOR_A".to_owned(), r"\\.\DISPLAY1".to_owned()];
        assert!(monitor_id_present("monitor_a", &ids));
        assert!(monitor_id_present(r"\\.\DISPLAY1", &ids));
        assert!(!monitor_id_present("MONITOR_B", &ids));
        assert!(!monitor_id_present("", &ids));
    }

    #[test]
    fn restore_foreground_adopts_settled_window_and_interrupts_only_on_user_switch() {
        const DOCK: usize = 0x10;
        const TARGET: usize = 0x20;
        const BG: usize = 0x30;
        const SWITCHED: usize = 0x40;

        // Started while foreground was transiently 0; Windows settles onto BG -> adopt, do not abort.
        let mut tracked = 0;
        assert!(!restore_interrupted_by_foreground(
            &mut tracked,
            0,
            false,
            DOCK,
            TARGET,
            0
        ));
        assert!(!restore_interrupted_by_foreground(
            &mut tracked,
            DOCK,
            true,
            DOCK,
            TARGET,
            0
        ));
        assert!(!restore_interrupted_by_foreground(
            &mut tracked,
            BG,
            false,
            DOCK,
            TARGET,
            0
        ));
        assert_eq!(tracked, BG);
        // Same settled background window or target itself -> continue.
        assert!(!restore_interrupted_by_foreground(
            &mut tracked,
            BG,
            false,
            DOCK,
            TARGET,
            0
        ));
        assert!(!restore_interrupted_by_foreground(
            &mut tracked,
            TARGET,
            false,
            DOCK,
            TARGET,
            0
        ));
        // User actively switches to a third app -> interrupt.
        assert!(restore_interrupted_by_foreground(
            &mut tracked,
            SWITCHED,
            false,
            DOCK,
            TARGET,
            0
        ));
    }

    #[test]
    fn restore_foreground_ignores_own_process_and_cancelled_minimizing_window() {
        const DOCK: usize = 0x10;
        const OWN_ISLAND: usize = 0x12;
        const APP_A_MINIMIZING: usize = 0x20;
        const APP_B_TARGET: usize = 0x30;
        const APP_C_UNDERNEATH: usize = 0x40;
        const APP_D_USER_SWITCH: usize = 0x50;

        // App A was just cancelled with `SW_MINIMIZE`, so it may still report
        // foreground on the first frame before Windows drops focus to App C.
        let mut tracked = APP_A_MINIMIZING;
        assert!(!restore_interrupted_by_foreground(
            &mut tracked,
            APP_A_MINIMIZING,
            false,
            DOCK,
            APP_B_TARGET,
            APP_A_MINIMIZING
        ));
        // Own-process flyout/island taking transient focus never interrupts.
        assert!(!restore_interrupted_by_foreground(
            &mut tracked,
            OWN_ISLAND,
            true,
            DOCK,
            APP_B_TARGET,
            APP_A_MINIMIZING
        ));
        // Windows finishes minimizing App A and moves focus to App C -> adopt App C.
        assert!(!restore_interrupted_by_foreground(
            &mut tracked,
            APP_C_UNDERNEATH,
            false,
            DOCK,
            APP_B_TARGET,
            APP_A_MINIMIZING
        ));
        assert_eq!(tracked, APP_C_UNDERNEATH);
        // Subsequent user switch to App D still legitimately interrupts.
        assert!(restore_interrupted_by_foreground(
            &mut tracked,
            APP_D_USER_SWITCH,
            false,
            DOCK,
            APP_B_TARGET,
            APP_A_MINIMIZING
        ));
    }

    #[test]
    fn auto_hide_target_clamps_onto_monitor_edge_for_all_dock_edges() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let dock_bottom = (400, 1000, 1520, 1080);
        // Visible dock with off-screen slot coordinate is rejected.
        assert_eq!(
            resolve_genie_target_point(600, 1140, DockEdge::Bottom, dock_bottom, monitor, false),
            None
        );
        // Auto-hidden bottom dock clamps Y onto bottom monitor edge while keeping X.
        assert_eq!(
            resolve_genie_target_point(600, 1140, DockEdge::Bottom, dock_bottom, monitor, true),
            Some((600, 1079))
        );
        // Auto-hidden left dock clamps X onto left edge.
        let dock_left = (0, 200, 80, 880);
        assert_eq!(
            resolve_genie_target_point(-60, 500, DockEdge::Left, dock_left, monitor, true),
            Some((0, 500))
        );
        // Auto-hidden right dock clamps X onto right edge.
        let dock_right = (1840, 200, 1920, 880);
        assert_eq!(
            resolve_genie_target_point(1980, 500, DockEdge::Right, dock_right, monitor, true),
            Some((1919, 500))
        );
    }

    #[test]
    fn minimize_settle_tolerates_async_minimize_and_detects_refusal_or_restore() {
        assert_eq!(
            minimize_settle_decision(false, false, Duration::from_millis(20)),
            MinimizeSettle::Continue { confirmed: false }
        );
        assert_eq!(
            minimize_settle_decision(false, true, Duration::from_millis(35)),
            MinimizeSettle::Continue { confirmed: true }
        );
        assert_eq!(
            minimize_settle_decision(true, false, Duration::from_millis(120)),
            MinimizeSettle::RestoredExternally
        );
        assert_eq!(
            minimize_settle_decision(false, false, MINIMIZE_SETTLE),
            MinimizeSettle::Refused
        );
    }

    #[test]
    fn minimize_present_skips_only_frames_the_swap_chain_accepted() {
        // First frame of the settle phase must reach the screen.
        assert!(minimize_present_needed(0.0, None));
        // The settle phase pins progress at 0.0: the accepted frame repeats.
        assert!(!minimize_present_needed(0.0, Some(0.0)));
        // The warp curve moves progress, so each new value is drawn.
        assert!(minimize_present_needed(0.25, Some(0.0)));
        // Once accepted, the duplicate is skipped again.
        assert!(!minimize_present_needed(0.25, Some(0.25)));
        // A dropped present keeps the previous state, so the frame retries.
        assert_eq!(record_minimize_present(0.25, Some(0.0), false), Some(0.0));
        assert!(minimize_present_needed(0.25, Some(0.0)));
        // An accepted present advances the state and ends the retry.
        assert_eq!(record_minimize_present(0.25, Some(0.0), true), Some(0.25));
        assert!(!minimize_present_needed(0.25, Some(0.25)));
    }

    #[test]
    fn close_settle_waits_for_destruction_then_refuses() {
        // Still alive inside the grace window: keep waiting (slow shutdown).
        assert_eq!(
            close_settle_decision(false, Duration::from_millis(20)),
            CloseSettle::Wait
        );
        // Destroyed at any point: the snapshot may shrink into the icon.
        assert_eq!(
            close_settle_decision(true, Duration::from_millis(20)),
            CloseSettle::Destroyed
        );
        assert_eq!(
            close_settle_decision(true, CLOSE_SETTLE_LIMIT),
            CloseSettle::Destroyed
        );
        // Still alive at the limit: the close was refused (e.g. save
        // prompt) — the animation must abort, never hide the window.
        assert_eq!(
            close_settle_decision(false, CLOSE_SETTLE_LIMIT),
            CloseSettle::Refused
        );
    }

    #[test]
    fn capture_slots_reclaim_stalled_workers_and_ignore_stale_releases() {
        let mut slots = CaptureSlots::new();
        let t0 = Instant::now();
        let (idx0, gen0, reclaimed0) = slots.try_acquire(t0).expect("slot 0");
        let (idx1, gen1, reclaimed1) = slots
            .try_acquire(t0 + Duration::from_millis(50))
            .expect("slot 1");
        assert!(!reclaimed0 && !reclaimed1 && idx0 != idx1);
        // Full while both slots are fresh.
        assert!(slots.try_acquire(t0 + Duration::from_secs(1)).is_none());
        // Once the oldest slot exceeds `CAPTURE_STALE_LIMIT`, it is reclaimed cleanly.
        let (reclaimed_idx, new_gen, reclaimed) = slots
            .try_acquire(t0 + CAPTURE_STALE_LIMIT)
            .expect("reclaim stale slot");
        assert!(reclaimed);
        assert_eq!(reclaimed_idx, idx0);
        assert_ne!(new_gen, gen0);
        // A late drop of the hung worker's old generation must not free the reclaimed slot.
        slots.release(idx0, gen0);
        assert!(
            slots
                .try_acquire(t0 + CAPTURE_STALE_LIMIT + Duration::from_millis(10))
                .is_none()
        );
        // Releasing with the current generation frees the slot again.
        slots.release(reclaimed_idx, new_gen);
        slots.release(idx1, gen1);
        assert!(
            slots
                .try_acquire(t0 + CAPTURE_STALE_LIMIT + Duration::from_millis(20))
                .is_some()
        );
    }

    #[test]
    fn restore_requires_observed_focus_and_a_full_visible_hold() {
        assert!(!verified_restore(2, 1, 0));
        assert!(!verified_restore(2, 1, 3));
        assert!(verified_restore(2, 1, 2));
        assert!(matches!(
            restore_handoff_decision(
                true,
                false,
                1,
                Duration::from_millis(34),
                Duration::from_millis(4)
            ),
            RestoreHandoff::Continue { .. }
        ));
    }

    #[test]
    fn restore_handoff_waits_for_unminimize_and_min_hold_with_safety_cap() {
        // Case 1: 240 Hz screen (4 ms tick) — 1 VSync is not enough until min hold passes.
        assert_eq!(
            restore_handoff_decision(
                true,
                false,
                0,
                Duration::from_millis(4),
                Duration::from_millis(4)
            ),
            RestoreHandoff::Continue {
                unminimized_seen: true,
                post_unminimize_frames: 1,
            }
        );
        // Once min hold (>= 25 ms) AND >= 1 VSync pass, handoff completes cleanly.
        assert_eq!(
            restore_handoff_decision(
                true,
                false,
                1,
                Duration::from_millis(26),
                Duration::from_millis(26)
            ),
            RestoreHandoff::Complete
        );

        // Case 2: cross-process ShowWindow(SW_RESTORE) hasn't flipped IsIconic yet.
        assert_eq!(
            restore_handoff_decision(false, true, 0, Duration::from_millis(8), Duration::ZERO),
            RestoreHandoff::Continue {
                unminimized_seen: false,
                post_unminimize_frames: 0,
            }
        );
        // Once IsIconic flips to false, start holding.
        assert_eq!(
            restore_handoff_decision(false, false, 0, Duration::from_millis(16), Duration::ZERO),
            RestoreHandoff::Continue {
                unminimized_seen: true,
                post_unminimize_frames: 0,
            }
        );
        // Following VSync tick past min hold completes the handoff cleanly.
        assert_eq!(
            restore_handoff_decision(
                true,
                false,
                0,
                Duration::from_millis(45),
                Duration::from_millis(29)
            ),
            RestoreHandoff::Complete
        );

        // Case 3: wedged window refuses to un-minimize -> timeout is distinct
        // from a successful restore.
        assert_eq!(
            restore_handoff_decision(false, true, 0, RESTORE_HANDOFF_LIMIT, Duration::ZERO),
            RestoreHandoff::TimedOut
        );
    }

    #[test]
    fn restore_handoff_cancels_when_a_newer_minimize_supersedes_it() {
        assert_eq!(
            restore_handoff_decision(
                true,
                true,
                0,
                Duration::from_millis(16),
                Duration::from_millis(8)
            ),
            RestoreHandoff::Cancelled
        );
        assert_eq!(
            restore_handoff_decision(
                true,
                true,
                0,
                RESTORE_HANDOFF_LIMIT,
                Duration::from_millis(80)
            ),
            RestoreHandoff::Cancelled
        );
    }

    #[test]
    fn restore_handoff_delays_timeout_on_the_first_frames() {
        assert_eq!(
            restore_handoff_decision(false, true, 0, Duration::from_millis(100), Duration::ZERO),
            RestoreHandoff::Continue {
                unminimized_seen: false,
                post_unminimize_frames: 0,
            }
        );
    }

    #[test]
    fn placement_snapshot_distinguishes_normal_and_maximized_restore_targets() {
        let normal_rect = RECT {
            left: 100,
            top: 100,
            right: 900,
            bottom: 700,
        };
        let work_a = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1020,
        };
        let work_b = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let normal = WindowPlacementSnapshot {
            normal_position: normal_rect,
            work_area: work_a,
            maximized: false,
        };
        let maximized = WindowPlacementSnapshot {
            normal_position: normal_rect,
            work_area: work_a,
            maximized: true,
        };
        let maximized_resized_work = WindowPlacementSnapshot {
            normal_position: normal_rect,
            work_area: work_b,
            maximized: true,
        };
        let normal_resized_bottom = WindowPlacementSnapshot {
            normal_position: normal_rect,
            work_area: work_b,
            maximized: false,
        };
        assert_ne!(normal, maximized);
        // Maximized window invalidated when bottom work area changes (auto-hide/height).
        assert!(!placement_matches_for_restore(
            maximized,
            maximized_resized_work
        ));
        // Non-maximized window with unchanged work-area origin stays valid.
        assert!(placement_matches_for_restore(normal, normal_resized_bottom));
    }

    #[test]
    fn expired_genie_snapshots_are_evicted_and_their_capacity_released() {
        let expired = Instant::now();
        let now = expired + Duration::from_secs(1);
        let mut cache = vec![
            ("expired", expired),
            ("live", now + SNAPSHOT_LIFETIME),
            ("expiring-now", now),
        ];
        evict_expired(&mut cache, now, |entry| entry.1);
        assert_eq!(cache, vec![("live", now + SNAPSHOT_LIFETIME)]);
        // Once the TTL passes for the last one the buffer itself is returned.
        evict_expired(&mut cache, now + SNAPSHOT_LIFETIME, |entry| entry.1);
        assert_eq!(cache, Vec::new());
        assert_eq!(cache.capacity(), 0);
    }

    #[test]
    fn toggle_routes_live_background_windows_to_a_direct_switch() {
        assert_eq!(GenieAction::toggle(false, true), GenieAction::Minimize);
        assert_eq!(GenieAction::toggle(true, false), GenieAction::Restore);
        assert_eq!(GenieAction::toggle(true, true), GenieAction::Restore);
        assert_eq!(GenieAction::toggle(false, false), GenieAction::Switch);
    }

    #[test]
    fn show_desktop_retains_each_denied_restore_once_until_it_leaves_the_hidden_set() {
        let mut hidden = Vec::new();
        let current = HiddenWindow {
            hwnd: 20,
            pid: 30,
            class: 40,
        };
        settle_hidden_window(&mut hidden, current, true);
        settle_hidden_window(&mut hidden, current, true);
        assert_eq!(hidden, [current]);
        settle_hidden_window(&mut hidden, current, false);
        assert_eq!(hidden, [] as [HiddenWindow; 0]);
    }

    #[test]
    fn a_native_fallback_waits_for_the_real_window_without_owning_another_request() {
        let now = Instant::now();
        let visual = ActivationVisual {
            generation: 8,
            window: Window { hwnd: 20, pid: 30 },
            was_minimized: true,
            previous: 10,
            requested: now,
            trace: 0,
        };
        let tick = |elapsed, current, ready| {
            step_awaiting_activation(visual, 0, now + elapsed, current, false, || ready)
        };
        for (current, ready) in [(10, true), (20, false)] {
            let StepOutcome::Continue(mut stage) = tick(Duration::ZERO, current, ready) else {
                unreachable!("must wait for foreground and an actual restore");
            };
            assert_eq!(stage.activation_generation(), Some(8));
            assert!(stage.pending_restore().is_none());
        }
        assert!(matches!(
            tick(Duration::ZERO, 20, true),
            StepOutcome::RestoreComplete { .. }
        ));
        assert!(matches!(
            tick(RESTORE_CAPTURE_LIMIT, 10, false),
            StepOutcome::RestoreAbandoned
        ));
        assert!(matches!(
            tick(Duration::ZERO, 40, false),
            StepOutcome::RestoreInterrupted
        ));
        assert!(matches!(
            tick(RESTORE_CAPTURE_LIMIT, 40, false),
            StepOutcome::RestoreInterrupted
        ));
    }

    #[test]
    fn handoff_stops_on_an_external_switch_even_back_to_the_previous_app() {
        let mut tracked = 10;
        let mut changed =
            |current, own| handoff_interrupted_by_foreground(&mut tracked, current, own, 20, 12);
        assert!(!changed(10, false));
        assert!(!changed(12, false));
        assert!(changed(30, false));
        assert!(!changed(20, false));
        assert!(!changed(0, false));
        assert!(!changed(1, true));
        assert!(changed(10, false));
        assert!(changed(12, false));
        assert!(changed(30, false));
    }

    #[test]
    fn a_dock_click_preserves_the_last_external_foreground_unless_a_minimize_is_settling() {
        let mut baseline = restore_foreground_baseline(20, 10, 0, |_| true);
        assert_eq!(baseline, 10);
        assert!(restore_interrupted_by_foreground(
            &mut baseline,
            30,
            false,
            1,
            20,
            0
        ));
        assert_eq!(restore_foreground_baseline(20, 10, 0, |_| false), 0);
        assert_eq!(restore_foreground_baseline(20, 20, 0, |_| true), 0);
        assert_eq!(restore_foreground_baseline(20, 10, 40, |_| true), 40);
    }

    #[test]
    fn restore_submits_only_after_the_full_size_frame_has_been_presented() {
        let mut submissions = 0;
        for elapsed in [
            Duration::ZERO,
            TRAVEL / 2,
            TRAVEL.checked_sub(Duration::from_millis(1)).unwrap(),
            TRAVEL,
        ] {
            let final_presented = std::cell::Cell::new(false);
            let frame = render_restore_frame(
                elapsed,
                |progress, final_frame| {
                    assert_eq!(final_frame, elapsed == TRAVEL);
                    if final_frame {
                        assert_eq!(progress, 0.0);
                        final_presented.set(true);
                    } else {
                        assert!(progress > 0.0);
                    }
                    Ok(true)
                },
                || {
                    assert!(final_presented.get());
                    submissions += 1;
                    true
                },
            )
            .expect("frame should render");
            assert_eq!(
                frame,
                if elapsed == TRAVEL {
                    RestoreFrame::Presented
                } else {
                    RestoreFrame::Traveling
                }
            );
        }
        assert_eq!(submissions, 1);
    }

    #[test]
    fn restore_distinguishes_failed_presentation_from_denied_activation() {
        let mut submissions = 0;
        let mut denied = || {
            submissions += 1;
            false
        };
        assert_eq!(
            render_restore_frame(TRAVEL, |_, _| Ok(false), &mut denied).expect("dropped frame"),
            RestoreFrame::NotPresented
        );
        assert!(
            render_restore_frame(
                TRAVEL,
                |_, _| Err(windows::core::Error::from_hresult(
                    DXGI_ERROR_DEVICE_REMOVED
                )),
                &mut denied,
            )
            .is_err()
        );
        assert_eq!(
            render_restore_frame(TRAVEL, |_, _| Ok(true), &mut denied).expect("frame accepted"),
            RestoreFrame::Cancelled
        );
        assert_eq!(
            submissions, 1,
            "never issue an in-overlay request on presentation failure"
        );
    }

    #[test]
    fn restore_cannot_reclaim_a_newer_click_external_restore_or_focus_change() {
        let mut request = PendingRestore {
            generation: 7,
            foreground: 10,
            dock_hwnd: 1,
            ignored_foreground: 0,
        };
        assert!(request.still_pending(7, 20, true, 10, false));
        assert!(request.still_pending(7, 20, true, 1, true));
        assert!(!request.still_pending(8, 20, true, 10, false));
        assert!(!request.still_pending(7, 20, false, 20, false));
        assert!(!request.still_pending(7, 20, true, 30, false));
    }

    #[test]
    fn switch_retarget_and_failed_capture_never_imply_focus() {
        let mut tracked = 10;
        assert!(restore_interrupted_by_foreground(
            &mut tracked,
            30,
            false,
            1,
            20,
            0
        ));
        for observed in [0, 1, 10, 30] {
            assert!(!verified_restore(20, 1, observed));
        }
        assert!(verified_restore(20, 1, 20));
    }

    #[test]
    fn genie_is_wanted_only_with_the_effect_on_and_motion_allowed() {
        let mut settings = opentaskbar_core::settings::DockSettings {
            genie_effect: true,
            animations_enabled: true,
            focus_mode: false,
            ..Default::default()
        };
        assert!(genie_wanted_with_os(&settings, true));
        assert!(!genie_wanted_with_os(&settings, false));
        settings.focus_mode = true;
        assert!(!genie_wanted_with_os(&settings, true));
        settings.focus_mode = false;
        settings.animations_enabled = false;
        assert!(!genie_wanted_with_os(&settings, true));
        settings.animations_enabled = true;
        settings.genie_effect = false;
        assert!(!genie_wanted_with_os(&settings, true));
    }
}
