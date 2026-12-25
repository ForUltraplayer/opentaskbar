#![allow(clippy::borrow_as_ptr)]
use crate::flyout::*;

pub const WM_MOUSELEAVE: u32 = 0x02A3;
pub const WM_MOUSEHWHEEL: u32 = 0x020E;
pub const DWMWCP_ROUND: u32 = 2;
pub const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
pub const MAX_FLYOUT_H_DIPS: f32 = 520.0;
pub const FLYOUT_PAD_DIPS: f32 = 16.0;
pub const TIMER_ANIM: usize = 1;
pub const TIMER_DISMISS: usize = 2;
/// Live widget tick. Deliberately distinct from animation/dismiss so a data
/// refresh can never start (or cancel) the close animation.
pub const TIMER_LIVE: usize = 3;
/// Deferred focus-loss close: gives a Win+Shift+S / Snipping Tool overlay time
/// to become the foreground window so the flyout stays visible in the capture.
pub const TIMER_BLUR_CLOSE: usize = 4;
/// Once-a-second tick of the owner's background repaint hook (see
/// [`with_background_tick`]); handled by the message loop itself.
pub const TIMER_BACKGROUND_TICK: usize = 6;
pub const BACKGROUND_TICK_MS: u32 = 1000;

/// Where a flyout's background tick goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackgroundTickRoute {
    /// The hook installed by [`with_background_tick`].
    #[default]
    Hook,
    /// The live callback, as [`LiveEvent::Background`].
    LiveCallback,
}

thread_local! {
    /// Thin pointer to the installed hook's `&mut dyn FnMut()` (see
    /// [`with_background_tick`]); null when none is installed.
    static BACKGROUND_TICK: std::cell::Cell<*mut ()> = const { std::cell::Cell::new(std::ptr::null_mut()) };
}

/// Runs `body` with `tick` installed as the background hook: while a flyout's
/// modal loop runs inside `body`, it calls `tick` about once a second, so the
/// owner can keep time-driven surfaces (the dock clock) moving even though its
/// own timers wait for the flyout to close.
pub fn with_background_tick<R>(mut tick: &mut dyn FnMut(), body: impl FnOnce() -> R) -> R {
    struct Restore(*mut ());
    impl Drop for Restore {
        fn drop(&mut self) {
            BACKGROUND_TICK.with(|hook| hook.set(self.0));
        }
    }
    let ptr = (&raw mut tick).cast::<()>();
    let _restore = Restore(BACKGROUND_TICK.with(|hook| hook.replace(ptr)));
    body()
}

pub fn has_background_tick() -> bool {
    BACKGROUND_TICK.with(|hook| !hook.get().is_null())
}

/// Calls the background hook once. The hook is taken out while it runs, so a
/// flyout opened from inside it cannot re-enter it.
pub fn run_background_tick() {
    let ptr = BACKGROUND_TICK.with(|hook| hook.replace(std::ptr::null_mut()));
    if ptr.is_null() {
        return;
    }
    // SAFETY: a non-null hook points at the `&mut dyn FnMut()` local of a
    // `with_background_tick` frame further up this thread's stack, which stays
    // alive (and otherwise unused) until that frame restores the previous hook.
    let tick = unsafe { &mut *ptr.cast::<&mut dyn FnMut()>() };
    tick();
    BACKGROUND_TICK.with(|hook| {
        if hook.get().is_null() {
            hook.set(ptr);
        }
    });
}

/// One second matches the clock's second hand, the stopwatch/countdown display,
/// stats sampling and the network speed-test progress (no sub-second repaint).
pub const LIVE_TICK_MS: u32 = 1000;
/// One-minute cadence for slow period-progress flyouts that never need 1 s ticks.
pub const LIVE_MINUTE_TICK_MS: u32 = 60_000;
/// Sub-second cadence for live centiseconds and the charging cell's flow.
pub const LIVE_FAST_TICK_MS: u32 = 100;
pub const DISMISS_POLL_MS: u32 = 45;
pub const HOVER_LEAVE_GRACE: Duration = Duration::from_millis(240);
/// A flyout that just closed must not immediately reopen from the same click that
/// dismissed it. 350 ms covers the release side of a double-click and the reference
/// `DockFlyout` toggle-close window without swallowing a genuine later click.
pub const REOPEN_SUPPRESSION_WINDOW: Duration = Duration::from_millis(350);
pub const OPEN_ANIM_MS: f32 = 165.0;
pub const CLOSE_ANIM_MS: f32 = 130.0;
pub const HEIGHT_ANIM_MS: f32 = 160.0;
pub const SLIDE_OFFSET_DIPS: f32 = 10.0;
/// Private message posted by the WH_MOUSE_LL hook for every button click. The
/// hook itself must never call `WindowFromPoint`/`GetClassNameW`: a hung foreign
/// window would block the low-level hook and freeze the whole system's input.
/// Coordinates travel in (wparam, lparam); the UI-thread wndproc performs the
/// #32768 class check and keeps the flyout alive while that menu is open.
// WM_APP+2 is the dock's WM_APP_ICONS message; use the private WM_APP+9 slot
// so a cross-window post can never land in the dock's icon handler.
pub const WM_APP_MENU_CANDIDATE: u32 = 0x8009;
/// Async worker -> live flyout wakeup message (`LiveUpdateHandle::notify`).
pub const WM_APP_LIVE_UPDATE: u32 = 0x800A;

/// Tracks the native `WM_COMMAND`/`#32768` context menu opened from a flyout.
pub static EXTERNAL_MENU_ACTIVE: AtomicBool = AtomicBool::new(false);
pub static HOOK_TARGET: AtomicUsize = AtomicUsize::new(0);

/// Clears the low-level-hook target only when `session_hwnd` still owns it.
/// A nested flyout session runs its whole modal loop inside the outer session's
/// loop, so its teardown would otherwise zero a target it never armed and
/// orphan the outer tray flyout's still-installed `WH_MOUSE_LL` hook.
pub fn release_hook_target(target: &AtomicUsize, session_hwnd: usize) -> bool {
    target
        .compare_exchange(session_hwnd, 0, Ordering::Release, Ordering::Relaxed)
        .is_ok()
}

pub static FLYOUT_ANIMATIONS_ENABLED: AtomicBool = AtomicBool::new(true);
/// Target FPS (`0` = auto / monitor refresh rate).
pub static FLYOUT_TARGET_FPS: AtomicU32 = AtomicU32::new(0);

/// Synchronizes flyout open/close motion with `DockSettings.animations_enabled` and `animation_fps`.
pub fn set_motion_prefs(animations_enabled: bool, target_fps: u32) {
    FLYOUT_ANIMATIONS_ENABLED.store(animations_enabled, Ordering::Relaxed);
    FLYOUT_TARGET_FPS.store(target_fps, Ordering::Relaxed);
}

/// Whether decorative flyout animations (such as open-only weather precipitation
/// cues) are allowed, honoring both the in-app toggle and OS reduced-motion.
#[must_use]
pub fn decorative_motion_enabled() -> bool {
    FLYOUT_ANIMATIONS_ENABLED.load(Ordering::Relaxed)
        && opentaskbar_platform::win32_helpers::client_area_animations_enabled()
}

/// Pure open-from-source animation frame: returns `(opacity, dx_px, dy_px)` for
/// `elapsed_ms` since the flyout opened along `edge`. Under reduced motion
/// (`!animate`) or once `elapsed_ms >= OPEN_ANIM_MS`, snaps cleanly to `(1.0, 0, 0)`.
#[must_use]
pub fn flyout_open_motion_frame(
    edge: FlyoutEdge,
    elapsed_ms: f32,
    slide_px: i32,
    animate: bool,
) -> (f32, i32, i32) {
    if !animate || slide_px == 0 {
        return (1.0, 0, 0);
    }
    let t = (elapsed_ms / OPEN_ANIM_MS).clamp(0.0, 1.0);
    let alpha = 1.0 - (1.0 - t).powi(3);
    let remaining = ((1.0 - alpha) * slide_px as f32).round() as i32;
    let (dx, dy) = slide_offset(edge, remaining);
    (alpha, dx, dy)
}

/// Smooth content-driven height interpolation for live flyout updates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeightTransition {
    pub from_h_px: i32,
    pub to_h_px: i32,
    pub started: Instant,
    pub duration_ms: f32,
}

impl HeightTransition {
    #[must_use]
    pub fn new(from_h_px: i32, to_h_px: i32, started: Instant) -> Self {
        Self {
            from_h_px,
            to_h_px,
            started,
            duration_ms: HEIGHT_ANIM_MS,
        }
    }

    /// Samples the eased height at `now`, returning `(current_height_px, finished)`.
    #[must_use]
    pub fn sample_at(&self, now: Instant) -> (i32, bool) {
        if self.duration_ms <= 0.0 || self.from_h_px == self.to_h_px {
            return (self.to_h_px, true);
        }
        let elapsed_ms = now.saturating_duration_since(self.started).as_secs_f32() * 1000.0;
        let t = (elapsed_ms / self.duration_ms).clamp(0.0, 1.0);
        if t >= 1.0 {
            return (self.to_h_px, true);
        }
        let eased = 1.0 - (1.0 - t).powi(3);
        let cur = self.from_h_px as f32 + (self.to_h_px - self.from_h_px) as f32 * eased;
        (cur.round() as i32, false)
    }
}

/// Computes the anchor-preserving top-left `(x, y)` for a flyout resizing to
/// `height_px`: bottom-anchored docks grow upward from the bottom edge,
/// top-anchored docks grow downward from the top edge, and side docks stay
/// clamped inside `screen` minus `margin`.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn flyout_origin_for_height(
    edge: FlyoutEdge,
    use_anchor: bool,
    screen: &RECT,
    anchor_x: i32,
    anchor_y: i32,
    width_px: i32,
    height_px: i32,
    current_x: i32,
    current_y: i32,
    current_h: i32,
    margin: i32,
) -> (i32, i32) {
    if use_anchor {
        flyout_origin(
            edge, screen, anchor_x, anchor_y, width_px, height_px, margin,
        )
    } else {
        let left = screen.left + margin;
        let max_x = (screen.right - width_px - margin).max(left);
        let nx = current_x.clamp(left, max_x);
        let top = screen.top + margin;
        let max_y = (screen.bottom - height_px - margin).max(top);
        let raw_y = match edge {
            FlyoutEdge::Bottom => current_y + current_h - height_px,
            _ => current_y,
        };
        (nx, raw_y.clamp(top, max_y))
    }
}

/// Pure timer interval for a given target FPS. `0` means auto: ~60 Hz instead
/// of the old 125 Hz, halving the SetWindowPos + SetLayeredWindowAttributes
/// load on the dock UI thread (which also hosts the low-level input hooks).
#[must_use]
pub fn anim_interval_for_fps(fps: u32) -> u32 {
    if fps == 0 {
        16
    } else {
        (1000 / fps.max(15)).max(4)
    }
}

pub fn flyout_anim_interval_ms() -> u32 {
    anim_interval_for_fps(FLYOUT_TARGET_FPS.load(Ordering::Relaxed))
}

pub fn external_context_menu_active() -> bool {
    EXTERNAL_MENU_ACTIVE.load(Ordering::Acquire)
}

/// Keeps a flyout open while an externally drawn tray menu (Qt/Electron/walk)
/// owns the foreground. Such a menu opens asynchronously in the target
/// process, after the right-click callback has returned, so the short
/// suppression used for the dock's own menus cannot cover it. The existing
/// menu-candidate hook clears this on the next outside click.
pub fn hold_external_context_menu() {
    EXTERNAL_MENU_ACTIVE.store(true, Ordering::Release);
}

