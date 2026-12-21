//! Dock flyout host that shows a widget's maximized Dynamic Island card 1:1.
//!
//! The popup owns its own [`DcompEngine`] (on the shared D3D11/D2D device) and
//! draws the exact island surfaces: the capsule from
//! `create_island_chrome_surface`, the compact chip of cards without their own
//! header, and the card body from `create_island_detail_surface` /
//! `create_island_system_surface`. The card content comes from the same
//! [`build_detail_model`] the island uses, so both windows show the same pixels.
//! Lifecycle follows the dock flyout: one modal loop on the UI thread,
//! `ACTIVE_FLYOUT_HWND`, reopen suppression, outside-click / focus-loss
//! dismissal and the owner's background tick.

// Win32 / DirectComposition FFI glue: every unsafe block calls into the OS
// with handles this module owns on the UI thread.
#![allow(clippy::undocumented_unsafe_blocks)]

use std::cell::Cell;
use std::fmt::Write as _;
use std::time::Instant;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE};
use windows_sys::Win32::Graphics::Gdi::ValidateRect;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_BACK,
    VK_DOWN, VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::Shell::DragAcceptFiles;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GA_ROOT, GWLP_USERDATA,
    GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowLongPtrW,
    GetWindowRect, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDC_IBEAM, IsWindow, KillTimer, LoadCursorW,
    MSG, PostQuitMessage, RegisterClassExW, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, TranslateMessage, WM_ACTIVATE,
    WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DROPFILES, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_PAINT, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WindowFromPoint,
};

use crate::design;
use crate::dock::MediaAmbientVisuals;
use crate::dock::dcomp::capsule_clip_inset_px;
use crate::dock::dcomp::{
    ChipChrome, DcompEngine, IslandChromeRender, PlateVisuals, PoseFrame, SystemCardState,
    VisualNode, WidgetInteraction,
};
use crate::dock::dynamic_island::card_kit::system_card_height;
use crate::dock::dynamic_island::motion::{
    self, CardMotionState, CardPose, Driver, HeightStart, MotionProfile, TimerRequest,
};
use crate::dock::dynamic_island::{
    ATMOSPHERE_INTERVAL_MS, AtmosphereScene, COMPACT_HEIGHT_DIPS, CardBackdrop, ClockDetailInputs,
    ClockDrawerTarget, DetailInputs, DetailModel, DipRect, FIXED_WIDTH_DIPS,
    FLOATING_EXPANDED_RADIUS_DIPS, IslandAtmosphereState, IslandDetailLayout,
    MEDIA_EXPANDED_HEADER_DIPS, ModalFlyoutGuard, NOTCH_STATS_WHEEL_STEP_DIPS,
    build_dock_detail_model, card_backdrop, detail_draws_own_header, expanded_detail_height,
    hit_clock_calendar_day, is_dev_analytics_widget, is_pack7_widget, island_detail_scroll_offset,
    island_fill_rgb, island_header_layout_for_height, island_key_cycle_index, island_slider_ratio,
    island_system_detail_layout, island_theme_tint, rect_contains, sanitize_width, slider_percent,
};
use crate::dock::layout::effective_animations_enabled;
use crate::platform::win32;
use crate::platform::win32_helpers::{decode_wm_char, set_dwm_u32, set_window_long_ptr};
use crate::ui::flyout::{
    ACTIVE_FLYOUT_HWND, BACKGROUND_TICK_MS, CLOSE_ANIM_MS, DISMISS_POLL_MS, DWMWA_COLOR_NONE,
    FLYOUT_ANIMATIONS_ENABLED, FlyoutEdge, HOVER_LEAVE_GRACE, NEXT_HOVER_ANCHOR, OPEN_ANIM_MS,
    SLIDE_OFFSET_DIPS, TIMER_BACKGROUND_TICK, TIMER_BLUR_CLOSE, TIMER_DISMISS, TIMER_LIVE,
    WM_MOUSELEAVE, external_menu_at, flyout_anim_interval_ms, flyout_origin, has_background_tick,
    monitor_work_area_at, mouse_buttons_mask, point_in_hover_safe_zone, record_closed,
    run_background_tick, should_suppress_reopen, slide_offset,
};
use crate::widgets::island_system::{SystemCard, SystemSlider};
use crate::widgets::{self, ChipSpecSource, IslandDetailSpec, WidgetRuntime, registry};
use opentaskbar_core::dynamic_island::geometry as island_geo;
use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{DockSettings, SurfaceBackground};
use opentaskbar_core::wide;
use windows::Win32::Graphics::DirectComposition::IDCompositionRectangleClip;

/// Window class of the maximized island card popup.
pub const ISLAND_CARD_CLASS_NAME: &str = "OpenTaskBarIslandCard";
/// Sub-second repaint of cards whose content moves between data ticks.
const TIMER_RENDER: usize = 7;
const RENDER_FAST_MS: u32 = 200;
/// Frame timer of the animated Clock / Weather sky; off while motion is reduced.
const TIMER_SKY: usize = 8;
const TIMER_MOTION: usize = 9;
const CONTENT_TIMERS: [usize; 6] = [
    TIMER_LIVE,
    TIMER_DISMISS,
    TIMER_RENDER,
    TIMER_SKY,
    TIMER_BLUR_CLOSE,
    TIMER_BACKGROUND_TICK,
];

#[derive(Clone, Copy)]
struct CardMotion {
    start: Instant,
    close_from: Option<f32>,
}

impl CardMotion {
    fn duration_ms(self) -> f32 {
        if self.close_from.is_some() {
            CLOSE_ANIM_MS
        } else {
            OPEN_ANIM_MS
        }
    }

    fn sample(self, now: Instant) -> (f32, bool) {
        let t = (now.saturating_duration_since(self.start).as_secs_f32() * 1000.0
            / self.duration_ms())
        .min(1.0);
        let alpha = match self.close_from {
            Some(from) => from * (1.0 - t * t),
            None => 1.0 - (1.0 - t).powi(3),
        };
        (alpha, t >= 1.0)
    }
}
/// Focus-loss close delay, as for the dock flyout.
const BLUR_CLOSE_DELAY_MS: u32 = 180;
/// `DWMWCP_DONOTROUND`: the capsule draws its own 24 DIP corners.
const DWMWCP_DONOTROUND: u32 = 1;

thread_local! {
    /// Re-entrancy guard of `island_card_wnd_proc`: a nested message loop
    /// (prompt, clipboard owner) must not alias the outer `&mut IslandCardState`.
    static IN_CARD_DISPATCH: Cell<bool> = const { Cell::new(false) };
}

/// Dock widgets whose flyout stays the existing dock flyout.
#[cfg(test)]
#[must_use]
pub fn keeps_dock_flyout(widget_id: &str) -> bool {
    let canonical = registry::canonical_widget_id(widget_id);
    matches!(
        canonical,
        "quicksettings"
            | "clipboardhistory"
            | "audio"
            | "brightness"
            | "storage"
            | "stats"
            | "netspeed"
            | "keyboard"
            | "crypto"
            | "stopwatch"
            | "stockmarket"
            | "currency"
            | "bluetoothbattery"
    )
}

/// All dock widget clicks now open the unified Dock Flyout (`open_dock_widget_flyout_at`);
/// Dynamic Island keeps its own inline expanded cards inside the notch.
#[must_use]
pub fn opens_island_card(_widget_id: &str) -> bool {
    false
}

/// How the card popup ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IslandCardExit {
    /// Dismissed, or an inline action finished.
    Closed,
    /// A card control asked for the widget's full dock flyout (`open_flyout`,
    /// "open notes"); the caller opens it after the popup closed.
    OpenFlyout(String),
}

/// Result of [`show_island_card_popup`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IslandCardResult {
    /// A card control changed `DockSettings`; the caller saves and broadcasts.
    pub settings_changed: bool,
    pub exit: IslandCardExit,
}

/// Placement and data of one popup session.
pub struct IslandCardRequest<'a> {
    pub widget_id: &'a str,
    pub owner_hwnd: usize,
    pub is_dark: bool,
    /// Flyout anchor in physical pixels (already 8 DIPs off the dock chip).
    pub anchor_x_px: i32,
    pub anchor_y_px: i32,
    pub edge: FlyoutEdge,
    pub runtime: &'a mut WidgetRuntime,
    pub settings: &'a mut DockSettings,
    /// Repaints the dock chips from fresh specs once per data tick.
    pub refresh_chips: &'a mut dyn FnMut(&ChipSpecSource<'_>),
}

/// The System & Controls body of timer / progress widgets.
struct SystemBody {
    spec: IslandDetailSpec,
    card: SystemCard,
    layout: IslandDetailLayout,
}

/// Composition nodes of the card, back to front.
struct CardVisuals {
    chrome: VisualNode,
    ambient: Option<Box<MediaAmbientVisuals>>,
    sky: VisualNode,
    sky_clip: IDCompositionRectangleClip,
    header: VisualNode,
    details: VisualNode,
    /// Hover/press plate over the body of redesigned cards.
    plate: Option<PlateVisuals>,
}

/// A running height reveal of a redesigned card: the root follows
/// `shift_per_dip · (target − height)` pixels so the dock-facing edge stays put.
#[derive(Clone, Copy, Debug)]
struct HeightMorph {
    shift_per_dip: f32,
}

/// What the dismissal poll does with an Explorer press while the File Drop card is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileDragStep {
    /// No file gesture: the normal dismissal rules apply.
    Idle,
    /// A file may be on its way to the card: keep it open.
    Hold,
    /// The press ended as a plain click outside the card.
    Dismiss,
}

/// Follows one left press that started on an Explorer window.
#[derive(Clone, Copy, Debug, Default)]
struct FileDragGuard {
    press: Option<(i32, i32)>,
    dragged: bool,
}

impl FileDragGuard {
    fn step(
        &mut self,
        left_down: bool,
        pressed_on_explorer: bool,
        cursor: (i32, i32),
        threshold_px: i32,
    ) -> FileDragStep {
        let Some(origin) = self.press else {
            if !pressed_on_explorer {
                return FileDragStep::Idle;
            }
            *self = Self {
                press: Some(cursor),
                dragged: false,
            };
            return FileDragStep::Hold;
        };
        self.dragged |= (cursor.0 - origin.0).abs() > threshold_px
            || (cursor.1 - origin.1).abs() > threshold_px;
        if left_down {
            return FileDragStep::Hold;
        }
        let dragged = self.dragged;
        *self = Self::default();
        if dragged {
            FileDragStep::Idle
        } else {
            FileDragStep::Dismiss
        }
    }

    fn is_active(&self) -> bool {
        self.press.is_some()
    }
}

