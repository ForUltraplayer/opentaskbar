#![allow(clippy::struct_excessive_bools)]
#![allow(unused_imports)]
use crate::flyout::*;

/// A pressed row of a drag group. It becomes a drag once the pointer moves far
/// enough; released before that, it is a plain click on `id`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RowDrag {
    pub(crate) group: u32,
    pub(crate) id: u32,
    pub(crate) from: usize,
    pub(crate) press_x: i32,
    pub(crate) press_y: i32,
    /// Where the row would land; `None` until the pointer has moved.
    pub(crate) to: Option<usize>,
}

pub struct FlyoutState<'a> {
    pub(crate) hwnd: HWND,
    pub(crate) tag: String,
    pub(crate) dpi: f32,
    pub(crate) is_dark: bool,
    pub(crate) spec: FlyoutSpec,
    pub(crate) anchor_x_px: i32,
    pub(crate) anchor_y_px: i32,
    pub(crate) edge: FlyoutEdge,
    pub(crate) use_anchor_position: bool,
    pub(crate) screen: RECT,
    pub(crate) width_px: i32,
    pub(crate) height_px: i32,
    pub(crate) x_px: i32,
    pub(crate) target_y_px: i32,
    pub(crate) slide_px: i32,
    pub(crate) anim_start: Instant,
    pub(crate) opacity: f32,
    pub(crate) close_from: f32,
    pub(crate) closing: bool,
    pub(crate) animating: bool,
    pub(crate) height_anim: Option<HeightTransition>,
    pub(crate) suppress_blur: bool,
    /// Dynamic blur guard: `true` while an external native menu is visible.
    /// Reset to `base_stays_open` when that menu closes.
    pub(crate) stays_open: bool,
    /// The caller's `stays_open` preference, restored after external-menu retention.
    pub(crate) base_stays_open: bool,
    pub(crate) hook: Option<HHOOK>,
    pub(crate) shadow_rings: u8,
    pub(crate) wheel_slider: Option<(u32, f32)>,
    pub(crate) wheel_any_slider_step: Option<f32>,
    pub(crate) on_secondary: Option<&'a mut dyn FnMut(u32) -> bool>,
    pub(crate) on_live: Option<&'a mut dyn FnMut(LiveEvent) -> LiveOutcome>,
    /// Optional handle woken by a background worker to trigger `LiveEvent::Update`.
    pub(crate) live_update: Option<LiveUpdateHandle>,
    /// Whether this live flyout's widget expects `LiveEvent::Update` ticks.
    pub(crate) tick_enabled: bool,
    /// Currently armed `TIMER_LIVE` interval; re-armed when the live spec
    /// switches between the 1 s cadence and the sub-second cadence,
    /// and `None` while the timer is disarmed (idle or paused stopwatch).
    pub(crate) live_tick_ms: Option<u32>,
    /// Sub-second cell repaints do not need a new power reading or layout.
    pub(crate) last_battery_sample: Instant,
    pub(crate) border: BorderStyle,
    /// Clear Crystal optical glass host (`topmost = false`) + DComp foreground (`topmost = true`),
    /// active strictly when `border.glass_config.enabled` is true.
    pub(crate) spatial_glass: Option<SpatialGlassHost>,
    pub(crate) dcomp_fg: Option<DCompForeground>,
    /// Per-target premultiplied `ID2D1Bitmap` cache for `ActionRow` / `AppRow` icons.
    pub(crate) buffer: Option<DibBuffer>,
    pub(crate) icon_bitmaps: D2dIconBitmapCache,
    /// Screen-reader elements of the tray flyout; empty for every other flyout.
    pub(crate) accessible: super::accessible::AccessibleItems,
    pub(crate) tray_ui: super::model::TrayGridUi,
    pub(crate) content_top_px: i32,
    pub(crate) viewport_h_px: i32,
    pub(crate) content_h_px: i32,
    pub(crate) scroll_y: i32,
    pub(crate) strip_viewport: Option<RECT>,
    pub(crate) strip_content_w_px: i32,
    pub(crate) strip_scroll_x: i32,
    /// Internally scrolling `ProcessTable` body: fixed row window, all-row
    /// height and the current vertical offset (only that area scrolls).
    pub(crate) process_bounds: Option<ProcessTableBounds>,
    pub(crate) process_scroll_y: i32,
    pub(crate) calendar_scroll: calendar::CalendarScroll,
    /// Smooth-scroll interpolation state for flyout vertical scroll, process
    /// table scroll and horizontal image strip scroll (0-CPU when settled).
    pub(crate) scroll_target_y: f32,
    pub(crate) scroll_pos_y: f32,
    pub(crate) process_scroll_target_y: f32,
    pub(crate) process_scroll_pos_y: f32,
    pub(crate) strip_scroll_target_x: f32,
    pub(crate) strip_scroll_pos_x: f32,
    pub(crate) scroll_anim: bool,
    pub(crate) scroll_frame: Instant,
    pub(crate) targets: Vec<HitTarget>,
    pub(crate) tray_click: TrayClickState,
    pub(crate) hovered_id: Option<u32>,
    pub(crate) pressed_id: Option<u32>,
    /// Last pointer position inside the flyout client area (physical px) for interactive charts.
    pub(crate) hover_pt: Option<(f32, f32)>,
    /// Animated `0..=1` hover intensity per target id, stepped by the existing animation timer
    /// so slider thumbs grow/shrink smoothly instead of snapping. Pruned to live targets.
    pub(crate) hover_t: HashMap<u32, f32>,
    /// While a slider thumb is animating the animation timer owns a frame loop
    /// (stopped once every value settles; no continuous timer while idle).
    pub(crate) hover_anim: bool,
    pub(crate) hover_frame: Instant,
    /// Spring-driven motion channels for [`FlyoutBlock::ScreenTimePanel`].
    pub(crate) screen_time_anim: Option<Box<ScreenTimeMotion>>,
    pub(crate) screen_time_frame: Instant,
    /// Animated springs/crossfades for `FlyoutBlock::PowerModePanel` (parked when settled).
    pub(crate) power_mode_anim: Option<PowerModeAnimState>,
    /// Spring-driven motion channels for [`FlyoutBlock::WirelessBatteryPanel`].
    pub(crate) wireless_battery_anim: Option<Box<WirelessBatteryMotion>>,
    pub(crate) wireless_battery_frame: Instant,
    /// A pressed row of a drag group, until the button is released.
    pub(crate) row_drag: Option<RowDrag>,
    /// `(id, track rect, is_seek)` — the third field selects `Seek` vs `Slider` events.
    pub(crate) dragging_slider: Option<(u32, RECT, bool)>,
    /// Last dispatched slider drag sample `(id, rounded_step, timestamp)` to
    /// coalesce high-polling-rate mouse moves without losing endpoint accuracy.
    pub(crate) last_slider_dispatch: Option<(u32, i32, Instant)>,
    /// In-place C2 `TextInput` editor: `(id, buffer)`.
    pub(crate) editing: Option<(u32, String)>,
    pub(crate) pending_surrogate: Option<u16>,
    pub(crate) keyboard_index: Option<usize>,
    pub(crate) keyboard_navigation: bool,
    pub(crate) tracking: bool,
    /// Pure touch gesture state machine fed by this flyout's `WM_TOUCH`
    /// contacts. One instance per flyout; the UI thread owns it, no locking.
    pub(crate) touch: crate::touch::TouchRecognizer,
    pub(crate) hover_anchor: Option<RECT>,
    pub(crate) hover_left_since: Option<Instant>,
    pub(crate) prev_buttons_mask: u8,
    pub(crate) selected: Option<FlyoutAction>,
    pub(crate) recorded_close: bool,
    pub(crate) done: AtomicBool,
}

// Modularized facade: implementation lives in the sibling `mod` files below.
mod charts;
mod gallery;
mod helpers;
mod methods;
mod paint;
mod screen_time;
mod team_b;
mod wireless_battery;

pub use self::charts::*;
pub use self::helpers::*;
pub use self::methods::*;
pub use self::paint::*;