/// Physical work area (`rcWork`) of the monitor nearest to `(x, y)`, plus that
/// monitor's effective DPI scale when it can be read. The work area excludes the
/// Windows taskbar and other app bars, so popups sized and clamped against it never
/// hide their bottom controls behind them or past a screen edge.
pub fn monitor_work_area_at(x: i32, y: i32) -> (RECT, Option<f32>) {
    // SAFETY: plain monitor queries into stack-owned out-parameters.
    unsafe {
        let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if !hmon.is_null() && GetMonitorInfoW(hmon, &mut info) != 0 {
            info.rcWork
        } else {
            let (w, h) = win32::primary_screen_px();
            RECT {
                right: w,
                bottom: h,
                ..Default::default()
            }
        };
        let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
        let dpi = (!hmon.is_null()
            && GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) == 0
            && dpi_x > 0)
            .then_some(dpi_x as f32 / 96.0);
        (work, dpi)
    }
}

/// [`monitor_work_area_at`] plus the DPI to lay out for: the monitor's own
/// scale when it is known and sane, otherwise `fallback` (usually the owner
/// window's DPI), never below 0.5.
pub fn monitor_work_area_and_dpi(x: i32, y: i32, fallback: impl FnOnce() -> f32) -> (RECT, f32) {
    let (work, monitor_dpi) = monitor_work_area_at(x, y);
    let dpi = monitor_dpi
        .filter(|d| d.is_finite() && *d > 0.0)
        .unwrap_or_else(fallback)
        .max(0.5);
    (work, dpi)
}

/// Dock edge the flyout is anchored to. `Bottom` docks open upward, `Top` docks
/// (Dynamic Island) open downward directly below the anchor, side docks sideways.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]

pub enum FlyoutEdge {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
}

/// Optional `DockFlyout` lifecycle / placement behavior. Existing constructors keep their
/// defaults so widget call sites are unaffected.
#[derive(Clone, Copy, Debug)]
pub struct FlyoutOptions {
    pub stays_open: bool,
    /// Set by [`FlyoutOptions::with_edge`]: the explicit dock/island anchor wins over a
    /// stale journaled position, and the popup only uses the room on its side of it.
    pub(crate) use_anchor_position: bool,
    pub retain_for_external_context_menu: bool,
    pub edge: FlyoutEdge,
    /// Soft-shadow preference kept for call-site compatibility. The popup never
    /// uses `CS_DROPSHADOW` (a square shadow behind rounded corners); its shadow
    /// comes from the DWM rounded-corner frame.
    pub shadow_rings: u8,
    /// Opt-in mouse-wheel stepping for one `AudioSliderSection`: `(slider_id, ratio per detent)`.
    /// Wheel detents over that slider emit `LiveEvent::Slider` instead of scrolling the popup.
    pub wheel_slider: Option<(u32, f32)>,
    /// Opt-in mouse-wheel stepping for any slider in the flyout (`ratio per detent`),
    /// emitting `LiveEvent::Wheel` for the hovered slider instead of scrolling the popup.
    pub wheel_any_slider_step: Option<f32>,
    /// Who answers the once-a-second background tick (see
    /// [`with_background_tick`]).
    pub background_tick: BackgroundTickRoute,
}

/// Window class of every dock flyout.
pub const FLYOUT_CLASS_NAME: &str = "OpenTaskBarFlyout";
/// Class style of every dock flyout: deliberately without `CS_DROPSHADOW`.
pub const FLYOUT_CLASS_STYLE: u32 = windows_sys::Win32::UI::WindowsAndMessaging::CS_DBLCLKS;

impl Default for FlyoutOptions {
    fn default() -> Self {
        Self {
            stays_open: false,
            use_anchor_position: false,
            retain_for_external_context_menu: false,
            edge: FlyoutEdge::Bottom,
            shadow_rings: 4,
            wheel_slider: None,
            wheel_any_slider_step: None,
            background_tick: BackgroundTickRoute::Hook,
        }
    }
}

impl FlyoutOptions {
    /// Tray / background-app flyout: each `AppRow` may open the target app's own
    /// native context menu, so arm the #32768 retention hook (`dock/tray.rs`).
    #[must_use]
    pub fn tray() -> Self {
        Self {
            retain_for_external_context_menu: true,
            ..Self::default()
        }
    }

    /// Folder stack / app group flyout: clicking outside or re-clicking the
    /// dock item dismisses the popup cleanly like any other dock flyout.
    #[must_use]
    pub fn stack() -> Self {
        Self {
            stays_open: false,
            ..Self::default()
        }
    }

    /// Fluent builder: the live callback answers [`LiveEvent::Background`].
    #[must_use]
    pub const fn with_background_events(mut self) -> Self {
        self.background_tick = BackgroundTickRoute::LiveCallback;
        self
    }

    /// Fluent builder: anchor the popup to the invoking dock `edge`. The explicit
    /// anchor then takes precedence over any journaled position for this tag.
    #[must_use]
    pub const fn with_edge(mut self, edge: FlyoutEdge) -> Self {
        self.edge = edge;
        self.use_anchor_position = true;
        self
    }

    /// Fluent builder: wheel detents over slider `id` step its ratio by `step` (see
    /// [`FlyoutOptions::wheel_slider`]).
    #[must_use]
    pub const fn with_wheel_slider(mut self, id: u32, step: f32) -> Self {
        self.wheel_slider = Some((id, step));
        self
    }

    /// Fluent builder: wheel detents over any slider in the flyout step its ratio by `step`
    /// (see [`FlyoutOptions::wheel_any_slider_step`]).
    #[must_use]
    pub const fn with_wheel_any_slider(mut self, step: f32) -> Self {
        self.wheel_any_slider_step = Some(step);
        self
    }

    /// Whether the explicit anchor wins over a journaled position.
    #[must_use]
    pub const fn uses_anchor_position(&self) -> bool {
        self.use_anchor_position
    }
}

/// Per-target close timestamps. A global "last closed" slot wrongly suppresses
/// a different widget opened right after another one closed (e.g. switching from
/// the clock flyout to the tray flyout), so each tag owns its own one-shot entry.
pub static LAST_CLOSED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

pub fn last_closed_lock() -> &'static Mutex<HashMap<String, Instant>> {
    LAST_CLOSED.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Pure timing policy, kept separate from the global map so it can be tested with
/// synthetic timestamps. The entry is *consumed* by the caller after a hit.
#[must_use]
pub fn suppression_window_hit(recorded_at: Option<Instant>, now: Instant) -> bool {
    recorded_at.is_some_and(|at| now.duration_since(at) < REOPEN_SUPPRESSION_WINDOW)
}

/// Consumes the one-shot suppression entry for `tag`, if it is still fresh.
pub fn should_suppress_reopen(tag: &str) -> bool {
    if tag.is_empty() {
        return false;
    }
    let now = Instant::now();
    if let Ok(mut guard) = last_closed_lock().lock() {
        let hit = suppression_window_hit(guard.get(tag).copied(), now);
        guard.remove(tag);
        return hit;
    }
    false
}

pub fn record_closed(tag: &str) {
    if tag.is_empty() {
        return;
    }
    if let Ok(mut guard) = last_closed_lock().lock() {
        // Bound the map: drop entries that can no longer suppress anything.
        guard.retain(|_, at| at.elapsed() < REOPEN_SUPPRESSION_WINDOW * 2);
        guard.insert(tag.to_owned(), Instant::now());
    }
}

/// An external native menu (#32768) owns focus while it is on screen. The flyout
/// must stay open through that blur even when it was not opened with `stays_open`.
#[must_use]
pub fn stays_open_for_external_menu(menu_active: bool, base_stays_open: bool) -> bool {
    menu_active || base_stays_open
}

/// Pure WM_CLOSE policy: close requests commit the in-place editor and start the
/// close animation (which owns the modal-loop exit). A repeated close is ignored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WmCloseAction {
    Ignore,
    BeginClose,
}

#[must_use]
pub fn wm_close_action(msg: u32, already_closing: bool) -> WmCloseAction {
    if msg == WM_CLOSE && !already_closing {
        WmCloseAction::BeginClose
    } else {
        WmCloseAction::Ignore
    }
}

/// Only widgets with time-varying state accept a periodic tick. Other live
/// flyouts (audio, quick settings, device lists) deliberately answer
/// unknown events with `LiveOutcome::Close`; ticking them would dismiss them.
#[must_use]
pub fn live_tick_tag(tag: &str) -> bool {
    tag.starts_with("aiusage_")
        || matches!(
            tag,
            "clock"
                | "stats"
                | "focus"
                | "battery"
                | "stopwatch"
                | "countdown"
                | "netspeed"
                | "media"
                | "awake"
                | "quicknotes"
                | "stockmarket"
                | "crypto"
                | "gitstatus"
                | "githubactivity"
                | "weather"
                | "dayprogress"
                | "weekprogress"
                | "monthprogress"
                | "yearprogress"
                | "screentime"
        )
}

/// A live tick must not repaint (or re-layout) a flyout that is already closing,
/// and a plain non-live flyout has no callback to answer `LiveEvent::Update`.
#[must_use]
pub fn live_tick_allowed(closing: bool, has_live_callback: bool) -> bool {
    !closing && has_live_callback
}

/// `true` when the text looks like a live centisecond readout (`mm:ss.cc`).
#[must_use]
pub fn is_centisecond_text(text: &str) -> bool {
    text.contains(':') && text.contains('.')
}

/// `true` when `spec` shows a centisecond display (e.g. a stopwatch
/// `mm:ss.cc` hero or lap row).
#[must_use]
fn spec_shows_centiseconds(spec: &FlyoutSpec) -> bool {
    spec.blocks.iter().any(|block| match block {
        FlyoutBlock::Hero { value, .. } => is_centisecond_text(value),
        FlyoutBlock::StopwatchHero { .. } => true,
        FlyoutBlock::StatRow { value, .. } => is_centisecond_text(value),
        _ => false,
    })
}

/// `true` when the spec's primary action button currently reads "Pause",
/// i.e. the centisecond timer behind it is running.
#[must_use]
fn spec_timer_is_running(spec: &FlyoutSpec) -> bool {
    let pause_label = loc::t(loc::Key::TimedWidgetPause);
    spec.blocks.iter().any(|block| {
        matches!(block, FlyoutBlock::ButtonBar(buttons)
            if buttons.iter().any(|FlyoutButton { label, .. }| *label == pause_label))
    })
}

/// Delay until the next live tick. The 1 s cadence lands just after each
/// wall-clock second (`subsec_ms` into the current one on `GetLocalTime`), so
/// clocks drawn on it never show a second twice or skip one; faster cadences
/// run as they are.
#[must_use]
pub const fn live_tick_delay_ms(interval: u32, subsec_ms: u32) -> u32 {
    if interval == LIVE_TICK_MS {
        LIVE_TICK_MS - (subsec_ms % 1000) + 30
    } else {
        interval
    }
}

/// [`live_tick_delay_ms`] for the current `GetLocalTime` moment, matching the
/// dock's seconds clock so flyout and dock tick on the same second boundary.
#[must_use]
pub fn live_tick_delay_now(interval: u32) -> u32 {
    if interval != LIVE_TICK_MS {
        return interval;
    }
    let mut now = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    // SAFETY: GetLocalTime fills the SYSTEMTIME on the stack.
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&raw mut now) };
    live_tick_delay_ms(interval, u32::from(now.wMilliseconds))
}