#[allow(clippy::struct_excessive_bools)] // independent interaction flags of one window
struct IslandCardState<'a> {
    hwnd: HWND,
    tag: String,
    widget_id: String,
    dpi: f32,
    is_dark: bool,
    runtime: &'a mut WidgetRuntime,
    settings: &'a mut DockSettings,
    refresh_chips: &'a mut dyn FnMut(&ChipSpecSource<'_>),
    dcomp: Option<DcompEngine>,
    visuals: CardVisuals,
    sky: IslandAtmosphereState,
    sky_timer: bool,
    render_timer: bool,
    /// Scene, pixel size and theme of the drawn sky frame.
    sky_key: Option<(AtmosphereScene, i32, i32, bool)>,
    spatial_glass: Option<design::spatial_glass::SpatialGlassHost>,
    screen: RECT,
    anchor: (i32, i32),
    edge: FlyoutEdge,
    margin_px: i32,
    width_dips: f32,
    height_dips: f32,
    window_rect: Option<(i32, i32, i32, i32)>,
    chrome_key: String,
    header_key: String,
    detail_key: String,
    model: Option<DetailModel>,
    system: Option<SystemBody>,
    hovered_action: Option<usize>,
    pressed_action: Option<usize>,
    header_pressed: bool,
    scroll_offset: f32,
    copied_clip: Option<(u64, Instant)>,
    media_scrub_ratio: Option<f32>,
    hovered_media_bar: bool,
    slider_drag: Option<(SystemSlider, DipRect)>,
    clock_selected_day: Option<(i32, u32, u32)>,
    clock_hovered_day: Option<u32>,
    clock_note_draft: String,
    /// First half of a surrogate pair waiting for its second `WM_CHAR`.
    pending_surrogate: Option<u16>,
    clock_note_input_focused: bool,
    clock_hovered_drawer_target: Option<ClockDrawerTarget>,
    tracking: bool,
    suppress_blur: bool,
    prev_buttons_mask: u8,
    hover_anchor: Option<RECT>,
    hover_left_since: Option<Instant>,
    file_drag: FileDragGuard,
    settings_changed: bool,
    exit: IslandCardExit,
    motion: Option<CardMotion>,
    /// `Legacy` (Clock and every other card) keeps `motion`; `PrG` uses `card_motion`.
    profile: MotionProfile,
    card_motion: CardMotionState,
    motion_clock: Instant,
    motion_timer: Option<TimerRequest>,
    /// The root pose was moved and still needs its settled static values.
    pose_bound: bool,
    height_morph: Option<HeightMorph>,
    plate_target: Option<(Option<DipRect>, bool)>,
    done: bool,
}

/// Shows the maximized island card of `request.widget_id` above its dock chip
/// and runs its modal loop. The caller holds a [`ModalFlyoutGuard`].
pub fn show_island_card_popup(request: IslandCardRequest<'_>) -> IslandCardResult {
    let IslandCardRequest {
        widget_id,
        owner_hwnd,
        is_dark,
        anchor_x_px,
        anchor_y_px,
        edge,
        runtime,
        settings,
        refresh_chips,
    } = request;
    let closed = IslandCardResult {
        settings_changed: false,
        exit: IslandCardExit::Closed,
    };
    let hover_anchor = NEXT_HOVER_ANCHOR.with(|slot| slot.borrow_mut().take());
    let tag = registry::canonical_widget_id(widget_id).to_owned();
    if should_suppress_reopen(&tag) {
        return closed;
    }
    let previous_foreground = unsafe { GetForegroundWindow() };
    let class_name = wide(ISLAND_CARD_CLASS_NAME);
    let hinstance =
        unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) };
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(island_card_wnd_proc),
        hInstance: hinstance,
        hCursor: unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) },
        lpszClassName: class_name.as_ptr(),
        ..unsafe { std::mem::zeroed() }
    };
    unsafe {
        RegisterClassExW(&raw const wc);
    }

    // Monitor work area + DPI of the anchor, like the dock flyout.
    let (screen, monitor_dpi) = monitor_work_area_at(anchor_x_px, anchor_y_px);
    let dpi = monitor_dpi
        .filter(|d| d.is_finite() && *d > 0.0)
        .unwrap_or_else(|| win32::dpi_scale(owner_hwnd))
        .max(0.5);
    let margin_px = (10.0 * dpi).round() as i32;
    let work_w_dips = ((screen.right - screen.left - 2 * margin_px).max(1) as f32) / dpi;
    let width_dips = FIXED_WIDTH_DIPS.min(work_w_dips).max(200.0);

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
            class_name.as_ptr(),
            wide("").as_ptr(),
            WS_POPUP,
            anchor_x_px,
            anchor_y_px,
            1,
            1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return closed;
    }
    set_dwm_u32(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND);
    set_dwm_u32(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
    if registry::canonical_widget_id(widget_id) == "filedrop" {
        // SAFETY: `hwnd` is the live popup created above.
        unsafe { DragAcceptFiles(hwnd, 1) };
    }
    let Some((dcomp, visuals)) = build_visual_tree(hwnd as usize) else {
        unsafe { DestroyWindow(hwnd) };
        return closed;
    };
    let glass_cfg = {
        let (tint, rim) = island_theme_tint(settings);
        design::spatial_glass::SpatialGlassConfig::from_settings(
            settings,
            settings.dynamic_island_background,
            settings.dynamic_island_opacity,
            is_dark,
            false,
        )
        .with_theme_tint(tint, rim)
    };
    let spatial_glass = if glass_cfg.enabled {
        design::spatial_glass::configure_host_backdrop_window(hwnd as usize, is_dark, true);
        design::spatial_glass::SpatialGlassHost::attach(hwnd as usize, false, glass_cfg)
    } else {
        None
    };

    let mut state = Box::new(IslandCardState {
        hwnd,
        tag,
        widget_id: widget_id.to_owned(),
        dpi,
        is_dark,
        runtime,
        settings,
        refresh_chips,
        dcomp: Some(dcomp),
        visuals,
        sky: IslandAtmosphereState::default(),
        sky_timer: false,
        render_timer: false,
        sky_key: None,
        spatial_glass,
        screen,
        anchor: (anchor_x_px, anchor_y_px),
        edge,
        margin_px,
        width_dips,
        height_dips: COMPACT_HEIGHT_DIPS,
        window_rect: None,
        chrome_key: String::new(),
        header_key: String::new(),
        detail_key: String::new(),
        model: None,
        system: None,
        hovered_action: None,
        pressed_action: None,
        header_pressed: false,
        scroll_offset: 0.0,
        copied_clip: None,
        media_scrub_ratio: None,
        hovered_media_bar: false,
        slider_drag: None,
        clock_selected_day: None,
        clock_hovered_day: None,
        clock_note_draft: String::new(),
        pending_surrogate: None,
        clock_note_input_focused: false,
        clock_hovered_drawer_target: None,
        tracking: false,
        suppress_blur: false,
        prev_buttons_mask: mouse_buttons_mask(),
        hover_anchor,
        hover_left_since: None,
        file_drag: FileDragGuard::default(),
        settings_changed: false,
        exit: IslandCardExit::Closed,
        motion: None,
        profile: motion::motion_profile(widget_id),
        card_motion: CardMotionState::new(false),
        motion_clock: Instant::now(),
        motion_timer: None,
        pose_bound: false,
        height_morph: None,
        plate_target: None,
        done: false,
    });
    if state.profile == MotionProfile::PrG {
        state.card_motion.grow_only = true;
        if let Some(dcomp) = state.dcomp.as_ref()
            && let Ok(plate) = dcomp.create_plate(is_dark)
        {
            dcomp.add_child(&dcomp.root, &plate.node);
            state.visuals.plate = Some(plate);
        }
    }
    let canonical = state.tag.clone();
    state.runtime.set_dock_card(Some(&canonical));
    state.render();
    state.start_motion(None);
    if let Some(dcomp) = state.dcomp.as_ref() {
        dcomp.commit();
    }
    let ptr = (&raw mut *state) as isize;
    let previous_flyout = ACTIVE_FLYOUT_HWND.replace(hwnd);
    unsafe {
        set_window_long_ptr(hwnd, GWLP_USERDATA, ptr);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetTimer(hwnd, TIMER_LIVE, 1000, None);
        SetTimer(hwnd, TIMER_DISMISS, DISMISS_POLL_MS, None);
        if has_background_tick() {
            SetTimer(hwnd, TIMER_BACKGROUND_TICK, BACKGROUND_TICK_MS, None);
        }
    }

    let mut quit_code = None;
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    while ACTIVE_FLYOUT_HWND.get() == hwnd
        && !state.done
        && (owner_hwnd == 0 || unsafe { IsWindow(owner_hwnd as HWND) } != 0)
    {
        let ret = unsafe { GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) };
        if ret <= 0 {
            if ret == 0 {
                quit_code = Some(msg.wParam as i32);
            } else {
                opentaskbar_core::log::error("Island card GetMessageW failed.");
                crate::dock::prepare_shutdown(crate::dock::ShutdownReason::MessageLoopFailure);
                quit_code = Some(1);
            }
            break;
        }
        if msg.hwnd == hwnd && msg.message == WM_TIMER && msg.wParam == TIMER_BACKGROUND_TICK {
            if !state.closing() {
                run_background_tick();
            }
            continue;
        }
        unsafe {
            TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }
    }

    unsafe {
        for timer in CONTENT_TIMERS.into_iter().chain([TIMER_MOTION]) {
            KillTimer(hwnd, timer);
        }
        set_window_long_ptr(hwnd, GWLP_USERDATA, 0);
    }
    state.runtime.set_dock_card(None);
    // Detach the visual tree from DWM before the COM objects and the HWND go.
    if let Some(dcomp) = state.dcomp.take() {
        dcomp.detach_target();
    }
    state.spatial_glass = None;
    let owns_foreground = unsafe { GetForegroundWindow() } == hwnd;
    unsafe {
        DestroyWindow(hwnd);
    }
    if owns_foreground
        && !previous_foreground.is_null()
        && previous_foreground != hwnd
        && unsafe { IsWindow(previous_foreground) } != 0
    {
        unsafe {
            SetForegroundWindow(previous_foreground);
        }
    }
    if state.exit == IslandCardExit::Closed {
        record_closed(&state.tag);
    }
    ACTIVE_FLYOUT_HWND.set(previous_flyout);
    if let Some(code) = quit_code {
        unsafe { PostQuitMessage(code) };
    }
    IslandCardResult {
        settings_changed: state.settings_changed,
        exit: state.exit.clone(),
    }
}

/// Root → capsule chrome → ambient mesh → sky → compact header chip → card body.
fn build_visual_tree(hwnd: usize) -> Option<(DcompEngine, CardVisuals)> {
    let dcomp = match DcompEngine::new(hwnd) {
        Ok(engine) => engine,
        Err(err) => {
            opentaskbar_core::log::error(format!("Island card DcompEngine init failed: {err}"));
            return None;
        }
    };
    let chrome = dcomp.create_node().ok()?;
    let header = dcomp.create_node().ok()?;
    let details = dcomp.create_node().ok()?;
    let ambient = MediaAmbientVisuals::new(&dcomp).map(Box::new);
    let sky = dcomp.create_node().ok()?;
    let sky_clip = dcomp.create_rect_clip().ok()?;
    sky.set_clip(&sky_clip);
    dcomp.add_child(&dcomp.root, &chrome);
    if let Some(ambient) = &ambient {
        dcomp.add_child(&dcomp.root, &ambient.clip_node);
    }
    dcomp.add_child(&dcomp.root, &sky);
    dcomp.add_child(&dcomp.root, &header);
    dcomp.add_child(&dcomp.root, &details);
    sky.hide();
    header.hide();
    details.hide();
    Some((
        dcomp,
        CardVisuals {
            chrome,
            ambient,
            sky,
            sky_clip,
            header,
            details,
            plate: None,
        },
    ))
}

/// Timer cards: their clock must advance before every repaint, not once per data tick.
fn is_timer_card(widget_id: &str) -> bool {
    matches!(
        registry::canonical_widget_id(widget_id),
        "stopwatch" | "countdown" | "focus"
    )
}

/// Card height on a work area `available` DIPs tall. Only cards whose layout follows its
/// height are shortened; the fixed layouts are low enough for every supported monitor.
fn fitted_card_height(widget_id: &str, natural: f32, available: f32) -> f32 {
    let canonical = registry::canonical_widget_id(widget_id);
    if matches!(canonical, "media" | "clock" | "prayer" | "weather")
        || is_dev_analytics_widget(canonical)
    {
        return natural;
    }
    natural.min(available.max(COMPACT_HEIGHT_DIPS))
}

/// `true` when the top-level window under `pt` is a File Explorer folder or the desktop.
fn explorer_window_at(pt: POINT) -> bool {
    let mut class = [0u16; 64];
    // SAFETY: plain window queries; a stale handle only makes them return 0, and `class`
    // is a live buffer of the passed length.
    let len = unsafe {
        let root = GetAncestor(WindowFromPoint(pt), GA_ROOT);
        GetClassNameW(root, class.as_mut_ptr(), class.len() as i32)
    };
    let name = String::from_utf16_lossy(&class[..usize::try_from(len).unwrap_or(0)]);
    matches!(
        name.as_str(),
        "CabinetWClass" | "ExploreWClass" | "Progman" | "WorkerW"
    )
}

/// Cards whose content moves between data ticks (media timeline, running timers).
fn needs_fast_render(widget_id: &str, timers_active: bool) -> bool {
    (timers_active && is_timer_card(widget_id))
        || matches!(
            registry::canonical_widget_id(widget_id),
            "media" | "twitch" | "kick" | "social_youtube"
        )
}