/// Live tick interval for a live flyout showing `spec`, or `None` when the
/// flyout must not tick at all. A running stopwatch repaints at
/// [`LIVE_FAST_TICK_MS`] so the hundredths stay live; an idle or paused
/// stopwatch shows a frozen readout, so it disarms the timer entirely (0-FPS
/// idle) until Start/Resume re-arms it. Day-progress flyouts tick once per
/// minute. The charging cell repaints at the fast cadence while flowing.
/// Other live flyouts keep the 1 s cadence. Pure spec-driven
/// policy, so the `FlyoutSpec` contract stays unchanged.
#[must_use]
pub fn live_tick_ms_for_spec(spec: &FlyoutSpec) -> Option<u32> {
    use crate::atmosphere::{SurfaceAtmosphere, TimerMood};
    if let Some(panel) = spec.blocks.iter().find_map(|block| match block {
        FlyoutBlock::ScreenTimePanel(panel) => Some(panel),
        _ => None,
    }) {
        // Historical days and paused tracking are static (0 wakeups); today's
        // minute-granular summary refreshes once per minute while open.
        return (!panel.tracking_paused && panel.selected_day == 6).then_some(LIVE_MINUTE_TICK_MS);
    }
    if let Some(
        SurfaceAtmosphere::DayProgress(_)
        | SurfaceAtmosphere::WeekProgress
        | SurfaceAtmosphere::MonthProgress
        | SurfaceAtmosphere::YearProgress,
    ) = spec.atmosphere
    {
        return Some(LIVE_MINUTE_TICK_MS);
    }
    if let Some(SurfaceAtmosphere::Battery { flowing, .. }) = spec.atmosphere {
        return Some(if flowing {
            LIVE_FAST_TICK_MS
        } else {
            LIVE_TICK_MS
        });
    }
    if let Some(SurfaceAtmosphere::Stopwatch(mood)) = spec.atmosphere {
        return (mood == TimerMood::Running).then_some(LIVE_FAST_TICK_MS);
    }
    if let Some(SurfaceAtmosphere::Weather(kind, _)) = spec.atmosphere {
        let has_motion = matches!(
            kind,
            opentaskbar_widgets::telemetry::WeatherKind::Rain
                | opentaskbar_widgets::telemetry::WeatherKind::Snow
                | opentaskbar_widgets::telemetry::WeatherKind::Storm
        );
        return (has_motion && decorative_motion_enabled()).then_some(LIVE_FAST_TICK_MS);
    }
    if spec_shows_centiseconds(spec) {
        // Running timers repaint fast; idle and paused timers are frozen.
        return spec_timer_is_running(spec).then_some(LIVE_FAST_TICK_MS);
    }
    Some(LIVE_TICK_MS)
}

/// Parses a stopwatch readout (`mm:ss.cc` or `h:mm:ss.cc`) into elapsed
/// centiseconds, so the header dial places its hands from the same text the
/// hero shows. Returns `None` for any other text.
#[must_use]
pub fn stopwatch_elapsed_cs(text: &str) -> Option<u64> {
    let (clock, cs) = text.trim().rsplit_once('.')?;
    if cs.len() != 2 || !cs.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let cs: u64 = cs.parse().ok()?;
    let mut secs = 0_u64;
    let mut parts = 0_usize;
    for part in clock.split(':') {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let value: u64 = part.parse().ok()?;
        secs = secs.checked_mul(60)?.checked_add(value)?;
        parts += 1;
    }
    let elapsed = secs.saturating_mul(100).saturating_add(cs);
    (2..=3).contains(&parts).then_some(elapsed)
}

/// Straight BGRA32 icon payload for `FlyoutBlock::ActionRow` / `AppRow`.
#[derive(Clone, Debug, PartialEq)]
pub struct FlyoutIcon {
    pub width: u32,
    pub height: u32,
    /// Shared pixel buffer: snapshots and rows clone an icon without copying
    /// the payload, and a caller that wants to mutate it must copy first.
    pub bgra: std::sync::Arc<[u8]>,
}

/// One row of a [`FlyoutBlock::ProcessTable`]: process icon + name, CPU share
/// of total machine CPU when known, GPU share when the GPU counter provided
/// one, and formatted working-set size.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcessTableRow {
    pub icon: Option<FlyoutIcon>,
    pub label: String,
    pub cpu: Option<String>,
    pub gpu: Option<String>,
    pub memory: String,
    /// Proportional load in `0.0..=1.0` drawn as a tinted bar behind the
    /// rightmost (memory) value cell.
    pub share: Option<f32>,
    /// Segoe Fluent Icons code point drawn when `icon` is `None`.
    pub fallback_glyph: Option<u16>,
    /// Optional color override for the CPU column text.
    pub col1_color: Option<Rgb>,
    /// Optional color override for the rightmost (memory) column text.
    pub col2_color: Option<Rgb>,
}

/// One tab of a [`FlyoutBlock::MetricTabs`] row: label, value, accent and
/// selection state.
#[derive(Clone, Debug, PartialEq)]
pub struct MetricTab {
    pub id: u32,
    pub label: String,
    pub value: String,
    pub accent: Rgb,
    pub selected: bool,
}

/// One column of a [`FlyoutBlock::TrafficSplit`]: a labeled, area-filled
/// sparkline over its current speed and cumulative total.
#[derive(Clone, Debug, PartialEq)]
pub struct TrafficColumn {
    pub label: String,
    pub speed: String,
    pub total: String,
    pub samples: Vec<f32>,
    pub accent: Rgb,
}

/// Which column of a [`FlyoutBlock::ProcessTable`] is sorted (descending).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProcessTableSort {
    Name,
    Cpu,
    Gpu,
    #[default]
    Memory,
}

/// Column widths (DIPs) shared by `ProcessTable` paint and hit-testing so the
/// clickable headers always line up with the drawn columns.
pub const PROCESS_TABLE_CPU_WIDTH_DIPS: f32 = 64.0;
pub const PROCESS_TABLE_GPU_WIDTH_DIPS: f32 = 52.0;
pub const PROCESS_TABLE_MEMORY_WIDTH_DIPS: f32 = 80.0;
pub const PROCESS_TABLE_HEADER_HEIGHT_DIPS: f32 = 36.0;
pub const PROCESS_TABLE_ROW_HEIGHT_DIPS: f32 = 44.0;
/// Rows shown before the table body scrolls internally. The table keeps the
/// header fixed and scrolls only its rows, never the whole flyout.
pub const PROCESS_TABLE_MAX_VISIBLE_ROWS: usize = 7;

/// Action returned by `show_flyout_interactive`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlyoutAction {
    Primary(u32),
    Secondary(u32),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum TrayPress {
    /// No button or contact is being tracked.
    #[default]
    Idle,
    /// The press hit nothing, or what it hit has since left the flyout.
    Nothing,
    Target(u32),
}

impl TrayPress {
    fn on(target: Option<u32>) -> Self {
        target.map_or(Self::Nothing, Self::Target)
    }
}

/// Row identity across a native mouse click sequence. Windows owns the time
/// and distance thresholds, so the first release can be delivered immediately.
#[derive(Default)]
pub struct TrayClickState {
    last_released: Option<u32>,
    double_pressed: Option<u32>,
    /// Target under the pointer when a button or contact went down.
    pressed: TrayPress,
}

impl TrayClickState {
    /// Preserve a gesture through a refresh only when its row has an
    /// unambiguous identity in both snapshots.
    pub fn remap_rows(&mut self, previous: &FlyoutSpec, next: &FlyoutSpec) {
        if previous == next {
            return;
        }
        let remap = |id| remap_flyout_target(previous, next, id);
        self.last_released = self.last_released.and_then(remap);
        self.double_pressed = self.double_pressed.and_then(remap);
        if let TrayPress::Target(id) = self.pressed {
            self.pressed = TrayPress::on(remap(id));
        }
    }

    /// Records the target a mouse button or touch contact went down on.
    pub fn arm(&mut self, target: Option<u32>) {
        self.pressed = TrayPress::on(target);
    }

    pub fn disarm(&mut self) {
        self.pressed = TrayPress::Idle;
    }

    /// Ends the tracked press. `false` means the release landed on a target
    /// other than the pressed one and must not activate anything.
    pub fn accepts_release(&mut self, target: Option<u32>) -> bool {
        match std::mem::take(&mut self.pressed) {
            TrayPress::Idle => true,
            pressed => target.is_none_or(|id| pressed == TrayPress::Target(id)),
        }
    }

    pub fn press(&mut self, hit: Option<u32>, double_click: bool) {
        self.double_pressed = self
            .last_released
            .take()
            .filter(|&id| double_click && hit == Some(id));
    }

    pub fn release(&mut self, hit: Option<u32>) -> Option<LiveEvent> {
        let double_pressed = self.double_pressed.take();
        self.last_released = None;
        let id = hit?;
        if double_pressed == Some(id) {
            Some(LiveEvent::DoubleClick(id))
        } else {
            self.last_released = Some(id);
            Some(LiveEvent::Click(id))
        }
    }
}