impl IslandCardState<'_> {
    fn canonical(&self) -> &str {
        registry::canonical_widget_id(&self.widget_id)
    }

    fn bottom_inset() -> f32 {
        island_geo::DETAILS_PADDING_BOTTOM_DIPS
    }

    fn own_header(&self) -> bool {
        self.system.is_some()
            || detail_draws_own_header(&self.widget_id)
            || self
                .model
                .as_ref()
                .is_some_and(|model| model.spec.empty.is_some())
    }

    fn header_height_dips(&self) -> f32 {
        if self.own_header() {
            MEDIA_EXPANDED_HEADER_DIPS
        } else {
            COMPACT_HEIGHT_DIPS
        }
    }

    fn layout(&self) -> Option<&IslandDetailLayout> {
        self.system
            .as_ref()
            .map(|body| &body.layout)
            .or_else(|| self.model.as_ref().map(|model| &model.layout))
    }

    fn glass_host_active(&self) -> bool {
        self.spatial_glass
            .as_ref()
            .is_some_and(design::spatial_glass::SpatialGlassHost::is_enabled)
    }

    fn clip_inset_px(&self) -> f32 {
        capsule_clip_inset_px(
            self.settings.widget_border_thickness as f32,
            self.dpi,
            self.settings.dynamic_island_background,
            self.glass_host_active(),
        )
    }

    fn available_height_dips(&self) -> f32 {
        ((self.screen.bottom - self.screen.top - 2 * self.margin_px).max(1) as f32) / self.dpi
    }

    /// Rebuilds the card from the shared runtime and redraws what changed.
    fn render(&mut self) {
        if self.dcomp.is_none() || self.done || self.closing() {
            return;
        }
        self.sync_render_timer();
        if self
            .copied_clip
            .is_some_and(|(_, at)| at.elapsed() >= crate::dock::dynamic_island::COPIED_FLASH)
        {
            self.copied_clip = None;
        }
        let id = self.widget_id.clone();
        let system = self.runtime.island_system_detail(&id, self.settings);
        let height = if let Some((_, card)) = &system {
            system_card_height(card, Self::bottom_inset())
                .min(self.available_height_dips().max(COMPACT_HEIGHT_DIPS))
        } else {
            let natural = expanded_detail_height(
                Some(&id),
                self.width_dips,
                Self::bottom_inset(),
                self.clock_selected_day.is_some(),
            );
            fitted_card_height(&id, natural, self.available_height_dips())
        };
        let previous = std::mem::replace(&mut self.height_dips, height);
        if let Some((spec, card)) = system {
            let layout = island_system_detail_layout(
                &card,
                self.width_dips,
                MEDIA_EXPANDED_HEADER_DIPS,
                height,
                Self::bottom_inset(),
            );
            self.system = Some(SystemBody { spec, card, layout });
            self.model = None;
        } else {
            self.system = None;
            let header_h = self.header_height_dips();
            let inputs = DetailInputs {
                settings: self.settings,
                is_dark: self.is_dark,
                width_dips: self.width_dips,
                height_dips: height,
                header_height_dips: header_h,
                bottom_inset: Self::bottom_inset(),
                scroll_offset: self.scroll_offset,
                notch_stats: false,
                // The popup is the full card: no trailing "open details" button.
                allow_open_full: false,
                copied_clip: self.copied_clip.map(|(entry, _)| entry),
                media_scrub_ratio: self.media_scrub_ratio,
                hovered_media_bar: self.hovered_media_bar,
                clock: ClockDetailInputs {
                    selected_day: self.clock_selected_day,
                    note_draft: &self.clock_note_draft,
                    note_input_focused: self.clock_note_input_focused,
                    hovered_day: self.clock_hovered_day,
                    hovered_drawer_target: self.clock_hovered_drawer_target,
                },
            };
            let model = build_dock_detail_model(self.runtime, &id, &inputs);
            self.scroll_offset = model.clamp_scroll(self.scroll_offset);
            if let Some(measured) = model.measured_height {
                let fitted = measured.min(self.available_height_dips().max(COMPACT_HEIGHT_DIPS));
                // An open card only grows: a data tick must not make it jump shorter.
                self.height_dips = if self.window_rect.is_some() {
                    fitted.max(previous)
                } else {
                    fitted
                };
            }
            self.model = Some(model);
        }
        let initial = self.window_rect.is_none();
        let old_y = self.window_rect.map(|rect| rect.1);
        self.position_window();
        if let (Some(old_y), Some(new_y)) = (old_y, self.window_rect.map(|rect| rect.1)) {
            self.start_height_morph(previous, old_y - new_y);
        }
        self.render_chrome();
        self.sync_backdrop();
        self.render_header();
        self.render_body();
        self.sync_plate();
        if !initial && let Some(dcomp) = self.dcomp.as_mut() {
            dcomp.commit_if_dirty();
        }
    }

    fn sync_render_timer(&mut self) {
        // tick_timers also advances background sessions and expires Keep Awake.
        // Preserve that cadence while any of them is active. Start and Resume
        // both render synchronously and rearm before the next data tick.
        let active = self.runtime.stopwatch_running
            || self.runtime.countdown_running
            || self.runtime.focus_running
            || self.runtime.awake.is_active();
        let needed = needs_fast_render(&self.widget_id, active);
        if needed == self.render_timer {
            return;
        }
        // SAFETY: the timer is scoped to this card's live HWND on the UI thread.
        unsafe {
            if needed {
                self.render_timer = SetTimer(self.hwnd, TIMER_RENDER, RENDER_FAST_MS, None) != 0;
            } else {
                KillTimer(self.hwnd, TIMER_RENDER);
                self.render_timer = false;
            }
        }
    }

    /// Ambient mesh and sky between the capsule and the card, as behind the Island's page.
    fn sync_backdrop(&mut self) {
        let os_animations = win32::client_area_animations_enabled();
        let CardBackdrop {
            palette,
            mode,
            scene,
        } = card_backdrop(
            self.runtime,
            &self.widget_id,
            self.settings,
            self.is_dark,
            os_animations,
        );
        let (w, h) = self.size_px();
        let inset = self.clip_inset_px();
        let radius_px = (FLOATING_EXPANDED_RADIUS_DIPS * self.dpi - inset).max(0.0);
        if let (Some(dcomp), Some(ambient)) =
            (self.dcomp.as_ref(), self.visuals.ambient.as_deref_mut())
        {
            ambient.sync_and_position(
                dcomp,
                palette,
                mode,
                inset,
                inset,
                w as f32 - inset * 2.0,
                h as f32 - inset * 2.0,
                radius_px,
            );
        }
        match scene {
            Some(scene) => {
                self.render_sky(scene, false);
            }
            None if self.sky_key.take().is_some() => {
                self.visuals.sky.set_content(None);
                self.visuals.sky.hide();
                self.sky.release_surface();
            }
            None => {}
        }
        let animate = scene.is_some_and(|scene| scene.is_animated())
            && os_animations
            && effective_animations_enabled(
                self.settings.animations_enabled,
                self.settings.focus_mode,
            );
        if animate != self.sky_timer {
            self.sky_timer = animate;
            self.sky.reset_clock();
            // SAFETY: `hwnd` is this card's live window on the owning UI thread.
            unsafe {
                if animate {
                    SetTimer(self.hwnd, TIMER_SKY, ATMOSPHERE_INTERVAL_MS, None);
                } else {
                    KillTimer(self.hwnd, TIMER_SKY);
                }
            }
        }
    }

    /// Draws the sky when its inputs changed, or always for a new animation frame.
    /// Returns whether the surface was actually redrawn.
    fn render_sky(&mut self, scene: AtmosphereScene, next_frame: bool) -> bool {
        let (w, h) = self.size_px();
        let dark_family =
            self.is_dark || self.settings.dynamic_island_background == SurfaceBackground::TrueBlack;
        let key = (scene, w, h, dark_family);
        if !next_frame && self.sky_key == Some(key) {
            return false;
        }
        let Some(dcomp) = self.dcomp.as_ref() else {
            return false;
        };
        let inset = self.clip_inset_px();
        let radius_px = (FLOATING_EXPANDED_RADIUS_DIPS * self.dpi - inset).max(0.0);
        DcompEngine::update_rounded_clip_rect(
            &self.visuals.sky_clip,
            inset,
            inset,
            w as f32 - inset,
            h as f32 - inset,
            radius_px,
            radius_px,
        );
        if let Ok(surface) = self.sky.render_surface(
            dcomp,
            scene,
            self.width_dips,
            self.height_dips,
            self.dpi,
            dark_family,
        ) && self.visuals.sky.try_set_content(Some(&surface)).is_ok()
        {
            self.visuals.sky.set_opacity(1.0);
            self.visuals.sky.set_transform(1.0, 1.0, 0.0, 0.0);
            self.sky_key = Some(key);
            return true;
        }
        false
    }

    /// One `TIMER_SKY` frame.
    fn step_sky(&mut self) {
        let Some((scene, ..)) = self.sky_key.filter(|_| !self.done) else {
            return;
        };
        self.sky.step(scene, self.width_dips, self.height_dips);
        if self.render_sky(scene, true)
            && let Some(dcomp) = self.dcomp.as_mut()
        {
            // The surface is redrawn in place, which no node setter reports as a change.
            dcomp.commit();
        }
    }

    fn size_px(&self) -> (i32, i32) {
        (
            (self.width_dips * self.dpi).ceil().max(1.0) as i32,
            (self.height_dips * self.dpi).ceil().max(1.0) as i32,
        )
    }

    fn position_window(&mut self) {
        let (w, h) = self.size_px();
        let (x, y) = flyout_origin(
            self.edge,
            &self.screen,
            self.anchor.0,
            self.anchor.1,
            w,
            h,
            self.margin_px,
        );
        let rect = (x, y, w, h);
        if self.window_rect == Some(rect) {
            return;
        }
        let first = self.window_rect.is_none();
        unsafe {
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | if first { 0 } else { SWP_NOZORDER },
            );
        }
        self.window_rect = Some(rect);
        self.chrome_key.clear();
        let radius_px = FLOATING_EXPANDED_RADIUS_DIPS * self.dpi;
        if let Some(glass) = self.spatial_glass.as_mut() {
            glass.sync_rect(0.0, 0.0, w as f32, h as f32, radius_px, self.dpi, 0.0, 0.0);
        }
    }

    fn render_chrome(&mut self) {
        let Some(dcomp) = self.dcomp.as_ref() else {
            return;
        };
        let settings = &*self.settings;
        let fill_rgb = island_fill_rgb(settings, self.is_dark);
        let border_rgb = settings
            .widget_border_color
            .as_deref()
            .and_then(design::parse_hex_rgb)
            .unwrap_or(if self.is_dark {
                (0xff, 0xff, 0xff)
            } else {
                (0x18, 0x18, 0x1b)
            });
        let border_width = settings.widget_border_thickness.clamp(0.0, 8.0) as f32;
        let glass_host_active = self.glass_host_active();
        let key = format!(
            "{:.1}|{:.1}|{}|{}|{:.3}|{:?}|{fill_rgb:?}|{border_rgb:?}|{border_width:.2}|{glass_host_active}",
            self.width_dips,
            self.height_dips,
            self.dpi,
            self.is_dark,
            settings.dynamic_island_opacity,
            settings.dynamic_island_background,
        );
        if key == self.chrome_key {
            return;
        }
        let header = island_header_layout_for_height(
            self.width_dips,
            self.header_height_dips(),
            self.height_dips,
            1,
            0,
            false,
            false,
        );
        let render = IslandChromeRender {
            width_dips: self.width_dips,
            height_dips: self.height_dips,
            dpi: self.dpi,
            is_dark: self.is_dark,
            opacity: settings.dynamic_island_opacity as f32,
            background: settings.dynamic_island_background,
            fill_rgb,
            top_flush: false,
            radius_dips: FLOATING_EXPANDED_RADIUS_DIPS,
            layout: &header,
            current_page: 0,
            expanded: true,
            hovered_btn: None,
            pressed_btn: None,
            controls_visible: false,
            border_rgb,
            border_width_dips: border_width,
            glass_host_active,
            dividers_dips: &[],
            show_pin: false,
            pinned: false,
            waveform_active: false,
            minimal: false,
            lyric_pill: None,
            bare: true,
        };
        if let Ok(surface) = dcomp.create_island_chrome_surface(&render)
            && self.visuals.chrome.try_set_content(Some(&surface)).is_ok()
        {
            self.chrome_key = key;
        }
    }

    /// Compact chip above a generic card, exactly where the island draws it.
    fn header_chip_rect(&self) -> DipRect {
        let header = island_header_layout_for_height(
            self.width_dips,
            COMPACT_HEIGHT_DIPS,
            self.height_dips,
            1,
            0,
            false,
            false,
        );
        let vp_w = header.content_width();
        let w = sanitize_width(
            self.runtime
                .widget_width_dips_with_settings(&self.widget_id, self.settings),
        )
        .min(vp_w);
        let x = header.content_left + ((vp_w - w) * 0.5).max(0.0);
        (x, header.chip_top, x + w, header.chip_top + header.chip_h)
    }

    fn render_header(&mut self) {
        if self.own_header() {
            if !self.header_key.is_empty() {
                self.visuals.header.set_content(None);
                self.visuals.header.hide();
                self.header_key.clear();
            }
            return;
        }
        let rect = self.header_chip_rect();
        let (w, h) = (rect.2 - rect.0, rect.3 - rect.1);
        let spec = self
            .runtime
            .chip_spec(&self.widget_id, self.settings, self.is_dark);
        let border_rgb = self
            .settings
            .widget_border_color
            .as_deref()
            .and_then(design::parse_hex_rgb);
        let border_width = self.settings.widget_border_thickness.clamp(0.0, 8.0) as f32;
        let mut key = String::with_capacity(160);
        spec.write_cache_key(&mut key);
        let _ = write!(key, "|{w:.1}|{h:.1}|{}|{}|{rect:?}", self.dpi, self.is_dark);
        if key == self.header_key {
            return;
        }
        let Some(dcomp) = self.dcomp.as_ref() else {
            return;
        };
        if let Ok(surface) = dcomp.create_widget_chip_surface_with_chrome(
            &spec,
            w,
            h,
            self.dpi,
            self.is_dark,
            WidgetInteraction::Idle,
            border_rgb,
            border_width,
            ChipChrome::Bare,
        ) && self.visuals.header.try_set_content(Some(&surface)).is_ok()
        {
            self.visuals.header.set_opacity(1.0);
            self.visuals.header.set_transform(
                1.0,
                1.0,
                (rect.0 * self.dpi).round(),
                (rect.1 * self.dpi).round(),
            );
            self.header_key = key;
        }
    }

    fn render_body(&mut self) {
        let Some(dcomp) = self.dcomp.as_ref() else {
            return;
        };
        let (dpi, is_dark, glass) = (self.dpi, self.is_dark, self.glass_host_active());
        // Redesigned cards paint no hover/press state: the plate shows it, so a
        // pointer move never redraws the body.
        let (hovered, pressed) = if self.plate_active() {
            (None, None)
        } else {
            (self.hovered_action, self.pressed_action)
        };
        let (key, surface, panel) = if let Some(body) = &self.system {
            let key = format!(
                "system|{}|{:?}|{:?}|{:?}|{dpi}|{is_dark}|{:?}|{:?}",
                self.widget_id, body.card, body.spec.actions, body.layout, hovered, pressed,
            );
            if key == self.detail_key {
                return;
            }
            let state = SystemCardState { hovered, pressed };
            (
                key,
                dcomp.create_island_system_surface(
                    &body.card,
                    &body.spec,
                    &body.layout,
                    dpi,
                    is_dark,
                    &state,
                ),
                body.layout.panel,
            )
        } else if let Some(model) = &self.model {
            let key = model.cache_key(
                &self.widget_id,
                dpi,
                is_dark,
                glass,
                hovered,
                pressed,
                self.clock_hovered_drawer_target,
            );
            if key == self.detail_key {
                return;
            }
            let shown = model.shown_spec();
            let label = loc::t("WidgetOpenDetails");
            let render = model.render(&shown, &label, dpi, is_dark, hovered, pressed);
            (
                key,
                dcomp.create_island_detail_surface(&render),
                model.layout.panel,
            )
        } else {
            return;
        };
        match surface {
            Ok(surface) if self.visuals.details.try_set_content(Some(&surface)).is_ok() => {
                self.visuals.details.set_opacity(1.0);
                self.visuals.details.set_transform(
                    1.0,
                    1.0,
                    (panel.0 * dpi).round(),
                    (panel.1 * dpi).round(),
                );
                self.detail_key = key;
            }
            _ => {
                self.visuals.details.set_content(None);
                self.visuals.details.hide();
                self.detail_key.clear();
            }
        }
    }

    /// Invalidates the body and redraws now.
    fn refresh(&mut self) {
        self.detail_key.clear();
        self.render();
    }

    /// Advances the shared runtime once, repaints the dock chips and the card.
    fn data_tick(&mut self) {
        self.runtime.tick(self.settings);
        {
            let runtime = &*self.runtime;
            let settings = &*self.settings;
            let is_dark = self.is_dark;
            let spec_for = |chip_id: &str| runtime.chip_spec(chip_id, settings, is_dark);
            (self.refresh_chips)(&spec_for);
        }
        self.render();
    }

    fn closing(&self) -> bool {
        self.motion.is_some_and(|m| m.close_from.is_some()) || self.card_motion.closing()
    }

    fn slide(&self) -> (f32, f32) {
        let (x, y) = slide_offset(self.edge, 1);
        let distance = SLIDE_OFFSET_DIPS * self.dpi;
        (x as f32 * distance, y as f32 * distance)
    }

    fn apply_pose(&mut self, alpha: f32) {
        let (x, y) = self.slide();
        let (x, y) = (x * (1.0 - alpha), y * (1.0 - alpha));
        if let Some(glass) = self.spatial_glass.as_mut() {
            glass.set_root_offset(x, y);
            glass.set_opacity(alpha);
        }
        if let Some(dcomp) = &self.dcomp {
            dcomp.set_root_offset_x(x);
            dcomp.set_root_offset_y(y);
            dcomp.animate_root_opacity(alpha, alpha, 0.0);
        }
    }

    fn start_motion(&mut self, close_from: Option<f32>) {
        let closing = close_from.is_some();
        if self.profile == MotionProfile::PrG {
            self.start_card_pose(closing);
            return;
        }
        if !FLYOUT_ANIMATIONS_ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
            self.done = closing;
            return;
        }
        let motion = CardMotion {
            start: Instant::now(),
            close_from,
        };
        let from = close_from.unwrap_or(0.0);
        let to = f32::from(!closing);
        // Glass lives on a separate compositor. Sample both roots together
        // when present, without rebuilding any card content.
        let native = self.spatial_glass.is_none()
            && self.dcomp.as_ref().is_some_and(|dc| {
                dc.animate_card(from, to, self.slide(), motion.duration_ms() / 1000.0)
            });
        if !native {
            self.apply_pose(from);
        }
        let interval = if native {
            CLOSE_ANIM_MS as u32
        } else {
            flyout_anim_interval_ms()
        };
        if (!native || closing) && unsafe { SetTimer(self.hwnd, TIMER_MOTION, interval, None) } == 0
        {
            self.apply_pose(to);
            self.done = closing;
            self.motion = None;
        } else {
            self.motion = Some(motion);
        }
    }

    fn step_motion(&mut self) {
        let Some(motion) = self.motion else {
            return;
        };
        let (alpha, finished) = motion.sample(Instant::now());
        self.apply_pose(alpha);
        if let Some(dc) = self.dcomp.as_mut() {
            dc.commit_if_dirty();
        }
        if finished {
            unsafe {
                KillTimer(self.hwnd, TIMER_MOTION);
            }
            self.motion = None;
            self.done = motion.close_from.is_some();
        }
    }

    fn close(&mut self) {
        if self.closing() {
            return;
        }
        for id in CONTENT_TIMERS {
            unsafe {
                KillTimer(self.hwnd, id);
            }
        }
        let from = self.motion.map_or(1.0, |m| m.sample(Instant::now()).0);
        // A PrG close starts from the pose sampled inside `start_card_pose`.
        self.start_motion(Some(from));
        if let Some(dc) = self.dcomp.as_mut() {
            dc.commit_if_dirty();
        }
    }

    fn close_with(&mut self, exit: IslandCardExit) {
        self.exit = exit;
        self.done = true;
    }

    // ---- PrG motion (compositor curves, no repaint per frame) ---------------

    fn plate_active(&self) -> bool {
        self.profile == MotionProfile::PrG && self.visuals.plate.is_some()
    }

    /// Follows the app animation gate (`animations_effective()`, mirrored into
    /// `FLYOUT_ANIMATIONS_ENABLED`); turning it off snaps every channel.
    fn refresh_motion_gate(&mut self) {
        let enabled = FLYOUT_ANIMATIONS_ENABLED.load(std::sync::atomic::Ordering::Relaxed);
        if enabled != self.card_motion.enabled {
            self.card_motion.set_enabled(enabled);
        }
    }

    fn native_motion(&self) -> bool {
        self.spatial_glass.is_none() && self.card_motion.driver == Driver::Native
    }

    fn pose_frame(&self) -> PoseFrame {
        let (sx, sy) = slide_offset(self.edge, 1);
        let (w, h) = self.size_px();
        PoseFrame {
            axis: (sx as f32 * self.dpi, sy as f32 * self.dpi),
            anchor: (
                w as f32 * 0.5 * (1.0 + sx as f32),
                h as f32 * 0.5 * (1.0 + sy as f32),
            ),
            // The glass host composes elsewhere and takes no scale.
            scale: self.spatial_glass.is_none(),
        }
    }

    fn apply_card_pose(&mut self, pose: CardPose) {
        let frame = self.pose_frame();
        if let Some(glass) = self.spatial_glass.as_mut() {
            glass.set_root_offset(frame.axis.0 * pose.slide, frame.axis.1 * pose.slide);
            glass.set_opacity(pose.alpha);
        }
        if let Some(dcomp) = &self.dcomp {
            dcomp.set_card_pose(pose, frame);
        }
    }

    /// Open (spring glide, anchored scale, 140 ms fade) or close (130 ms ease-in from
    /// the pose sampled now).
    fn start_card_pose(&mut self, closing: bool) {
        self.refresh_motion_gate();
        if !self.card_motion.enabled {
            self.done = closing;
            return;
        }
        let now = Instant::now();
        if closing {
            self.finish_height_morph();
        } else {
            let driver = if self.spatial_glass.is_some() {
                Driver::Stepped
            } else {
                Driver::Native
            };
            self.card_motion.set_driver(driver);
            self.motion_clock = now;
        }
        if closing {
            self.card_motion.start_close(now);
        } else {
            self.card_motion.start_open(now);
        }
        self.pose_bound = true;
        let frame = self.pose_frame();
        let native = self.native_motion()
            && self
                .dcomp
                .as_ref()
                .is_some_and(|dc| dc.animate_card_pose(&self.card_motion.pose_curves(now), frame));
        if !native {
            self.card_motion.set_driver(Driver::Stepped);
            self.apply_card_pose(self.card_motion.pose(now));
        }
        self.sync_motion_timer(now);
    }

    /// Reveals a card that grew while open; never runs with the glass host, during
    /// the open glide or while closing (the height then applies at once).
    fn start_height_morph(&mut self, previous: f32, shift_px: i32) {
        if self.profile != MotionProfile::PrG || self.closing() {
            return;
        }
        let target = self.height_dips;
        let delta = target - previous;
        let now = Instant::now();
        if delta <= 0.5 || !self.native_motion() || self.card_motion.opening(now) {
            return;
        }
        self.refresh_motion_gate();
        if self.card_motion.start_height(previous, target, now) != HeightStart::Started {
            return;
        }
        let morph = HeightMorph {
            shift_per_dip: shift_px as f32 / delta,
        };
        let curve = self.card_motion.height_curve(now);
        let (w, _) = self.size_px();
        let radius_px = FLOATING_EXPANDED_RADIUS_DIPS * self.dpi;
        let s = morph.shift_per_dip;
        let bound = self.dcomp.as_ref().is_some_and(|dc| {
            dc.animate_root_height(
                &curve.affine(0.0, self.dpi),
                &curve.affine(s * target, -s),
                w as f32,
                radius_px,
            )
        });
        if bound {
            self.height_morph = Some(morph);
        } else {
            self.card_motion.height.snap();
            self.finish_height_morph();
        }
        self.sync_motion_timer(now);
    }

    fn finish_height_morph(&mut self) {
        self.card_motion.height.snap();
        if self.height_morph.take().is_some()
            && let Some(dcomp) = &self.dcomp
        {
            let (w, _) = self.size_px();
            dcomp.set_root_height_clip(None, w as f32, 0.0);
        }
    }

    /// Glides the hover plate to the hovered control and sets its press wash.
    fn sync_plate(&mut self) {
        if !self.plate_active() {
            return;
        }
        let rect = self
            .hovered_action
            .and_then(|i| self.layout()?.buttons.get(i).copied())
            .filter(|r| r.2 - r.0 > 0.5 && r.3 - r.1 > 0.5);
        let press = rect.is_some() && self.pressed_action == self.hovered_action;
        if self.plate_target == Some((rect, press)) {
            return;
        }
        self.plate_target = Some((rect, press));
        self.refresh_motion_gate();
        let now = Instant::now();
        let plate = rect.map(|r| (r.0, r.1, r.2 - r.0, r.3 - r.1));
        self.card_motion.set_plate(plate, now);
        if plate.is_some() {
            self.card_motion.set_plate_press(press, now);
        }
        let curves = self.card_motion.plate_curves(now);
        let native = self.native_motion()
            && match (&self.visuals.plate, &self.dcomp) {
                (Some(visuals), Some(dcomp)) => visuals.animate(dcomp, self.dpi, &curves),
                _ => false,
            };
        if !native {
            if self.card_motion.has_active_animations(now) {
                self.card_motion.set_driver(Driver::Stepped);
            }
            self.apply_plate_frame(now);
        }
        self.sync_motion_timer(now);
        if let Some(dcomp) = self.dcomp.as_mut() {
            dcomp.commit_if_dirty();
        }
    }

    fn apply_plate_frame(&self, now: Instant) {
        if let Some(visuals) = &self.visuals.plate {
            let (rect, alpha, press) = self.card_motion.plate_frame(now);
            visuals.set_static(self.dpi, rect, alpha, press);
        }
    }

    /// Keeps exactly the timer `card_motion` asks for: one-shot settle on the native
    /// path, the frame interval when stepped, none once settled.
    fn sync_motion_timer(&mut self, now: Instant) {
        let request = self
            .card_motion
            .timer_request(now, flyout_anim_interval_ms());
        let interval = match request {
            TimerRequest::None => {
                if self.motion_timer.take().is_some() {
                    unsafe {
                        KillTimer(self.hwnd, TIMER_MOTION);
                    }
                }
                self.settle_card_motion();
                return;
            }
            TimerRequest::OneShot(ms) | TimerRequest::Periodic(ms) => ms,
        };
        if matches!(request, TimerRequest::Periodic(_))
            && matches!(self.motion_timer, Some(TimerRequest::Periodic(_)))
        {
            return;
        }
        if unsafe { SetTimer(self.hwnd, TIMER_MOTION, interval, None) } == 0 {
            self.motion_timer = None;
            self.card_motion.snap_all();
            self.settle_card_motion();
        } else {
            self.motion_timer = Some(request);
        }
    }

    /// Writes the settled static values once nothing moves.
    fn settle_card_motion(&mut self) {
        let now = Instant::now();
        if self.card_motion.closing() {
            self.done = true;
            return;
        }
        if self.height_morph.is_some() && !self.card_motion.height.active {
            self.finish_height_morph();
        }
        if std::mem::take(&mut self.pose_bound) {
            self.apply_card_pose(CardPose {
                slide: 0.0,
                scale: 1.0,
                alpha: 1.0,
            });
        }
        self.apply_plate_frame(now);
        if let Some(dcomp) = self.dcomp.as_mut() {
            dcomp.commit_if_dirty();
        }
    }

    /// `TIMER_MOTION` of a PrG card: one-shot settle, or one stepped frame.
    fn step_card_motion(&mut self) {
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(self.motion_clock)
            .as_secs_f32();
        self.motion_clock = now;
        if matches!(self.motion_timer, Some(TimerRequest::OneShot(_))) {
            unsafe {
                KillTimer(self.hwnd, TIMER_MOTION);
            }
            self.motion_timer = None;
        }
        let moving = self.card_motion.step(now, dt);
        if self.card_motion.driver == Driver::Stepped {
            if moving || self.card_motion.closing() {
                self.apply_card_pose(self.card_motion.pose(now));
            }
            self.apply_plate_frame(now);
            if let Some(dcomp) = self.dcomp.as_mut() {
                dcomp.commit_if_dirty();
            }
        }
        self.sync_motion_timer(now);
        if !moving && self.spatial_glass.is_none() {
            self.card_motion.set_driver(Driver::Native);
        }
    }

    // ---- hit testing (popup-local DIPs) ------------------------------------

    fn to_dips(&self, x_px: i32, y_px: i32) -> (f32, f32) {
        (x_px as f32 / self.dpi, y_px as f32 / self.dpi)
    }

    fn hit_action(&self, mx: f32, my: f32) -> Option<usize> {
        self.layout()?
            .buttons
            .iter()
            .position(|rect| rect_contains(*rect, mx, my))
    }

    fn hit_header(&self, mx: f32, my: f32) -> bool {
        !self.own_header() && rect_contains(self.header_chip_rect(), mx, my)
    }

    fn media_bar(&self) -> Option<DipRect> {
        let bar = self.model.as_ref()?.layout.media.as_ref()?.progress_bar;
        (bar.2 - bar.0 > 1.0).then_some(bar)
    }

    fn media_ratio_at_x(&self, mx: f32) -> Option<f32> {
        let bar = self.media_bar()?;
        let radius = widgets::media_ext::island_slider_thumb_radius(0.0);
        Some(crate::dock::dynamic_island::media_progress_ratio_px(
            mx - bar.0,
            bar.2 - bar.0,
            radius,
            1.0,
        ))
    }

    fn hit_media_bar(&self, mx: f32, my: f32) -> Option<f32> {
        let bar = self.media_bar()?;
        let hit = (bar.0 - 4.0, bar.1 - 8.0, bar.2 + 4.0, bar.3 + 8.0);
        if rect_contains(hit, mx, my) {
            self.media_ratio_at_x(mx)
        } else {
            None
        }
    }

    fn can_scrub_media(&mut self) -> bool {
        let snap = self.runtime.media_snapshot();
        let dur = snap.effective_duration_secs_f64();
        !snap.title.is_empty() && snap.can_seek && dur.is_finite() && dur > 0.0
    }

    fn seek_media_to_ratio(&mut self, ratio: f32) {
        let snap = self.runtime.media_snapshot();
        let dur = snap.effective_duration_secs_f64();
        if snap.title.is_empty() || !snap.can_seek || !dur.is_finite() || dur <= 0.0 {
            return;
        }
        let target_secs = (f64::from(ratio.clamp(0.0, 1.0)) * dur).clamp(0.0, dur);
        let now = self.runtime.now_secs();
        widgets::media_ext::confirm_seek(&mut self.runtime.media_timeline, target_secs, now);
        self.runtime.seek_media_coalesced(target_secs);
    }

    fn hit_clock_day(&self, mx: f32, my: f32) -> Option<(i32, u32, u32)> {
        if self.canonical() != "clock" {
            return None;
        }
        let clock_layout = self.model.as_ref()?.layout.clock.as_ref()?;
        let info = widgets::telemetry::local_clock_info();
        let day = hit_clock_calendar_day(
            clock_layout.cal_grid,
            info.year,
            info.month,
            info.first_day_of_week % 7,
            mx,
            my,
        )?;
        Some((info.year, info.month, day))
    }

    fn hit_clock_drawer(&self, mx: f32, my: f32) -> Option<ClockDrawerTarget> {
        if self.canonical() != "clock" {
            return None;
        }
        let drawer = self
            .model
            .as_ref()?
            .layout
            .clock
            .as_ref()?
            .notes_drawer
            .as_ref()?;
        if rect_contains(drawer.close_btn, mx, my) {
            return Some(ClockDrawerTarget::Close);
        }
        if rect_contains(drawer.add_btn, mx, my) {
            return Some(ClockDrawerTarget::Add);
        }
        if rect_contains(drawer.input_rect, mx, my) {
            return Some(ClockDrawerTarget::Input);
        }
        drawer
            .note_chips
            .iter()
            .position(|&(_, del_rect)| rect_contains(del_rect, mx, my))
            .map(ClockDrawerTarget::DeleteNote)
    }

    fn hit_system_slider(&self, mx: f32, my: f32) -> Option<(SystemSlider, DipRect)> {
        let layout = self.system.as_ref()?.layout.system.as_ref()?;
        layout.sliders.iter().find_map(|slider| {
            let t = slider.track;
            rect_contains((t.0 - 4.0, t.1 - 4.0, t.2 + 4.0, t.3 + 4.0), mx, my)
                .then_some((slider.kind, t))
        })
    }

    fn apply_system_slider(&mut self, kind: SystemSlider, ratio: f32) {
        let percent = slider_percent(kind, ratio);
        match kind {
            SystemSlider::Volume => self.runtime.set_island_volume(u32::from(percent)),
            SystemSlider::Brightness => self.runtime.set_island_brightness(percent, self.settings),
            // Island opacity belongs to the island's own Quick Settings card.
            SystemSlider::Opacity => return,
        }
        self.refresh();
    }

    // ---- pointer ------------------------------------------------------------

    fn handle_mouse_move(&mut self, x_px: i32, y_px: i32) {
        if !self.tracking {
            self.tracking = true;
            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                TrackMouseEvent(&raw mut tme);
            }
        }
        let (mx, my) = self.to_dips(x_px, y_px);
        if let Some(glass) = self.spatial_glass.as_mut() {
            glass.set_pointer(x_px as f32, y_px as f32);
        }
        if let Some((kind, track)) = self.slider_drag {
            self.apply_system_slider(kind, island_slider_ratio(track, mx));
            return;
        }
        if self.media_scrub_ratio.is_some() {
            if let Some(ratio) = self.media_ratio_at_x(mx) {
                self.media_scrub_ratio = Some(ratio);
                self.hovered_media_bar = true;
                self.render();
            }
            return;
        }
        let next_action = self.hit_action(mx, my);
        let next_media_bar = self.hit_media_bar(mx, my).is_some();
        let next_day = self.hit_clock_day(mx, my).map(|(_, _, d)| d);
        let next_drawer = self.hit_clock_drawer(mx, my);
        if next_action != self.hovered_action
            || next_media_bar != self.hovered_media_bar
            || next_day != self.clock_hovered_day
            || next_drawer != self.clock_hovered_drawer_target
        {
            let only_action = next_media_bar == self.hovered_media_bar
                && next_day == self.clock_hovered_day
                && next_drawer == self.clock_hovered_drawer_target;
            self.hovered_action = next_action;
            self.hovered_media_bar = next_media_bar;
            self.clock_hovered_day = next_day;
            self.clock_hovered_drawer_target = next_drawer;
            if only_action && self.plate_active() {
                self.sync_plate();
            } else {
                self.render();
            }
        }
    }

    fn handle_mouse_leave(&mut self) {
        self.tracking = false;
        if let Some(glass) = self.spatial_glass.as_mut() {
            glass.clear_pointer();
        }
        if self.slider_drag.is_some() || self.media_scrub_ratio.is_some() {
            return;
        }
        if self.hovered_action.is_some()
            || self.hovered_media_bar
            || self.clock_hovered_day.is_some()
            || self.clock_hovered_drawer_target.is_some()
        {
            let only_action = !self.hovered_media_bar
                && self.clock_hovered_day.is_none()
                && self.clock_hovered_drawer_target.is_none();
            self.hovered_action = None;
            self.hovered_media_bar = false;
            self.clock_hovered_day = None;
            self.clock_hovered_drawer_target = None;
            if only_action && self.plate_active() {
                self.sync_plate();
            } else {
                self.render();
            }
        }
    }

    fn handle_lbutton_down(&mut self, x_px: i32, y_px: i32) {
        let (mx, my) = self.to_dips(x_px, y_px);
        unsafe {
            SetCapture(self.hwnd);
        }
        if let Some(action) = self.hit_action(mx, my) {
            self.pressed_action = Some(action);
            if self.plate_active() {
                self.hovered_action = Some(action);
                self.sync_plate();
            } else {
                self.render();
            }
            return;
        }
        if let Some(target) = self.hit_clock_drawer(mx, my) {
            match target {
                ClockDrawerTarget::Close => self.close_clock_notes_drawer(),
                ClockDrawerTarget::Input => {
                    self.clock_note_input_focused = true;
                    self.render();
                }
                ClockDrawerTarget::Add => self.commit_clock_note(),
                ClockDrawerTarget::DeleteNote(idx) => self.delete_clock_note(idx),
            }
            return;
        }
        if let Some(day) = self.hit_clock_day(mx, my) {
            self.toggle_clock_selected_day(day);
            return;
        }
        if self.clock_note_input_focused {
            self.clock_note_input_focused = false;
            self.render();
        }
        if let Some((kind, track)) = self.hit_system_slider(mx, my) {
            self.slider_drag = Some((kind, track));
            self.apply_system_slider(kind, island_slider_ratio(track, mx));
            return;
        }
        if let Some(ratio) = self.hit_media_bar(mx, my) {
            if self.can_scrub_media() {
                self.media_scrub_ratio = Some(ratio);
                self.hovered_media_bar = true;
                self.render();
            }
            return;
        }
        self.header_pressed = self.hit_header(mx, my);
    }

    fn handle_capture_changed(&mut self) {
        let had = self.slider_drag.take().is_some()
            || self.media_scrub_ratio.take().is_some()
            || self.pressed_action.take().is_some();
        self.header_pressed = false;
        if had {
            self.hovered_media_bar = false;
            self.render();
        }
    }

    fn handle_lbutton_up(&mut self, x_px: i32, y_px: i32) {
        let (mx, my) = self.to_dips(x_px, y_px);
        let slider = self.slider_drag.take();
        let scrub = self.media_scrub_ratio.take();
        let pressed = self.pressed_action.take();
        let header = std::mem::take(&mut self.header_pressed);
        unsafe {
            ReleaseCapture();
        }
        if let Some((kind, track)) = slider {
            self.apply_system_slider(kind, island_slider_ratio(track, mx));
            return;
        }
        if let Some(scrub_ratio) = scrub {
            let ratio = self.media_ratio_at_x(mx).unwrap_or(scrub_ratio);
            self.hovered_media_bar = self.hit_media_bar(mx, my).is_some();
            self.seek_media_to_ratio(ratio);
            self.render();
            return;
        }
        if let Some(action) = pressed {
            self.render();
            if self.hit_action(mx, my) == Some(action) {
                self.dispatch_detail_button(action);
            }
            return;
        }
        // The island collapses when its header chip is clicked again; the
        // popup closes the same way.
        if header && self.hit_header(mx, my) {
            self.close();
        }
    }

    fn handle_wheel(&mut self, delta: i16, screen_x: i32, screen_y: i32) {
        if delta == 0 {
            return;
        }
        let mut pt = POINT {
            x: screen_x,
            y: screen_y,
        };
        unsafe {
            windows_sys::Win32::Graphics::Gdi::ScreenToClient(self.hwnd, &raw mut pt);
        }
        let (mx, my) = self.to_dips(pt.x, pt.y);
        let viewport = self.layout().and_then(|layout| {
            layout.quote_viewport.or_else(|| {
                layout
                    .notch_stats
                    .as_ref()
                    .map(|stats| (stats.viewport, stats.max_scroll))
            })
        });
        if let Some((viewport, max_scroll)) = viewport
            && rect_contains(viewport, mx, my)
        {
            let step = -(f32::from(delta) / 120.0) * NOTCH_STATS_WHEEL_STEP_DIPS;
            let next = island_detail_scroll_offset(self.scroll_offset, max_scroll, step);
            if (next - self.scroll_offset).abs() > 0.1 {
                self.scroll_offset = next;
                self.render();
            }
            return;
        }
        if self.canonical() == "brightness" && self.settings.brightness_wheel_enabled() {
            let _ = self
                .runtime
                .adjust_brightness_wheel(i32::from(delta), None, self.settings);
            self.refresh();
        } else if self.canonical() == "media" && widgets::audio_wheel_volume_enabled(self.settings)
        {
            self.runtime
                .adjust_volume_wheel(i32::from(delta), widgets::volume_wheel_step(self.settings));
            self.refresh();
        }
    }

    // ---- keyboard -----------------------------------------------------------

    /// `true` when the key was consumed.
    fn handle_key(&mut self, vk: u16) -> bool {
        if self.clock_note_input_focused && self.clock_selected_day.is_some() {
            match vk {
                VK_ESCAPE => self.close_clock_notes_drawer(),
                VK_RETURN => self.commit_clock_note(),
                VK_BACK => {
                    if self.clock_note_draft.pop().is_some() {
                        self.render();
                    }
                }
                _ => return false,
            }
            return true;
        }
        match vk {
            VK_ESCAPE => {
                if self.clock_selected_day.is_some() {
                    self.close_clock_notes_drawer();
                } else {
                    self.close();
                }
            }
            VK_TAB => {
                let count = self.layout().map_or(0, |layout| layout.buttons.len());
                if count > 0 {
                    let shift = unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0;
                    self.hovered_action = island_key_cycle_index(self.hovered_action, count, shift);
                    self.render();
                }
            }
            VK_RETURN | VK_SPACE => {
                let count = self.layout().map_or(0, |layout| layout.buttons.len());
                if let Some(action) = self.hovered_action.filter(|a| *a < count) {
                    self.dispatch_detail_button(action);
                }
            }
            VK_UP | VK_DOWN => {
                if let Some((_, max_scroll)) = self.layout().and_then(|l| l.quote_viewport) {
                    let step = if vk == VK_DOWN { 48.0 } else { -48.0 };
                    self.scroll_offset =
                        island_detail_scroll_offset(self.scroll_offset, max_scroll, step);
                    self.render();
                }
            }
            _ => return false,
        }
        true
    }

    fn handle_char(&mut self, code_unit: u32) {
        if !self.clock_note_input_focused || self.clock_selected_day.is_none() {
            return;
        }
        let Some(ch) = decode_wm_char(&mut self.pending_surrogate, code_unit) else {
            return;
        };
        if ch.is_control() || self.clock_note_draft.chars().count() >= 120 {
            return;
        }
        self.clock_note_draft.push(ch);
        self.render();
    }

    // ---- clock notes ----------------------------------------------------------

    fn toggle_clock_selected_day(&mut self, day: (i32, u32, u32)) {
        if self.clock_selected_day == Some(day) {
            self.close_clock_notes_drawer();
            return;
        }
        self.clock_selected_day = Some(day);
        self.pending_surrogate = None;
        self.clock_note_draft.clear();
        self.clock_note_input_focused = true;
        self.refresh();
    }

    fn close_clock_notes_drawer(&mut self) {
        let was_open = self.clock_selected_day.take().is_some();
        self.clock_note_draft.clear();
        self.clock_hovered_drawer_target = None;
        self.clock_note_input_focused = false;
        if was_open {
            self.refresh();
        }
    }

    fn commit_clock_note(&mut self) {
        let Some(day) = self.clock_selected_day else {
            return;
        };
        let text = self.clock_note_draft.trim().to_owned();
        if text.is_empty() {
            return;
        }
        if let Ok(save_res) = self.runtime.reminders.add_note(day, &text) {
            if let Err(err) = save_res {
                opentaskbar_core::log::warn(format!(
                    "Could not persist island card calendar note: {err}"
                ));
            }
            self.clock_note_draft.clear();
            self.refresh();
        }
    }

    fn delete_clock_note(&mut self, idx: usize) {
        let Some(&id) = self
            .model
            .as_ref()
            .and_then(|model| model.clock_note_ids.get(idx))
        else {
            return;
        };
        if let Err(err) = self.runtime.reminders.remove(id) {
            opentaskbar_core::log::warn(format!(
                "Could not remove island card calendar note: {err}"
            ));
        }
        self.refresh();
    }

    // ---- actions ----------------------------------------------------------------

    /// Runs a nested modal prompt without the popup dismissing on its focus loss.
    fn prompt(&mut self, title: &str, label: &str, initial: &str) -> Option<String> {
        self.suppress_blur = true;
        let typed = {
            let _modal_guard = ModalFlyoutGuard::enter();
            crate::ui::prompt::ask_name(self.hwnd as usize, self.is_dark, title, label, initial)
        };
        self.suppress_blur = false;
        unsafe {
            KillTimer(self.hwnd, TIMER_BLUR_CLOSE);
            SetForegroundWindow(self.hwnd);
        }
        typed
    }

    /// Quick action of the card: the popup twin of the island's
    /// `dispatch_detail_button`.
    fn dispatch_detail_button(&mut self, index: usize) {
        let page_id = self.widget_id.clone();
        let (spec, is_system) = if let Some(body) = &self.system {
            (body.spec.clone(), true)
        } else if let Some(model) = &self.model {
            (model.spec.clone(), false)
        } else {
            return;
        };
        let index = if let Some(detail) = &spec.productivity {
            let targets = detail.targets();
            if let Some(&target) = targets.get(index) {
                self.dispatch_productivity_target(&page_id, &spec.title, target);
                return;
            }
            // Buttons after the list's own targets are the spec's actions.
            index - targets.len()
        } else {
            index
        };
        let index = if let Some(dev) = spec.dev.as_ref() {
            let mut links = dev.body.github_links();
            if let Some((_, url)) = links.nth(index) {
                crate::platform::pins::launch(url.to_owned());
                return;
            }
            index - dev.body.github_links().count()
        } else {
            index
        };
        let canonical = registry::canonical_widget_id(&page_id);
        let action_cap = if is_system || is_pack7_widget(&page_id) {
            spec.actions.len()
        } else {
            3
        };
        let Some(action) = spec.actions.get(index).filter(|_| index < action_cap) else {
            return;
        };
        if action.id == "open_flyout" {
            if crate::dock::dynamic_island::has_real_widget_flyout(&page_id) {
                self.close_with(IslandCardExit::OpenFlyout(page_id));
            }
            return;
        }
        if canonical == "currency" && action.id == "amount" {
            let value = self
                .prompt(&spec.title, &spec.title, &action.label)
                .and_then(|text| widgets::island_quotes::parse_amount(&text));
            if let Some(value) = value {
                self.runtime.converter_amount = value;
                self.refresh();
            }
            return;
        }
        if canonical == "currency" && action.id == "unit" {
            self.runtime.converter_base = self.runtime.converter_base.wrapping_add(1);
            self.refresh();
            return;
        }
        if canonical == "brightness" && action.id == "toggle_link" {
            let next = !self.settings.brightness_unison();
            self.settings.set_brightness_unison(next);
            self.settings_changed = true;
            self.refresh();
            return;
        }
        if self
            .runtime
            .handle_island_detail_action(&page_id, &action.id, self.settings)
        {
            self.runtime.tick(self.settings);
            self.refresh();
        }
    }

    fn dispatch_productivity_target(
        &mut self,
        page_id: &str,
        title: &str,
        target: widgets::island_productivity::ProductivityTarget,
    ) {
        use widgets::island_productivity::ProductivityTarget;
        let now = Instant::now();
        match target {
            ProductivityTarget::OpenNotes => {
                if crate::dock::dynamic_island::has_real_widget_flyout(page_id) {
                    self.close_with(IslandCardExit::OpenFlyout(page_id.to_owned()));
                }
                return;
            }
            ProductivityTarget::AddNote => {
                if let Some(text) = self.prompt(title, &loc::t("StickyNoteNew"), "") {
                    self.runtime.add_sticky_note(&text);
                }
            }
            ProductivityTarget::CopyClip(index) => {
                let Some((entry, content)) = self.runtime.island_clip(index) else {
                    return;
                };
                // SAFETY: `self.hwnd` is this island card window, owned by the calling UI thread.
                if unsafe {
                    crate::dock::clipboard_history::write_clipboard_entry(self.hwnd, &content)
                } {
                    self.copied_clip = Some((entry, now));
                }
            }
            ProductivityTarget::AwakeToggle => {
                self.runtime.awake.toggle(self.settings, now);
            }
            ProductivityTarget::AwakePreset(minutes) => {
                let keep_display = self.settings.awake_keep_display;
                self.runtime.awake.activate(minutes, keep_display, now);
            }
            ProductivityTarget::AwakeKeepDisplay => {
                self.settings.awake_keep_display = !self.settings.awake_keep_display;
                let _ = self.runtime.awake.tick(self.settings, now);
                self.settings_changed = true;
            }
        }
        self.runtime.tooltip_text = None;
        self.refresh();
    }

    fn handle_drop_files(&mut self, hdrop: usize) {
        let paths = win32::extract_dropped_files_bounded(
            hdrop,
            opentaskbar_core::local_widget_data::MAX_FILE_DROP_ITEMS,
        );
        if paths.is_empty() || self.canonical() != "filedrop" {
            return;
        }
        let max_items = self.settings.shelf_max_items();
        let added = self
            .runtime
            .local_widget_store
            .lock()
            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
            .and_then(|mut store| {
                widgets::local_widgets::add_file_drop_references(&mut store, &paths, max_items)
            });
        if let Err(err) = added {
            opentaskbar_core::log::warn(format!("Island card file drop failed: {err}"));
        }
        self.refresh();
    }

    // ---- dismissal ----------------------------------------------------------------

    fn dismiss_poll(&mut self) {
        if self.done
            || self.suppress_blur
            || self.slider_drag.is_some()
            || crate::ui::flyout::external_context_menu_active()
        {
            self.prev_buttons_mask = mouse_buttons_mask();
            self.hover_left_since = None;
            return;
        }
        let buttons = mouse_buttons_mask();
        let newly_pressed = buttons & !self.prev_buttons_mask;
        self.prev_buttons_mask = buttons;
        // Without a new press, a file drag or a hover grace period there is
        // nothing this poll could act on: skip the Win32 geometry queries.
        if newly_pressed == 0 && self.canonical() != "filedrop" && self.hover_anchor.is_none() {
            return;
        }
        let mut pt = POINT::default();
        let mut rc = RECT::default();
        let have_geom =
            unsafe { GetCursorPos(&raw mut pt) != 0 && GetWindowRect(self.hwnd, &raw mut rc) != 0 };
        if !have_geom {
            return;
        }
        let inside = pt.x >= rc.left && pt.x <= rc.right && pt.y >= rc.top && pt.y <= rc.bottom;
        if self.canonical() == "filedrop" {
            let pressed_on_explorer = newly_pressed & 1 != 0 && !inside && explorer_window_at(pt);
            let threshold = (4.0 * self.dpi).round() as i32;
            match self.file_drag.step(
                buttons & 1 != 0,
                pressed_on_explorer,
                (pt.x, pt.y),
                threshold,
            ) {
                FileDragStep::Hold => {
                    self.hover_left_since = None;
                    return;
                }
                FileDragStep::Dismiss => {
                    self.close();
                    return;
                }
                FileDragStep::Idle => {}
            }
        }
        if newly_pressed != 0 && !inside && !external_menu_at(pt) {
            self.close();
            return;
        }
        if let Some(anchor) = self.hover_anchor
            && !self.clock_note_input_focused
        {
            let pad = (8.0 * self.dpi).round() as i32;
            if point_in_hover_safe_zone(pt, rc, anchor, pad) {
                self.hover_left_since = None;
            } else {
                let now = Instant::now();
                let since = *self.hover_left_since.get_or_insert(now);
                if now.duration_since(since) >= HOVER_LEAVE_GRACE {
                    self.close();
                }
            }
        }
    }

    fn on_blur(&mut self) {
        if !self.suppress_blur && !self.done {
            unsafe { SetTimer(self.hwnd, TIMER_BLUR_CLOSE, BLUR_CLOSE_DELAY_MS, None) };
        }
    }

    fn cursor_id(&self) -> windows_sys::core::PCWSTR {
        if self.clock_note_input_focused
            && self.clock_hovered_drawer_target == Some(ClockDrawerTarget::Input)
        {
            IDC_IBEAM
        } else if self.hovered_action.is_some()
            || self.hovered_media_bar
            || self.clock_hovered_day.is_some()
            || self.clock_hovered_drawer_target.is_some()
            || self.slider_drag.is_some()
        {
            IDC_HAND
        } else {
            IDC_ARROW
        }
    }
}