/// Whether `spec` is the manage (list) view of the Background Apps flyout.
pub(crate) fn is_tray_manage_view(spec: &FlyoutSpec) -> bool {
    matches!(spec.blocks.first(), Some(FlyoutBlock::HeaderAction { .. }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FlyoutTargetOwner<S> {
    /// A target with a stable identity across spec refreshes.
    Identity(S),
    /// A target without one: only the same id under the same name matches.
    Unidentified(u32, S),
    /// A target whose id is stable for the flyout's lifetime (buttons,
    /// action rows, stack rows and editable titles).
    Action(u32),
}

/// What a flyout hit target stands for. Target ids of tray icons and group
/// tiles are positional, so anything that outlives a refresh compares keys
/// instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FlyoutTargetKey<S> {
    /// Tray manage (list) view; always false for other flyouts.
    manage: bool,
    owner: FlyoutTargetOwner<S>,
    /// Primary area, pin, end task or close of a tray list row.
    slot: u8,
}

impl FlyoutTargetKey<&str> {
    pub(crate) const fn action(id: u32) -> Self {
        Self {
            manage: false,
            owner: FlyoutTargetOwner::Action(id),
            slot: 0,
        }
    }

    pub(crate) const fn action_id(self) -> Option<u32> {
        match self.owner {
            FlyoutTargetOwner::Action(id) => Some(id),
            _ => None,
        }
    }

    pub(crate) fn to_owned_key(self) -> FlyoutTargetKey<String> {
        FlyoutTargetKey {
            manage: self.manage,
            owner: match self.owner {
                FlyoutTargetOwner::Identity(identity) => {
                    FlyoutTargetOwner::Identity(identity.to_owned())
                }
                FlyoutTargetOwner::Unidentified(id, name) => {
                    FlyoutTargetOwner::Unidentified(id, name.to_owned())
                }
                FlyoutTargetOwner::Action(id) => FlyoutTargetOwner::Action(id),
            },
            slot: self.slot,
        }
    }
}

impl FlyoutTargetKey<String> {
    pub(crate) fn as_key(&self) -> FlyoutTargetKey<&str> {
        FlyoutTargetKey {
            manage: self.manage,
            owner: match &self.owner {
                FlyoutTargetOwner::Identity(identity) => {
                    FlyoutTargetOwner::Identity(identity.as_str())
                }
                FlyoutTargetOwner::Unidentified(id, name) => {
                    FlyoutTargetOwner::Unidentified(*id, name.as_str())
                }
                FlyoutTargetOwner::Action(id) => FlyoutTargetOwner::Action(*id),
            },
            slot: self.slot,
        }
    }
}

/// Every `(id, key)` a flyout spec can expose as a hit target.
fn flyout_targets(spec: &FlyoutSpec) -> impl Iterator<Item = (u32, FlyoutTargetKey<&str>)> {
    let manage = is_tray_manage_view(spec);
    let action = move |id| FlyoutTargetKey {
        manage,
        owner: FlyoutTargetOwner::Action(id),
        slot: 0,
    };
    fn identified<'a>(
        manage: bool,
        id: u32,
        identity: Option<&'a str>,
        name: &'a str,
        slot: u8,
    ) -> FlyoutTargetKey<&'a str> {
        FlyoutTargetKey {
            manage,
            owner: identity.map_or(
                FlyoutTargetOwner::Unidentified(id, name),
                FlyoutTargetOwner::Identity,
            ),
            slot,
        }
    }
    spec.blocks.iter().flat_map(move |block| {
        let mut row = [None; 8];
        let mut screen_ids = 0..0;
        let mut wb_devices: &[WirelessFlyoutDevice] = &[];
        let mut wb_buds = 0..0u32;
        let mut cells: &[TrayIconCell] = &[];
        let mut tiles: &[AppTile] = &[];
        let mut buttons: &[FlyoutButton] = &[];
        match block {
            FlyoutBlock::AppRow {
                id,
                identity,
                title,
                pin_id,
                stop_id,
                close_id,
                ..
            } => {
                let slots = [Some(*id), Some(*pin_id), *stop_id, *close_id];
                for (slot, target) in (0_u8..).zip(slots) {
                    row[usize::from(slot)] = target.map(|target| {
                        (
                            target,
                            identified(manage, *id, identity.as_deref(), title.as_str(), slot),
                        )
                    });
                }
            }
            FlyoutBlock::HeaderAction { id, .. }
            | FlyoutBlock::ActionRow { id, .. }
            | FlyoutBlock::TextInput { id, .. } => row[0] = Some((*id, action(*id))),
            FlyoutBlock::EditableTitle { id, edit_id, .. } => {
                row[0] = Some((*id, action(*id)));
                row[1] = Some((*edit_id, action(*edit_id)));
            }
            FlyoutBlock::ScreenTimePanel(panel) => {
                screen_ids = 0..(7 + panel.apps.len().min(5) as u32);
            }
            FlyoutBlock::WirelessBatteryPanel(panel) => {
                match panel.view {
                    WirelessFlyoutView::Grid => {
                        row[0] = Some((
                            WIRELESS_BATTERY_BT_SETTINGS_ID,
                            action(WIRELESS_BATTERY_BT_SETTINGS_ID),
                        ));
                        if panel.devices.is_empty() {
                            row[4] = Some((
                                WIRELESS_BATTERY_EMPTY_ACTION_ID,
                                action(WIRELESS_BATTERY_EMPTY_ACTION_ID),
                            ));
                            row[5] = Some((
                                WIRELESS_BATTERY_EMPTY_BT_SETTINGS_ID,
                                action(WIRELESS_BATTERY_EMPTY_BT_SETTINGS_ID),
                            ));
                        } else {
                            let cap = panel.devices.len().min(32);
                            wb_devices = &panel.devices[..cap];
                        }
                    }
                    WirelessFlyoutView::Detail(idx) => {
                        row[0] = Some((WIRELESS_BATTERY_BACK_ID, action(WIRELESS_BATTERY_BACK_ID)));
                        row[3] = Some((
                            WIRELESS_BATTERY_DETAIL_HIDE_ID,
                            action(WIRELESS_BATTERY_DETAIL_HIDE_ID),
                        ));
                        row[4] =
                            Some((WIRELESS_BATTERY_CHART_ID, action(WIRELESS_BATTERY_CHART_ID)));
                        if let Some(dev) = panel.devices.get(idx)
                            && let Some(buds) = dev.earbuds.as_ref()
                        {
                            wb_buds = 0..(buds.len().min(3) as u32);
                        }
                    }
                }
                row[1] = Some((
                    WIRELESS_BATTERY_REFRESH_ID,
                    action(WIRELESS_BATTERY_REFRESH_ID),
                ));
                row[2] = Some((
                    WIRELESS_BATTERY_SETTINGS_ID,
                    action(WIRELESS_BATTERY_SETTINGS_ID),
                ));
                if panel.toast.is_some() {
                    row[6] = Some((
                        WIRELESS_BATTERY_UNDO_HIDE_ID,
                        action(WIRELESS_BATTERY_UNDO_HIDE_ID),
                    ));
                }
            }
            FlyoutBlock::TrayIconGrid(grid) => cells = grid,
            FlyoutBlock::AppTileGrid(grid) => tiles = grid,
            FlyoutBlock::ButtonBar(bar) => buttons = bar,
            _ => {}
        }
        row.into_iter()
            .flatten()
            .chain(screen_ids.map(move |index| {
                let id = if index < 7 {
                    SCREEN_TIME_DAY_BASE + index
                } else {
                    SCREEN_TIME_ROW_BASE + index - 7
                };
                (id, action(id))
            }))
            .chain(wb_buds.map(move |index| {
                let id = WIRELESS_BATTERY_BUD_TAB_BASE + index;
                (id, action(id))
            }))
            .chain(wb_devices.iter().enumerate().flat_map(move |(i, dev)| {
                let card_id = WIRELESS_BATTERY_CARD_BASE + i as u32;
                let hide_id = WIRELESS_BATTERY_HIDE_BASE + i as u32;
                [
                    (
                        card_id,
                        identified(
                            manage,
                            card_id,
                            Some(dev.key.as_str()),
                            dev.name.as_str(),
                            0,
                        ),
                    ),
                    (
                        hide_id,
                        identified(
                            manage,
                            hide_id,
                            Some(dev.key.as_str()),
                            dev.name.as_str(),
                            1,
                        ),
                    ),
                ]
            }))
            .chain(cells.iter().map(move |cell| {
                (
                    cell.id,
                    identified(
                        manage,
                        cell.id,
                        cell.identity.as_deref(),
                        cell.name.as_str(),
                        0,
                    ),
                )
            }))
            .chain(tiles.iter().map(move |tile| {
                // Group tiles carry no identity beyond their position and name.
                (
                    tile.id,
                    identified(manage, tile.id, None, tile.title.as_str(), 0),
                )
            }))
            .chain(
                buttons
                    .iter()
                    .map(move |button| (button.id, action(button.id))),
            )
    })
}

/// Key of the hit target `id` in `spec`.
pub(crate) fn flyout_target_key(spec: &FlyoutSpec, id: u32) -> Option<FlyoutTargetKey<&str>> {
    flyout_targets(spec).find_map(|(target, key)| (target == id).then_some(key))
}

/// Current id of `key` in `spec`, when exactly one target carries it.
pub(crate) fn flyout_target_id(spec: &FlyoutSpec, key: FlyoutTargetKey<&str>) -> Option<u32> {
    let mut matches = flyout_targets(spec).filter_map(|(id, other)| (other == key).then_some(id));
    let id = matches.next()?;
    matches.next().is_none().then_some(id)
}

/// Id that the target `id` of `previous` has in `next`, or `None` when it is
/// gone or can no longer be told apart from another target.
pub(crate) fn remap_flyout_target(
    previous: &FlyoutSpec,
    next: &FlyoutSpec,
    id: u32,
) -> Option<u32> {
    let key = flyout_target_key(previous, id)?;
    if flyout_target_id(previous, key) == Some(id) {
        return flyout_target_id(next, key);
    }
    // Targets sharing one identity keep their ids only while none of them changes.
    let ids = |spec: &FlyoutSpec| {
        flyout_targets(spec)
            .filter_map(|(id, other)| (other == key).then_some(id))
            .collect::<Vec<_>>()
    };
    (ids(previous) == ids(next)).then_some(id)
}

/// Input modality and cached tooltip text of the tray icon grid.
#[derive(Debug, Default)]
pub(crate) struct TrayGridUi {
    keyboard: bool,
    /// Last screen position of the pointer, to tell real movement from the
    /// mouse-move messages a resize or repaint produces.
    pointer: Option<(i32, i32)>,
    pub(crate) tooltip: TooltipFit,
}

impl TrayGridUi {
    pub(crate) const fn is_keyboard(&self) -> bool {
        self.keyboard
    }

    pub(crate) const fn keyboard_used(&mut self) {
        self.keyboard = true;
    }

    pub(crate) const fn pointer_used(&mut self) {
        self.keyboard = false;
    }

    /// Returns `true` when this movement took over from the keyboard.
    pub(crate) fn pointer_moved(&mut self, at: (i32, i32)) -> bool {
        if self.pointer.replace(at) == Some(at) {
            return false;
        }
        std::mem::take(&mut self.keyboard)
    }

    /// The icon that shows its name and hover fill: the focused one while the
    /// keyboard is in use, otherwise only what the pointer is over.
    pub(crate) const fn active_id(
        &self,
        hovered: Option<u32>,
        focused: Option<u32>,
    ) -> Option<u32> {
        if self.keyboard { focused } else { hovered }
    }
}

/// Last tooltip label fitted to a width, so repaints do not measure again.
#[derive(Debug, Default)]
pub(crate) struct TooltipFit {
    name: String,
    max_width: f32,
    fitted: String,
}

impl TooltipFit {
    pub(crate) fn fit(
        &mut self,
        name: &str,
        max_width: f32,
        mut measure: impl FnMut(&str) -> f32,
    ) -> &str {
        if self.name == name && self.max_width.to_bits() == max_width.to_bits() {
            return &self.fitted;
        }
        name.clone_into(&mut self.name);
        self.max_width = max_width;
        name.clone_into(&mut self.fitted);
        if measure(name) > max_width {
            let ends = opentaskbar_core::text::grapheme_boundaries(name);
            let shorten = |text: &mut String, end: usize| {
                text.clear();
                text.push_str(name[..end].trim_end());
                text.push('\u{2026}');
            };
            // Longest prefix that still fits together with the ellipsis.
            let (mut low, mut high) = (0, ends.len());
            while low + 1 < high {
                let middle = usize::midpoint(low, high);
                shorten(&mut self.fitted, ends[middle]);
                if measure(&self.fitted) <= max_width {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            shorten(&mut self.fitted, ends.get(low).copied().unwrap_or(0));
        }
        &self.fitted
    }
}

/// Interactive event dispatched to live flyouts (`show_flyout_live`).
///
/// Not `Copy`: `TextCommit` owns the committed text (C2 contract with widgets).
#[derive(Clone, Debug)]
pub enum LiveEvent {
    Click(u32),
    /// The clock's six-week window moved without changing the selected day.
    CalendarScroll(CalendarWeeks),
    /// A native mouse double-click on the primary area of a tray row.
    DoubleClick(u32),
    /// A dock update delivered through the tray's modal message loop.
    TrayOwnerMessage {
        message: u32,
        wparam: usize,
        lparam: isize,
    },
    /// Periodic WM_TIMER tick for widgets with time-varying state . The
    /// callback answers with `LiveOutcome::Update(spec)` from `live_spec()`.
    Update,
    /// The flyout is closing (dismiss, click outside, Escape, owner teardown).
    /// Handlers flush pending state such as an unsaved draft; the answer is
    /// ignored because the content is going away.
    Closing,
    /// Once-a-second background tick, sent only to callbacks that opted in with
    /// [`FlyoutOptions::with_background_events`]: the owner refreshes what its
    /// own timers would while the modal flyout runs. The flyout content stays
    /// as it is, so the callback answers [`LiveOutcome::Unchanged`].
    Background,
    Slider {
        id: u32,
        ratio: f32,
    },
    /// Mouse wheel over an opted-in slider. `step` is the ratio per `WHEEL_DELTA`
    /// detent and `delta` the raw wheel delta, so the widget applies it to its
    /// live state instead of the (possibly stale) spec ratio.
    Wheel {
        id: u32,
        step: f32,
        delta: i16,
    },
    /// The pointer released a (non-seek) slider after pressing or dragging it. Volume
    /// sliders answer with a short feedback sound at the new level, as the Windows
    /// volume flyout does.
    SliderEnd {
        id: u32,
    },
    /// Media timeline scrubbing — `ratio` is in `0.0..=1.0`.
    Seek {
        id: u32,
        ratio: f32,
    },
    /// Seek slider drag started (`ratio` is the press point). The widget owns the displayed
    /// position until [`LiveEvent::SeekEnd`]; no provider sample may overwrite it.
    SeekStart {
        id: u32,
        ratio: f32,
    },
    /// Seek slider drag ended. `ratio: None` keeps the last pointer position the widget already
    /// owns (capture loss without a matching button-up); `Some` commits the release position.
    SeekEnd {
        id: u32,
        ratio: Option<f32>,
    },
    /// A row of drag group `group` was dragged from index `from` to index `to`.
    Reorder {
        group: u32,
        from: usize,
        to: usize,
    },
    /// Text input committed with Enter (numeric inputs are clamped to their bounds).
    TextCommit {
        id: u32,
        text: String,
    },
    /// An in-place edit changed. Text areas use this for bounded draft recovery.
    TextChange {
        id: u32,
        text: String,
    },
    /// Files dropped onto a widget's explicit drop target.
    DropFiles {
        id: u32,
        paths: Vec<String>,
    },
}

/// Result of handling a `LiveEvent`: keep, update, or close the flyout.
pub enum LiveOutcome {
    KeepOpen,
    Update(FlyoutSpec),
    Close,
    CloseImmediately,
    /// Keep the current content (the answer to [`LiveEvent::Background`]).
    Unchanged,
}

/// Pure half of `dispatch_live`: resolves an outcome to the next spec. `None`
/// means "close the flyout". Keeping it separate lets tests verify the actual
/// decision (including calendar preservation on a periodic tick) without
/// creating a Win32 window.
pub fn resolve_live_outcome(
    current: &FlyoutSpec,
    outcome: LiveOutcome,
    is_tick: bool,
) -> Option<FlyoutSpec> {
    match outcome {
        LiveOutcome::KeepOpen => Some(current.clone()),
        LiveOutcome::Update(mut spec) => {
            if is_tick {
                preserve_calendar_navigation(current, &mut spec);
            }
            Some(spec)
        }
        LiveOutcome::Close | LiveOutcome::CloseImmediately => None,
        LiveOutcome::Unchanged => Some(current.clone()),
    }
}

/// Square image size in DIPs, clamped once for layout and paint.
#[must_use]
pub fn image_size_dips(value: f32) -> f32 {
    value.clamp(24.0, 160.0)
}

/// Semantic color mode for `FlyoutBlock::ProgressBar`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarTone {
    /// Always calm accent (`WidgetBlue` / `WidgetAccent`).
    Accent,
    /// High-is-critical utilization (`<75%` accent, `75-89%` amber, `>=90%` red).
    Usage,
    /// Low-is-critical remaining level (`<=15%` red, `<=30%` amber, `>30%` green).
    Level,
}

/// Declarative content block rendered inside the shared reference parity `DockFlyout`.
/// Drag group shared by all `AppTileGrid` tiles (grids are single-block).
pub const APP_TILE_GRID_GROUP: u32 = 1;

/// One thumbnail tile inside [`FlyoutBlock::ImageStrip`]: copy target (`id`),
/// per-thumbnail delete button (`delete_id`), and optional downscaled BGRA32 bitmap.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageStripItem {
    pub id: u32,
    pub delete_id: u32,
    pub label: String,
    pub thumbnail: Option<std::sync::Arc<FlyoutIcon>>,
}

/// One app tile inside [`FlyoutBlock::AppTileGrid`]: real icon above a short
/// name, with a running dot when the app has live windows.
#[derive(Clone, Debug, PartialEq)]
pub struct AppTile {
    pub id: u32,
    pub title: String,
    pub icon: Option<FlyoutIcon>,
    pub running: bool,
}

/// One icon of a [`FlyoutBlock::TrayIconGrid`]. `id` is both the primary action
/// id and the secondary (context menu) id.
#[derive(Clone, Debug, PartialEq)]
pub struct TrayIconCell {
    pub id: u32,
    /// Tray gesture identity, independent of the positional action id.
    pub identity: Option<String>,
    /// App name, shown as the tooltip and exposed as the accessible name.
    pub name: String,
    pub icon: Option<FlyoutIcon>,
}

/// One card inside a 2-column [`FlyoutBlock::SparkCardGrid`]: title, primary readout,
/// optional hardware/model subtitle, optional tinted badge (e.g. GPU temperature),
/// and an inline sparkline series (when empty, renders the value as a hero readout).
#[derive(Clone, Debug, PartialEq)]
pub struct SparkCard {
    pub title: String,
    pub value: String,
    pub subtitle: Option<String>,
    pub badge: Option<String>,
    pub series: Vec<f32>,
    pub accent: Rgb,
}

/// Compact annotations indexed by day of the displayed month.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CalendarLabel {
    pub text: &'static str,
    pub highlighted: bool,
    pub badge: &'static str,
}

/// Zoom level of [`FlyoutBlock::CalendarGrid`] (standard date-picker drill-up).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CalendarView {
    /// Six consecutive weeks, including neighbouring months.
    #[default]
    Days,
    /// 4×3 month picker for one year.
    Months,
    /// 4×3 year picker for one decade (`decade_start - 1 ..= decade_start + 10`).
    Years,
}

/// One button of a [`FlyoutBlock::ButtonBar`].
#[derive(Clone, Debug, PartialEq)]
pub struct FlyoutButton {
    pub id: u32,
    pub label: std::borrow::Cow<'static, str>,
    /// Drawn in the filled, selected style.
    pub primary: bool,
    /// Segoe Fluent Icons code point drawn before the label.
    pub glyph: Option<u16>,
    /// Disabled buttons render dimmed and register no hit target, so they can
    /// never be clicked or keyboard-focused.
    pub disabled: bool,
    /// Optional accent tint. A primary button fills with it; a secondary button
    /// draws a tinted outline and text.
    pub tone: Option<Rgb>,
    /// When `true` on a single-button bar, stretches across the full content width.
    pub full_width: bool,
    /// Optional explicit primary fill color (e.g. Pomodoro focus/break or blue accent).
    pub accent_override: Option<Rgb>,
}

impl FlyoutButton {
    #[must_use]
    pub fn new(id: u32, label: impl Into<std::borrow::Cow<'static, str>>, primary: bool) -> Self {
        Self {
            id,
            label: label.into(),
            primary,
            glyph: None,
            disabled: false,
            tone: None,
            full_width: false,
            accent_override: None,
        }
    }

    #[must_use]
    pub fn with_glyph(mut self, glyph: u16) -> Self {
        self.glyph = Some(glyph);
        self
    }

    #[must_use]
    pub const fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    #[must_use]
    pub const fn with_tone(mut self, tone: Rgb) -> Self {
        self.tone = Some(tone);
        self
    }

    #[must_use]
    pub const fn with_full_width(mut self, full_width: bool) -> Self {
        self.full_width = full_width;
        self
    }

    #[must_use]
    pub const fn with_accent(mut self, rgb: Rgb) -> Self {
        self.accent_override = Some(rgb);
        self
    }
}

/// Semantic state classification for [`FlyoutBlock::StateBanner`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlyoutStateKind {
    Loading,
    Empty,
    Stale,
    Error,
    Unconfigured,
}

/// One column in a weather [`FlyoutBlock::HourlyStrip`].
#[derive(Clone, Debug, PartialEq)]
pub struct HourlyForecastItem {
    pub label: String,
    pub glyph: u16,
    pub glyph_color: Rgb,
    pub temp: String,
    pub precip_pct: Option<u8>,
}

/// One vertical column in an interactive [`FlyoutBlock::BarChart`].
#[derive(Clone, Debug, PartialEq)]
pub struct BarChartPoint {
    pub label: String,
    pub value: f32,
    pub display_value: String,
}

/// One tile of a [`FlyoutBlock::QuickSettingsGrid`]: a Fluent icon above a short
/// label. `more_id` opens the detailed sub-surface via a split chevron half.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickTile {
    pub id: u32,
    pub more_id: Option<u32>,
    pub glyph: u16,
    pub label: std::borrow::Cow<'static, str>,
    pub active: bool,
}

/// Leading visual and secondary line of a [`FlyoutBlock::ClipboardItemRow`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardItemKind {
    Text,
    Color {
        r: u8,
        g: u8,
        b: u8,
    },
    Link {
        domain: String,
    },
    FilePath {
        filename: String,
        directory: String,
        glyph: u16,
    },
    Code,
}

/// Progress visual for a period headline (day arc, week bars, month grid, year dots).
#[derive(Clone, Debug, PartialEq)]
pub enum PeriodVisual {
    DayArc {
        date_label: String,
        percent_text: String,
        ratio: f32,
        time_text: String,
        is_night: bool,
    },
    WeekBars {
        range_label: String,
        percent_text: String,
        /// 7 entries: (short_weekday, day_number, fill_ratio 0.0..=1.0, is_today)
        days: Vec<(String, u32, f32, bool)>,
        accent: Rgb,
    },
    MonthGrid {
        month_label: String,
        percent_text: String,
        /// 7 localized short weekday headers
        weekdays: Vec<String>,
        /// 0..7 leading blanks before day 1
        leading_blanks: u8,
        days_in_month: u8,
        today_day: u8,
        accent: Rgb,
    },
    YearDots {
        year_label: String,
        percent_text: String,
        day_of_year: u16,
        days_in_year: u16,
        accent: Rgb,
    },
}

/// Hit-target ID base for the 7 selectable day bars in [`FlyoutBlock::ScreenTimePanel`].
pub const SCREEN_TIME_DAY_BASE: u32 = 100;
/// Hit-target ID base for the top-5 app rows in [`FlyoutBlock::ScreenTimePanel`].
pub const SCREEN_TIME_ROW_BASE: u32 = 200;

/// Hit-target IDs for [`FlyoutBlock::WirelessBatteryPanel`].
pub const WIRELESS_BATTERY_BT_SETTINGS_ID: u32 = 300;
pub const WIRELESS_BATTERY_BACK_ID: u32 = 301;
pub const WIRELESS_BATTERY_REFRESH_ID: u32 = 302;
pub const WIRELESS_BATTERY_SETTINGS_ID: u32 = 303;
pub const WIRELESS_BATTERY_DETAIL_HIDE_ID: u32 = 304;
pub const WIRELESS_BATTERY_EMPTY_ACTION_ID: u32 = 305;
pub const WIRELESS_BATTERY_EMPTY_BT_SETTINGS_ID: u32 = 306;
pub const WIRELESS_BATTERY_UNDO_HIDE_ID: u32 = 307;
pub const WIRELESS_BATTERY_CHART_ID: u32 = 308;
/// Hit-target ID base for up to 3 earbud part tabs (`Left`, `Right`, `Case`).
pub const WIRELESS_BATTERY_BUD_TAB_BASE: u32 = 320;
/// Hit-target ID base for up to 32 device cards in the Layout B card grid.
pub const WIRELESS_BATTERY_CARD_BASE: u32 = 400;
/// Hit-target ID base for per-card hide buttons (`450..482`).
pub const WIRELESS_BATTERY_HIDE_BASE: u32 = 450;

/// Active view inside [`WirelessBatteryPanelSpec`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WirelessFlyoutView {
    #[default]
    Grid,
    Detail(usize),
}