/// Releases the re-entrancy flag when the outer dispatch unwinds.
struct CardDispatchGuard;

impl CardDispatchGuard {
    fn try_enter() -> Option<Self> {
        // `then_some` would build and drop a guard on refusal, clearing the outer flag.
        IN_CARD_DISPATCH.with(|active| (!active.replace(true)).then(|| Self))
    }
}

impl Drop for CardDispatchGuard {
    fn drop(&mut self) {
        IN_CARD_DISPATCH.with(|active| active.set(false));
    }
}

fn lparam_point(lparam: LPARAM) -> (i32, i32) {
    (
        i32::from((lparam as u32 & 0xffff) as i16),
        i32::from(((lparam as u32 >> 16) & 0xffff) as i16),
    )
}

unsafe extern "system" fn island_card_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut IslandCardState<'_>;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    if msg == WM_PAINT {
        // DirectComposition draws the content; only validate the client area.
        unsafe { ValidateRect(hwnd, std::ptr::null()) };
        return 0;
    }
    let Some(_guard) = CardDispatchGuard::try_enter() else {
        // A nested loop runs inside a handler that holds the state: never
        // close or destroy from here, and let the default handling run.
        return match msg {
            WM_CLOSE => 0,
            WM_ERASEBKGND => 1,
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        };
    };
    // SAFETY: the pointer is set by `show_island_card_popup` for the lifetime of
    // the modal loop and cleared before the state is dropped; the guard above
    // ensures a single live `&mut` on this thread.
    let state = unsafe { &mut *ptr };
    if msg == WM_TIMER && wparam == TIMER_MOTION {
        if state.profile == MotionProfile::PrG {
            state.step_card_motion();
        } else {
            state.step_motion();
        }
        return 0;
    }
    if state.closing() && msg != WM_CLOSE {
        if msg == WM_DROPFILES {
            unsafe {
                windows_sys::Win32::UI::Shell::DragFinish(wparam as _);
            }
            return 0;
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    match msg {
        WM_CLOSE => {
            state.done = true;
            0
        }
        WM_ERASEBKGND => 1,
        WM_SETCURSOR => {
            unsafe {
                SetCursor(LoadCursorW(std::ptr::null_mut(), state.cursor_id()));
            }
            1
        }
        WM_MOUSEMOVE => {
            let (x, y) = lparam_point(lparam);
            state.handle_mouse_move(x, y);
            0
        }
        WM_MOUSELEAVE => {
            state.handle_mouse_leave();
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = lparam_point(lparam);
            state.handle_lbutton_down(x, y);
            0
        }
        WM_LBUTTONUP => {
            let (x, y) = lparam_point(lparam);
            state.handle_lbutton_up(x, y);
            0
        }
        WM_CAPTURECHANGED => {
            state.handle_capture_changed();
            0
        }
        WM_MBUTTONUP => {
            let id = state.widget_id.clone();
            if state.runtime.handle_middle_click(&id, state.settings) {
                state.refresh();
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) & 0xffff) as i16;
            let (x, y) = lparam_point(lparam);
            state.handle_wheel(delta, x, y);
            0
        }
        WM_KEYDOWN => {
            if state.handle_key(wparam as u16) {
                0
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_CHAR => {
            state.handle_char(wparam as u32);
            0
        }
        WM_DROPFILES => {
            state.handle_drop_files(wparam);
            0
        }
        WM_TIMER if wparam == TIMER_LIVE => {
            state.data_tick();
            0
        }
        WM_TIMER if wparam == TIMER_RENDER => {
            if !state.render_timer || state.closing() {
                return 0;
            }
            if is_timer_card(&state.widget_id) {
                state.runtime.tick_timers(state.settings);
            }
            state.render();
            0
        }
        WM_TIMER if wparam == TIMER_SKY => {
            state.step_sky();
            0
        }
        WM_TIMER if wparam == TIMER_DISMISS => {
            state.dismiss_poll();
            0
        }
        WM_TIMER if wparam == TIMER_BLUR_CLOSE => {
            unsafe { KillTimer(hwnd, TIMER_BLUR_CLOSE) };
            // A file pressed in Explorer takes the focus; the dismissal poll follows it.
            if !state.suppress_blur
                && !state.file_drag.is_active()
                && unsafe { GetForegroundWindow() } != hwnd
            {
                state.close();
            }
            0
        }
        WM_KILLFOCUS => {
            state.on_blur();
            0
        }
        WM_ACTIVATE if wparam as u16 == 0 => {
            state.on_blur();
            0
        }
        WM_ACTIVATE => {
            unsafe { KillTimer(hwnd, TIMER_BLUR_CLOSE) };
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_keeps_dedicated_system_and_clipboard_flyouts() {
        for id in [
            "quicksettings",
            "clipboardhistory",
            "audio",
            "storage",
            "stats",
            "netspeed",
            "keyboard",
            "brightness",
        ] {
            assert!(keeps_dock_flyout(id), "{id} must keep the dock flyout");
            assert!(!opens_island_card(id), "{id} must not open the island card");
        }
        assert!(keeps_dock_flyout("SystemStats"));
        for alias in ["Brightness", "screenbrightness", "monitorbrightness"] {
            assert!(keeps_dock_flyout(alias), "{alias}");
            assert!(!opens_island_card(alias), "{alias}");
        }
    }

    #[test]
    fn finance_chips_open_dedicated_single_instrument_dock_flyouts() {
        for id in [
            "currency",
            "Currency",
            "currency:EUR-TRY",
            "currency:usd-jpy",
            "crypto",
            "crypto:SOL",
            "stockmarket",
            "stockmarket:NVDA",
        ] {
            assert!(!opens_island_card(id), "{id} must not open the island card");
            assert!(
                keeps_dock_flyout(id),
                "{id} must open its dedicated dock flyout"
            );
            assert!(
                !registry::widget_opens_no_dock_popup(id),
                "{id} opens its dedicated flyout"
            );
            assert!(registry::widget_has_flyout(id), "{id} has a flyout");
        }
    }

    #[test]
    fn world_clock_opens_no_popup_at_all() {
        assert!(!opens_island_card("worldclock"));
        assert!(!registry::widget_has_flyout("worldclock"));
    }

    #[test]
    fn markets_and_ai_open_no_popup_at_all() {
        for id in [
            "markets",
            "aiusage_claude",
            "aiusage_codex",
            "AiUsageClaude",
        ] {
            assert!(!opens_island_card(id), "{id} must not open the island card");
            assert!(
                registry::widget_opens_no_dock_popup(id),
                "{id} must open no dock popup"
            );
            assert!(
                !registry::widget_has_flyout(id),
                "{id} must not expose a flyout"
            );
        }
    }

    #[test]
    fn battery_chip_opens_no_popup_at_all() {
        for id in ["battery", "Battery"] {
            assert!(!registry::widget_has_flyout(id));
            assert!(registry::widget_opens_no_dock_popup(id));
            assert!(!keeps_dock_flyout(id));
            assert!(!opens_island_card(id));
        }
    }

    #[test]
    fn bluetooth_battery_opens_the_dedicated_dock_flyout() {
        assert!(!opens_island_card("bluetoothbattery"));
        assert!(keeps_dock_flyout("bluetoothbattery"));
        assert!(!registry::widget_opens_no_dock_popup("bluetoothbattery"));
        assert!(registry::widget_has_flyout("bluetoothbattery"));
    }

    #[test]
    fn stopwatch_chip_opens_the_dedicated_dial_flyout() {
        for id in ["stopwatch", "Stopwatch"] {
            assert!(registry::widget_has_flyout(id));
            assert!(!registry::widget_opens_no_dock_popup(id));
            assert!(keeps_dock_flyout(id));
            assert!(!opens_island_card(id));
        }
    }

    #[test]
    fn every_other_catalog_widget_opens_the_island_card() {
        for id in [
            "twitch",
            "kick",
            "social_youtube",
            "stickynotes",
            "quicknotes",
            "awake",
            "gitstatus",
            "githubactivity",
            "email",
            "todo",
            "filedrop",
            "screenshot",
            "media",
            "clock",
            "weather",
            "prayer",
            "focus",
            "countdown",
            "dayprogress",
            "weekprogress",
            "monthprogress",
            "yearprogress",
            "social_twitch",
            "social_kick",
            "social_instagram",
            "social_x",
        ] {
            assert!(
                !opens_island_card(id),
                "{id} should use the unified dock flyout"
            );
        }
        for catalog in registry::BUILTINS.iter().filter(|w| w.catalog) {
            let id = catalog.id;
            assert!(
                !opens_island_card(id),
                "all catalog widgets should use the unified dock flyout: {id}"
            );
        }
    }

    #[test]
    fn non_catalog_targets_keep_the_dock_flyout_path() {
        for id in [
            "quicknetworkwifi",
            "quicknetworkbt",
            "custom:demo",
            "colorpicker",
            "",
        ] {
            assert!(!opens_island_card(id), "{id} must not open the island card");
        }
    }

    #[test]
    fn card_exit_continues_from_cubic_entrance() {
        use std::time::Duration;
        let start = Instant::now();
        let open = CardMotion {
            start,
            close_from: None,
        };
        let half_open = Duration::from_secs_f32((OPEN_ANIM_MS * 0.5) / 1000.0);
        let mid = start + half_open;
        let (alpha, done) = open.sample(mid);
        assert!(!done);
        assert!(((1.0 - alpha) * SLIDE_OFFSET_DIPS - SLIDE_OFFSET_DIPS * 0.125).abs() < 1e-4);
        let exit = CardMotion {
            start: mid,
            close_from: Some(alpha),
        };
        assert_eq!(exit.sample(mid), (alpha, false));
        assert_eq!(exit.sample(mid + Duration::from_millis(130)), (0.0, true));
    }

    #[test]
    fn timers_and_media_repaint_between_data_ticks() {
        for id in ["Stopwatch", "countdown", "focus"] {
            assert!(needs_fast_render(id, true));
            assert!(!needs_fast_render(id, false));
        }
        for active in [true, false] {
            assert!(needs_fast_render("media", active));
            assert!(!needs_fast_render("weather", active));
        }
    }

    #[test]
    fn nested_dispatch_is_refused_until_the_outer_guard_is_dropped() {
        let outer = CardDispatchGuard::try_enter().expect("first entry");
        assert!(CardDispatchGuard::try_enter().is_none());
        // The refused attempt must not release the flag for the next one.
        assert!(CardDispatchGuard::try_enter().is_none());
        drop(outer);
        assert!(CardDispatchGuard::try_enter().is_some());
    }

    #[test]
    fn explorer_press_holds_the_file_drop_card_until_drop_or_click() {
        use FileDragStep::{Dismiss, Hold, Idle};
        let mut guard = FileDragGuard::default();
        assert_eq!(guard.step(true, false, (0, 0), 4), Idle);
        assert!(!guard.is_active());

        // Press, drag to the card, drop: the card stays and normal dismissal returns.
        assert_eq!(guard.step(true, true, (10, 10), 4), Hold);
        assert!(guard.is_active());
        assert_eq!(guard.step(true, false, (80, 10), 4), Hold);
        assert_eq!(guard.step(false, false, (10, 10), 4), Idle);
        assert!(!guard.is_active());

        // A plain click in Explorer still closes the card.
        assert_eq!(guard.step(true, true, (10, 10), 4), Hold);
        assert_eq!(guard.step(false, false, (12, 11), 4), Dismiss);
        assert!(!guard.is_active());
    }

    #[test]
    fn live_card_keeps_its_link_inside_a_small_work_area() {
        use crate::dock::dynamic_island::{island_live_detail_layout, island_live_expanded_height};
        let inset = IslandCardState::bottom_inset();
        let natural = island_live_expanded_height(FIXED_WIDTH_DIPS, inset);
        assert!((fitted_card_height("twitch", natural, 900.0) - natural).abs() < 1e-3);
        // 720p at 200 % with the taskbar and gaps removed.
        let height = fitted_card_height("twitch", natural, 290.0);
        assert!(height <= 290.0);
        let layout = island_live_detail_layout(
            FIXED_WIDTH_DIPS,
            MEDIA_EXPANDED_HEADER_DIPS,
            height,
            inset,
            true,
            1,
        );
        let link = layout.buttons[0];
        assert!(link.3 <= layout.panel.3 && layout.panel.3 <= height);
        let live = layout.live.as_ref().expect("live layout");
        assert!(live.thumbnail.3 > live.thumbnail.1 && live.thumbnail.3 < live.channel.1);
        // Fixed layouts are not squeezed.
        assert!((fitted_card_height("weather", 222.0, 100.0) - 222.0).abs() < 1e-3);
    }

    #[test]
    fn only_timer_cards_advance_before_a_repaint() {
        assert!(is_timer_card("Stopwatch") && is_timer_card("countdown") && is_timer_card("focus"));
        assert!(!is_timer_card("media"));
    }
}