/// One earbud component (`Left`, `Right`, or `Case`) inside [`WirelessFlyoutDevice`].
#[derive(Clone, Debug, PartialEq)]
pub struct WirelessFlyoutEarbudPart {
    pub key: &'static str,
    pub label: String,
    pub percent: Option<u8>,
    pub percent_text: String,
    pub state: crate::chip_spec::WirelessChipState,
    pub detail_subtitle: String,
    pub state_badge_full: Option<String>,
    pub history: [Option<u8>; 25],
    pub forecast: Option<[Option<u8>; 25]>,
    pub no_forecast_reason: String,
    pub accessible_name: String,
}

/// One wireless device card / detail item inside [`WirelessBatteryPanelSpec`].
#[derive(Clone, Debug, PartialEq)]
pub struct WirelessFlyoutDevice {
    pub key: String,
    pub name: String,
    pub kind: telemetry::BluetoothDeviceKind,
    pub percent: Option<u8>,
    pub percent_text: String,
    pub secondary_level: Option<u8>,
    pub state: crate::chip_spec::WirelessChipState,
    pub coarse: bool,
    pub conn_short: String,
    pub conn_full: String,
    pub estimate_mini: String,
    pub detail_subtitle: String,
    pub state_badge_short: Option<String>,
    pub state_badge_full: Option<String>,
    pub history: [Option<u8>; 25],
    pub forecast: Option<[Option<u8>; 25]>,
    pub no_forecast_reason: String,
    pub earbuds: Option<Vec<WirelessFlyoutEarbudPart>>,
    pub accessible_name: String,
    pub hide_accessible_name: String,
}

/// Transient undo toast shown at the bottom of the flyout after hiding a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WirelessFlyoutToast {
    pub message: String,
    pub undo_label: String,
}

/// Localized labels used by the interactive 24-hour battery chart and detail hero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WirelessChartLabels {
    pub axis_start: String,
    pub axis_now: String,
    pub axis_end: String,
    pub legend_measured: String,
    pub legend_forecast: String,
    pub default_with_forecast: String,
    pub default_measured_only: String,
    pub off_label: String,
    pub ago_template: String,
    pub later_template: String,
    pub hours_short: String,
    pub mins_short: String,
    pub hours_mins_short: String,
    pub ring_sub_battery: String,
    pub ring_sub_coarse: String,
    pub chart_accessible_name: String,
}

/// Complete declarative model for the Layout B Wireless & Bluetooth Batteries flyout panel.
#[derive(Clone, Debug, PartialEq)]
pub struct WirelessBatteryPanelSpec {
    pub header_title: String,
    pub header_pill: String,
    pub back_label: String,
    pub refreshing_label: String,
    pub refreshing: bool,
    pub view: WirelessFlyoutView,
    pub selected_earbud_part: usize,
    pub devices: Vec<WirelessFlyoutDevice>,
    pub empty_title: String,
    pub empty_action_label: String,
    pub empty_action_is_restore: bool,
    pub empty_bt_settings_label: String,
    pub bt_settings_accessible_name: String,
    pub refresh_accessible_name: String,
    pub settings_accessible_name: String,
    pub hide_accessible_name: String,
    pub toast: Option<WirelessFlyoutToast>,
    pub chart_labels: WirelessChartLabels,
    /// Optional fixed hover index (`0..=48`) used for deterministic offscreen renders.
    pub initial_hover_index: Option<u8>,
}

/// One app usage row inside [`ScreenTimePanelSpec`].
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenTimeAppRow {
    pub accessible_name: String,
    pub exe_key: String,
    pub name: String,
    pub duration_text: String,
    pub seconds: u64,
    /// Relative share `0.0..=1.0` compared against the day's top app.
    pub ratio: f32,
    pub icon: Option<Arc<FlyoutIcon>>,
}

/// One day column in the 7-day rolling Screen Time chart (index 0 = oldest, 6 = today).
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenTimeDayBar {
    pub accessible_name: String,
    pub weekday_short: String,
    pub full_date: String,
    pub total_secs: u64,
    pub duration_text: String,
    /// Height ratio `0.0..=1.0` relative to the 7-day peak.
    pub ratio: f32,
    pub is_today: bool,
}

/// Complete declarative model for the local Screen Time flyout panel.
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenTimePanelSpec {
    pub header_title: String,
    pub header_badge: String,
    pub today_total_secs: u64,
    pub today_total_text: String,
    pub today_subtitle: String,
    pub selected_day: usize,
    pub selected_day_date: String,
    pub selected_day_total_secs: u64,
    pub selected_day_total_text: String,
    pub today_tag: String,
    pub apps: Vec<ScreenTimeAppRow>,
    pub days: [ScreenTimeDayBar; 7],
    pub average_ratio: f32,
    pub footer: String,
    pub empty_message: String,
    pub tracking_paused: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FlyoutBlock {
    /// Prominent hero metric (Clock 28px, Focus 44px, Weather 24px) with optional right metadata.
    Hero {
        value: String,
        caption: Option<String>,
        centered: bool,
        large: bool,
        right_meta: Option<String>,
    },
    /// Integrated horizontal header with tinted Fluent icon well, title/subtitle, and bold right value.
    HeroHeader {
        glyph: u16,
        glyph_color: Rgb,
        title: std::borrow::Cow<'static, str>,
        subtitle: Option<String>,
        right_value: Option<String>,
    },
    /// `ClockWidget.BuildCalendar`: interactive month/year nav + 7-col calendar grid.
    CalendarGrid {
        year: i32,
        month: u32,
        weeks: CalendarWeeks,
        today: (i32, u32, u32),
        selected: Option<(i32, u32, u32)>,
        view: CalendarView,
        prev_year_id: u32,
        prev_month_id: u32,
        title_id: u32,
        next_month_id: u32,
        next_year_id: u32,
        /// IDs use the cell index, including a partially visible incoming week in day view.
        day_id_base: u32,
        /// Bit `cell_index` is set for a day cell that carries a timed reminder dot (amber).
        marked_cells: u64,
        /// Bit `cell_index` is set for a day cell that carries a day-note dot (accent blue).
        note_cells: u64,
        /// Days with one or more cached calendar occurrences (green).
        ics_cells: u64,
        labels: Vec<CalendarLabel>,
    },
    /// Adaptive grid of real app icons with names underneath (group flyout).
    /// Column count derives from the content width; tiles carry no mandatory
    /// card surface, only hover/focus fills.
    AppTileGrid(Vec<AppTile>),
    /// `AudioWidget` Output/Input/App mixer card.
    /// When `compact` is false, renders a channel header + unified device card with inline mute & slider.
    /// When `compact` is true, renders a compact per-app card with real app icon (or fallback glyph),
    /// app name + `%`, and inline mute & slider below.
    AudioSliderSection {
        label: String,
        device_name: String,
        value_text: String,
        ratio: f32,
        muted: bool,
        mute_id: u32,
        slider_id: u32,
        icon: Option<FlyoutIcon>,
        compact: bool,
    },
    /// Monitorian-style multi-monitor brightness card: monitor friendly name, optional Primary
    /// badge, internal/external glyph well, percentage readout, and interactive slider (or muted
    /// `"DDC/CI unavailable"` hint when unsupported).
    BrightnessSlider {
        slider_id: u32,
        name: String,
        badge: Option<String>,
        value_text: String,
        ratio: f32,
        is_internal: bool,
        supported: bool,
        unavailable_hint: Option<String>,
    },
    /// `WeatherWidget` / `NetSpeedWidget` 2-column metric tiles (`SurfaceSelected`, `r=8`).
    MetricTiles(Vec<(String, String)>),
    /// Three unboxed dashboard metrics with large values, as used by repository activity.
    MetricColumns(Vec<(String, String)>),
    /// 2-column stat cards with leading tinted Segoe Fluent Icon badge (`(glyph, tint, label, value)`).
    IconMetricTiles(Vec<(u16, Rgb, String, String)>),
    /// 2-column dashboard cards with title, readout, optional subtitle/badge, and inline sparkline.
    SparkCardGrid(Vec<SparkCard>),
    /// Contribution/submission heatmap grid (`rows` x `cols`, column-major oldest-left to newest-right).
    HeatmapGrid {
        label: String,
        palette: opentaskbar_design::HeatmapPalette,
        rows: u8,
        cols: u8,
        cells: Vec<u8>,
        less_label: String,
        more_label: String,
    },
    /// `KeyboardLayoutWidget` selectable row: short-code badge pill + full display name.
    BadgeRow {
        id: u32,
        code: String,
        title: String,
        active: bool,
    },
    /// Checklist item: its text (`id`), then a delete button (`delete_id`) and a
    /// tick box (`check_id`) on the right. Rows sharing `group` can be dragged
    /// into a new order, reported as `LiveEvent::Reorder`.
    CheckRow {
        id: u32,
        check_id: u32,
        delete_id: u32,
        group: u32,
        text: String,
        done: bool,
        active: bool,
    },
    /// `AiUsageWidget.SectionHeader`: title + status dot + right dashboard button.
    StatusHeader {
        title: std::borrow::Cow<'static, str>,
        status_label: String,
        status_color: Rgb,
        action_id: Option<u32>,
        action_label: Option<String>,
    },
    /// 2-column Control Center toggle tile grid (`(id, title, state_label, active)`).
    ToggleGrid(Vec<(u32, String, String, bool)>),
    /// 2-column Control Center toggle tiles with crisp Fluent icons (`(id, glyph, title, state_label, active)`).
    IconToggleGrid(Vec<(u32, u16, String, String, bool)>),
    /// Compact stat row with leading real process icon or tinted Fluent icon glyph.
    GlyphStatRow {
        glyph: u16,
        glyph_color: Rgb,
        icon: Option<FlyoutIcon>,
        label: String,
        detail: Option<String>,
        value: String,
    },
    /// Task Manager-style sortable process table: a clickable column header
    /// (Name / CPU / GPU / Memory) over icon rows. The caller owns the sort
    /// state and passes rows already in display order; `sorted` only drives
    /// the header arrow affordance. `gpu_header: None` hides the GPU column
    /// when the machine exposes no GPU counter.
    ProcessTable {
        name_header_id: u32,
        cpu_header_id: u32,
        gpu_header_id: u32,
        memory_header_id: u32,
        name_header: String,
        cpu_header: String,
        gpu_header: Option<String>,
        memory_header: String,
        sorted: ProcessTableSort,
        ascending: bool,
        accent: Option<Rgb>,
        rows: Vec<ProcessTableRow>,
    },
    /// Interactive action card with leading tinted Fluent icon glyph, title, subtitle, and badge.
    GlyphActionRow {
        id: u32,
        glyph: u16,
        glyph_color: Rgb,
        title: String,
        subtitle: Option<String>,
        badge: Option<String>,
    },
    /// Flat Wi-Fi row: leading signal bars, SSID, optional lock
    /// and a trailing chevron. Rows share one list surface instead of cards.
    WifiNetworkRow {
        id: u32,
        ssid: String,
        signal_bars: u8,
        secured: bool,
        connected: bool,
        /// Secondary line (band / security) shown beneath the SSID.
        detail: Option<String>,
        /// Expanded row shows a subtle highlight and an up chevron.
        expanded: bool,
    },
    /// Flat paired-Bluetooth row matching the Wi-Fi list.
    BluetoothPeerRow {
        id: u32,
        name: String,
        battery: Option<u8>,
        glyph: u16,
        /// Device kind subtitle (e.g. "Mouse") shown beneath the name.
        device_type: Option<String>,
        /// Connected peers tint their leading glyph with the accent.
        connected: bool,
        /// Expanded row shows a subtle highlight and an up chevron.
        expanded: bool,
    },
    /// 3-column quick-settings tile grid with optional split "more" halves.
    QuickSettingsGrid(Vec<QuickTile>),
    /// Unboxed labeled slider row: top spread (`label` left, tabular `value_text` right),
    /// bottom row (`glyph` left + interactive slider track).
    InlineSlider {
        id: u32,
        glyph: u16,
        label: String,
        value_text: String,
        ratio: f32,
        enabled: bool,
    },
    /// Detail-view header: optional back button, tinted glyph + title, and a
    /// trailing pill toggle switch.
    RadioHeader {
        back_id: Option<u32>,
        glyph: u16,
        glyph_color: Rgb,
        title: String,
        toggle_id: u32,
        enabled: bool,
        accent: Rgb,
    },
    /// Centered glyph + label (+ optional detail line) empty-state panel.
    EmptyState {
        glyph: u16,
        label: std::borrow::Cow<'static, str>,
        detail: Option<String>,
    },
    /// One clipboard-history entry with a kind-specific leading visual and
    /// trailing open / pin / delete action pills.
    ClipboardItemRow {
        id: u32,
        pin_id: u32,
        delete_id: u32,
        open_id: Option<u32>,
        kind: ClipboardItemKind,
        text: String,
        meta: Option<String>,
        pinned: bool,
        copied_feedback: bool,
    },
    StatRow {
        label: std::borrow::Cow<'static, str>,
        value: String,
    },
    ProgressBar {
        label: String,
        value_text: String,
        ratio: f32,
        tone: BarTone,
    },
    /// Compact 18 DIP single-line progress bar (label, thin meter, value).
    MiniProgressBar {
        label: String,
        value_text: String,
        ratio: f32,
        tone: BarTone,
    },
    ActionRow {
        id: u32,
        title: String,
        subtitle: Option<String>,
        badge: Option<String>,
        icon: Option<FlyoutIcon>,
        destructive: bool,
    },
    /// Compact background-app row. Action ids are allocated contiguously by the
    /// caller: `id` (open), `pin_id`, `stop_id` (force-terminate), `close_id`
    /// (graceful close). `stop_id`/`close_id` are `None` when the row has no live
    /// process. See [`crate::flyout::layout::app_row_targets`] for the matching
    /// four-pill geometry.
    AppRow {
        id: u32,
        /// Tray gesture identity, independent of the positional action id.
        identity: Option<String>,
        title: String,
        icon: Option<FlyoutIcon>,
        pin_id: u32,
        pinned: bool,
        stop_id: Option<u32>,
        close_id: Option<u32>,
    },
    /// Compact icon-only grid of background apps; see
    /// [`crate::flyout::layout::tray_grid_metrics_px`].
    TrayIconGrid(Vec<TrayIconCell>),
    /// Icon button on the right of the title. It takes no space in the content
    /// flow and does not scroll; `label` is shown in place of the subtitle
    /// while the button is hovered or focused.
    HeaderAction {
        id: u32,
        glyph: u16,
        label: String,
    },
    /// Clean-room quote row (44 DIP) with a deterministic monogram circle, coin/asset
    /// name and ticker, right-aligned price and change, and a separate pin button.
    QuoteRow {
        id: u32,
        pin_id: u32,
        monogram: String,
        color_rgb: u32,
        name: String,
        ticker: String,
        price: String,
        change: String,
        change_positive: Option<bool>,
        pinned: bool,
        selected: bool,
    },
    /// Horizontal row of buttons, each with an optional leading icon.
    ButtonBar(Vec<FlyoutButton>),
    /// Full-width action button spanning the entire flyout content width (36 DIP).
    FullWidthButton {
        id: u32,
        label: std::borrow::Cow<'static, str>,
        primary: bool,
    },
    /// Centered round icon buttons, like a music player's transport row:
    /// `(id, Segoe Fluent glyph, primary)`. A primary button is a larger filled circle.
    TransportBar(Vec<(u32, u16, bool)>),

    // ---- C2 contract blocks (widget flyouts consume these verbatim) ----
    /// Media / timeline scrubber. `ratio` is authoritative for rendering; the
    /// `position_secs`/`duration_secs` pair supplies the `m:ss / m:ss` caption.
    SeekSlider {
        id: u32,
        label: String,
        position_secs: u32,
        duration_secs: u32,
        ratio: f32,
    },
    /// Inline editable text field (e.g. custom countdown minutes). Emits
    /// `LiveEvent::TextCommit` on Enter; numeric fields accept only numbers.
    /// Password fields mask their contents while rendering.
    TextInput {
        id: u32,
        label: std::borrow::Cow<'static, str>,
        value: String,
        numeric: bool,
        password: bool,
        min: f64,
        max: f64,
    },
    /// Multiline editor. Enter inserts a line break; Ctrl+Enter commits the value.
    TextArea {
        id: u32,
        label: String,
        value: String,
        max_chars: usize,
    },
    /// Native file reference drop target. The handler stores paths, never file contents.
    DropZone {
        id: u32,
        label: String,
    },
    /// File Drop entry with a separate remove target on the trailing edge.
    FileReferenceRow {
        entry: opentaskbar_core::local_widget_data::FileDropEntry,
        id: u32,
        remove_id: u32,
        title: String,
        /// Formatted file size shown beneath the name when known.
        size_label: Option<String>,
        /// Text shown on the trailing remove pill; a glyph is drawn when absent.
        remove_label: Option<String>,
    },
    /// Multi-series sparkline/area chart: `(series_name, samples)` with an accent color.
    Chart {
        label: String,
        series: Vec<(String, Vec<f32>)>,
        accent: Rgb,
    },
    /// Single series with fixed-position gaps, used when dates without a publication must remain visible.
    HistoryChart {
        label: String,
        points: Vec<Option<f32>>,
        accent: Rgb,
    },
    /// OHLC candle chart. Each point is `(open, high, low, close)`.
    CandlestickChart {
        label: String,
        candles: Vec<(f32, f32, f32, f32)>,
    },
    /// Cover art / country flag. `pixels` (premultiplied BGRA, e.g. SMTC artwork) wins over
    /// `path`; `glyph` is a Segoe Fluent Icons code point used when neither can be drawn.
    /// `size_dips` is the square size; `centered` places it in the middle of the content width.
    Image {
        glyph: u16,
        path: Option<String>,
        pixels: Option<std::sync::Arc<(u32, u32, Vec<u8>)>>,
        size_dips: f32,
        centered: bool,
    },
    /// Horizontal wheel-scrollable thumbnails. Each tile toggles its preview.
    ImageStrip(Vec<ImageStripItem>),
    /// Enlarged clipboard image sharing the cached thumbnail.
    ClipboardPreview(std::sync::Arc<FlyoutIcon>),
    /// Compact toolbar: `(id, accessible label, Segoe Fluent Icons glyph, active)`.
    IconBar {
        buttons: Vec<(u32, String, u16, bool)>,
        columns: u8,
    },

    /// Compact panel hero: leading tinted Fluent glyph, semi-bold title with an
    /// optional muted subtitle, and an optional right-aligned icon action button.
    PanelHeader {
        glyph: u16,
        glyph_color: Rgb,
        title: std::borrow::Cow<'static, str>,
        subtitle: Option<String>,
        action_id: Option<u32>,
        action_glyph: Option<u16>,
        action_active: bool,
    },
    /// Equal-width selectable metric tabs with a bottom accent indicator.
    MetricTabs(Vec<MetricTab>),
    /// Interactive normalized area plot with hover crosshair, tooltip pill and a
    /// statistical summary row.
    InteractiveAreaPlot {
        samples: Vec<f32>,
        sample_step_secs: u32,
        accent: Rgb,
        axis_left: String,
        axis_mid: String,
        axis_right: String,
        latest_label: String,
        ago_fmt: String,
        avg_label: String,
        avg_value: String,
        peak_label: String,
        peak_value: String,
        detail: String,
        paused: bool,
    },
    /// Two unboxed, area-filled traffic sparkline columns.
    TrafficSplit {
        left: TrafficColumn,
        right: TrafficColumn,
    },
    /// Drive capacity card: letter + media type, segmented used/reclaimable bar,
    /// and totals.
    DriveCapacity {
        id: Option<u32>,
        letter: String,
        media_type: Option<String>,
        free_text: String,
        used_ratio: f32,
        reclaimable_ratio: f32,
        used_tone: Rgb,
        reclaimable_tone: Rgb,
        used_total_text: String,
        reclaimable_text: Option<String>,
    },
    /// Cleanup checklist row with an accent checkbox, label and size.
    CleanupCheckbox {
        id: u32,
        label: String,
        size_text: String,
        checked: bool,
        accent: Rgb,
    },
    /// Spread row with a bold left label and a compact bordered selector pill on the right.
    DriveSelectorRow {
        label: String,
        selector_id: u32,
        drive_label: String,
        multiple: bool,
    },
    /// Bold section/status heading rendered in primary ink (wraps cleanly across lines).
    SectionHeading(std::borrow::Cow<'static, str>),
    Separator,
    /// Pure vertical breathing room, in DIP.
    Spacer(f32),
    Note(std::borrow::Cow<'static, str>),
    Paragraph(std::borrow::Cow<'static, str>),
    /// Empty space as tall as this many `GlyphStatRow`s, so a list whose
    /// row count changes keeps the blocks below it in place.
    BlankRows(usize),
    /// Smart status card for loading, empty, stale/delayed, error, or unconfigured states
    /// with an optional inline Retry/Settings action pill.
    StateBanner {
        kind: FlyoutStateKind,
        title: std::borrow::Cow<'static, str>,
        detail: Option<String>,
        action_id: Option<u32>,
        action_label: Option<String>,
    },
    /// Compact horizontal hourly weather strip (up to 6 columns in a recessed well).
    HourlyStrip(Vec<HourlyForecastItem>),
    /// Flat gallery header row (`article header`): 20px icon + 16px SemiBold title +
    /// optional right-aligned muted caption, without a boxed icon well.
    GalleryHeader {
        glyph: u16,
        glyph_color: Rgb,
        title: String,
        right_caption: Option<String>,
    },
    /// Native weather panel summary: location/caption header, large condition icon +
    /// temperature + condition/feels-like stack, and 3 unboxed hairline-bordered columns.
    WeatherSummary {
        location: String,
        caption: String,
        glyph: u16,
        glyph_color: Rgb,
        temp: String,
        condition: String,
        feels_like: Option<String>,
        columns: Vec<(String, String)>,
    },
    /// Compact unboxed daily weather row: condition icon + day on the left, paired
    /// numeric high/low temperatures aligned right.
    WeatherForecastRow {
        glyph: u16,
        glyph_color: Rgb,
        day: String,
        temp_range: String,
    },
    /// Daily weather forecast row with shared-scale horizontal temperature range bar.
    DailyRangeRow {
        day: String,
        glyph: u16,
        glyph_color: Rgb,
        low: String,
        high: String,
        range_start: f32,
        range_end: f32,
    },
    /// Interactive vertical bar chart with hover column highlight and axis readout.
    BarChart {
        label: String,
        bars: Vec<BarChartPoint>,
        accent: Rgb,
        unit_suffix: String,
    },
    /// Proportional share row with translucent background fill bar and right-aligned tabular value.
    ShareBarRow {
        label: String,
        value: String,
        share: f32,
        accent: Rgb,
    },
    /// Left-accent-bordered callout block (e.g., latest commit SHA + wrapped message).
    Callout {
        accent: Rgb,
        title: String,
        body: String,
    },
    /// Expandable disclosure row with optional circular monogram avatar, right metadata,
    /// subtitle, and wrapped detail body when expanded.
    DisclosureRow {
        id: u32,
        title: String,
        meta: Option<String>,
        subtitle: String,
        body: Option<String>,
        expanded: bool,
        avatar_initials: Option<String>,
        avatar_rgb: Option<Rgb>,
    },

    /// One element of a redesigned gallery panel, followed by `gap` DIPs of spacing.
    Gallery {
        item: super::GalleryItem,
        gap: f32,
    },

    // ---- Redesign surface blocks ----
    /// Group title that can switch to inline text editing, with a separate edit action.
    EditableTitle {
        id: u32,
        edit_id: u32,
        title: String,
        glyph_color: Rgb,
    },
    /// Compact section strip: tinted icon well, title, optional right text/action.
    HeaderBar {
        glyph: u16,
        glyph_color: Rgb,
        title: std::borrow::Cow<'static, str>,
        right_text: Option<String>,
        right_text_color: Option<Rgb>,
        action_id: Option<u32>,
        action_glyph: Option<u16>,
    },
    /// Large clock readout with a date line and a right-aligned Today button.
    ClockHero {
        time_text: String,
        date_text: String,
        today_id: u32,
        today_label: String,
    },
    /// Split stopwatch readout (`mm:ss` + fractional `.cc`/`,cc`) beside a fixed-60-tick dial.
    StopwatchHero {
        whole: String,
        fraction: String,
        elapsed_cs: u64,
        accent: Rgb,
    },
    /// Centered Pomodoro countdown display with an accent round/phase subtitle.
    PomodoroHero {
        time_text: String,
        caption: String,
        accent: Rgb,
    },
    /// Warm paper note editor card with borderless multiline body, index counter and Save button.
    NotePaperEditor {
        id: u32,
        value: String,
        placeholder: String,
        max_chars: usize,
        index_label: String,
        save_id: u32,
        save_label: String,
        save_disabled: bool,
        accent: Rgb,
    },
    /// Equal-width segmented control inside a recessed well.
    SegmentedTabs {
        items: Vec<(u32, String, bool)>,
        disabled: bool,
    },
    /// Radial countdown ring with a centered time readout and optional status.
    RadialCountdown {
        ratio: f32,
        time_text: String,
        status: Option<String>,
        accent: Rgb,
    },
    /// Pipelined stage progress: completed stages, a partial active stage fraction.
    StageProgress {
        completed: usize,
        total: usize,
        active_fraction: Option<f32>,
        accent: Rgb,
    },
    /// Right-aligned numeric input with a label.
    InlineNumberInput {
        id: u32,
        label: String,
        value: String,
        min: f64,
        max: f64,
        disabled: bool,
    },
    /// Three-column lap table (index, split, total) with an optional summary line.
    LapTable {
        headers: [String; 3],
        rows: Vec<(String, String, String, bool)>,
        summary: Option<String>,
    },
    /// One accent-marked text entry with an optional meta line and a delete button.
    DayEntryRow {
        accent: Rgb,
        text: String,
        meta: Option<String>,
        delete_id: u32,
    },
    /// Inline text field plus an add button.
    InlineAddRow {
        input_id: u32,
        placeholder: String,
        value: String,
        button_id: u32,
        button_label: String,
        button_glyph: Option<u16>,
        accent: Option<Rgb>,
    },
    /// A single note row with a pin toggle and an active highlight.
    NoteListRow {
        id: u32,
        pin_id: u32,
        title: String,
        pinned: bool,
        active: bool,
    },
    /// A single to-do row with a checkbox toggle and a delete button.
    TaskRow {
        check_id: u32,
        delete_id: u32,
        text: String,
        completed: bool,
    },
    /// Collapsible section header with an expand/collapse chevron.
    DisclosureHeader {
        id: u32,
        label: String,
        expanded: bool,
    },
    /// Prayer-times headline: next prayer name/time, remaining, city, date.
    PrayerHero {
        next_name: String,
        next_time: String,
        remaining: String,
        city: String,
        date_label: String,
        accent: Rgb,
    },
    /// Two-column prayer time list `(name, time, is_next, is_past)`.
    PrayerGrid {
        items: Vec<(String, String, bool, bool)>,
        accent: Rgb,
    },
    /// Day/week/month/year progress visual.
    PeriodVisual(PeriodVisual),
    /// Two-pair footer strip (left label/value, right label/value).
    PeriodFooter {
        left_label: std::borrow::Cow<'static, str>,
        left_value: String,
        right_label: std::borrow::Cow<'static, str>,
        right_value: String,
    },
    /// Local Screen Time dashboard panel with hero total, 7-day mini chart,
    /// selectable 7-day bar chart, and animated top-5 app breakdown.
    ScreenTimePanel(Box<ScreenTimePanelSpec>),
    /// Dedicated animated Power Mode panel (modes + power plans + footer link).
    PowerModePanel(Box<super::power_mode::PowerModePanelSpec>),
    /// Layout B Wireless & Bluetooth Batteries panel with card grid, inline
    /// device detail view, 24 h history/forecast chart, and earbuds switcher.
    WirelessBatteryPanel(Box<WirelessBatteryPanelSpec>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct FlyoutSpec {
    pub atmosphere: Option<crate::atmosphere::SurfaceAtmosphere>,
    pub title: std::borrow::Cow<'static, str>,
    pub subtitle: Option<String>,
    pub width_dips: f32,
    pub blocks: Vec<FlyoutBlock>,
}

#[cfg(test)]
mod live_tick_tests {
    use super::*;

    fn stopwatch_spec(running: bool) -> FlyoutSpec {
        let action = if running {
            loc::t(loc::Key::TimedWidgetPause)
        } else {
            loc::t(loc::Key::TimedWidgetStart)
        };
        FlyoutSpec {
            atmosphere: None,
            title: std::borrow::Cow::Borrowed("Stopwatch"),
            subtitle: None,
            width_dips: 300.0,
            blocks: vec![
                FlyoutBlock::Hero {
                    value: "00:13.45".to_owned(),
                    caption: Some("StopwatchQuickAction".to_owned()),
                    centered: true,
                    large: true,
                    right_meta: None,
                },
                FlyoutBlock::ButtonBar(vec![
                    FlyoutButton::new(1, action, true),
                    FlyoutButton::new(2, "Reset".to_owned(), false),
                ]),
            ],
        }
    }

    #[test]
    fn running_stopwatch_ticks_fast_stopped_stopwatch_never_ticks() {
        assert_eq!(
            live_tick_ms_for_spec(&stopwatch_spec(true)),
            Some(LIVE_FAST_TICK_MS)
        );
        assert_eq!(live_tick_ms_for_spec(&stopwatch_spec(false)), None);
        // The 1 s cadence lands 30 ms past the next second; fast ticks are untouched.
        assert_eq!(live_tick_delay_ms(LIVE_TICK_MS, 0), 1030);
        assert_eq!(live_tick_delay_ms(LIVE_TICK_MS, 990), 40);
        assert_eq!(
            live_tick_delay_ms(LIVE_FAST_TICK_MS, 500),
            LIVE_FAST_TICK_MS
        );
    }

    #[test]
    fn stopwatch_mood_alone_decides_the_live_cadence() {
        use crate::atmosphere::{SurfaceAtmosphere, TimerMood};
        let with_mood = |mood: TimerMood| FlyoutSpec {
            atmosphere: Some(SurfaceAtmosphere::Stopwatch(mood)),
            ..stopwatch_spec(mood == TimerMood::Running)
        };
        assert_eq!(live_tick_ms_for_spec(&with_mood(TimerMood::Idle)), None);
        assert_eq!(live_tick_ms_for_spec(&with_mood(TimerMood::Paused)), None);
        assert_eq!(
            live_tick_ms_for_spec(&with_mood(TimerMood::Running)),
            Some(LIVE_FAST_TICK_MS)
        );
        // The mood wins even when the button labels disagree with it.
        let paused_with_pause_label = FlyoutSpec {
            atmosphere: Some(SurfaceAtmosphere::Stopwatch(TimerMood::Paused)),
            ..stopwatch_spec(true)
        };
        assert_eq!(live_tick_ms_for_spec(&paused_with_pause_label), None);
    }

    #[test]
    fn stopwatch_readout_parses_into_centiseconds() {
        assert_eq!(stopwatch_elapsed_cs("00:00.00"), Some(0));
        assert_eq!(stopwatch_elapsed_cs("00:13.45"), Some(1345));
        assert_eq!(stopwatch_elapsed_cs("59:59.99"), Some(359_999));
        assert_eq!(stopwatch_elapsed_cs("1:02:03.04"), Some(372_304));
        assert_eq!(stopwatch_elapsed_cs("12:34"), None);
        assert_eq!(stopwatch_elapsed_cs("1.5 GB"), None);
        assert_eq!(stopwatch_elapsed_cs("ab:cd.ef"), None);
    }

    #[test]
    fn clock_and_countdown_keep_the_one_second_cadence() {
        let clock = FlyoutSpec {
            atmosphere: None,
            title: std::borrow::Cow::Borrowed("Clock"),
            subtitle: None,
            width_dips: 300.0,
            blocks: vec![FlyoutBlock::Hero {
                value: "12:34".to_owned(),
                caption: None,
                centered: true,
                large: true,
                right_meta: None,
            }],
        };
        assert_eq!(live_tick_ms_for_spec(&clock), Some(LIVE_TICK_MS));
        // A countdown hero shows `mm:ss` (no centiseconds), so it stays slow.
        let countdown = FlyoutSpec {
            atmosphere: None,
            title: std::borrow::Cow::Borrowed("Countdown"),
            subtitle: None,
            width_dips: 300.0,
            blocks: vec![
                FlyoutBlock::Hero {
                    value: "00:59".to_owned(),
                    caption: None,
                    centered: true,
                    large: true,
                    right_meta: None,
                },
                FlyoutBlock::ButtonBar(vec![
                    FlyoutButton::new(1, loc::t(loc::Key::TimedWidgetPause), true)
                        .with_glyph(0xE769),
                    FlyoutButton::new(2, "Reset".to_owned(), false),
                ]),
            ],
        };
        assert_eq!(live_tick_ms_for_spec(&countdown), Some(LIVE_TICK_MS));
    }

    #[test]
    fn only_quick_notes_uses_a_live_tick_for_draft_recovery() {
        assert!(live_tick_tag("quicknotes"));
        assert!(!live_tick_tag("todo"));
    }

    #[test]
    fn period_progress_does_not_drive_one_second_ticks() {
        let spec = FlyoutSpec {
            atmosphere: Some(crate::atmosphere::SurfaceAtmosphere::DayProgress(
                crate::atmosphere::DayArcPhase::Midday,
            )),
            title: std::borrow::Cow::Borrowed("Day progress"),
            subtitle: None,
            width_dips: 264.0,
            blocks: Vec::new(),
        };
        assert_eq!(live_tick_ms_for_spec(&spec), Some(LIVE_MINUTE_TICK_MS));
        assert_ne!(live_tick_ms_for_spec(&spec), Some(LIVE_TICK_MS));
    }

    #[test]
    fn flyout_block_and_option_cow_sizes_stay_bounded() {
        use std::borrow::Cow;
        use std::mem::size_of;

        let cow = size_of::<Cow<'static, str>>();
        let opt_cow = size_of::<Option<Cow<'static, str>>>();
        let block = size_of::<FlyoutBlock>();
        assert!(
            cow <= size_of::<String>(),
            "Cow<'static, str> grew to {cow} bytes"
        );
        assert!(
            opt_cow <= cow + size_of::<usize>(),
            "Option<Cow<'static, str>> grew to {opt_cow} bytes (Cow={cow})"
        );
        assert!(
            block <= 320,
            "FlyoutBlock grew to {block} bytes (Option<Cow>={opt_cow})"
        );
    }
}
