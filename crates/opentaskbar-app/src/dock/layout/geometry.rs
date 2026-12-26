#![allow(clippy::redundant_closure_for_method_calls)]
use crate::dock::layout::*;
use opentaskbar_core::settings::{
    MAX_ICON_PADDING, MIN_ICON_PADDING, ShowDesktopMode, dock_metrics,
};

// `DockMetrics` constants.
pub const HEADROOM_DIPS: f32 = 24.0;
pub const EDGE_TRIGGER_DIPS: f32 = 5.0;
pub const HIDDEN_OFFSET_MIN_DIPS: f32 = 72.0;
pub const MIN_CELL_SIZE_DIPS: f32 = 24.0;
pub const HOVER_SCALE: f32 = 1.5;
pub const INFLUENCE_RADIUS_DIPS: f32 = 135.0;
pub const PREVIEW_GAP_DIPS: f32 = 18.0;
pub const PREVIEW_BASE_GAP_DIPS: f32 = 10.0;

// Motion / gesture timings in milliseconds (`DockMetrics`, `WidgetHoverCoordinator`,
// `WindowThumbnailPreview`, `MainWindow.DragDrop`).
pub const REVEALED_GUARD_MS: u64 = 200;
pub const WIN_KEY_GRACE_MS: u64 = 600;
/// `LLKHF_INJECTED` in the low-level keyboard hook flags (`KBDLLHOOKSTRUCT`).
pub const LLKHF_INJECTED: u32 = 0x10;
/// `LLKHF_ALTDOWN`: an Alt modifier was held for the low-level key event.
pub const LLKHF_ALTDOWN: u32 = 0x20;
/// Win32 class name of the shell's per-monitor XAML/CoreWindow island host.
/// First-hover debounce before the thumbnail preview is shown.
///
/// 100 ms keeps a short grace so a fast sweep across the dock does not flicker
/// previews on every icon, but is well below the old 250 ms (which made the
/// preview feel late given that DWM thumbnails are only registered after the
/// popup is shown). Preview-to-preview switching is already instant, so only
/// the first show pays this cost.
pub const PREVIEW_GRACE_MS: u64 = 100;
pub const PREVIEW_DELAY_MS: u64 = 500;
pub const PREVIEW_FADE_MS: u64 = 140;
pub const ISLAND_ANIM_MS: u64 = 180;

/// The standard dock (Compact at 100%). A thinner shelf is drawn as this one
/// scaled down: spacing, corners, indicators and widgets shrink together.
/// Canonical definition lives in `opentaskbar_design` (shared with the design
/// layer's `widget_fit_scale`); re-exported here for the layout call sites.
pub use opentaskbar_design::SMALL_DOCK_SHELF_DIPS;
/// Magnification never exceeds 2x (the presets stop at `HOVER_SCALE`).
pub const MAX_FISHEYE_SCALE: f32 = 2.0;
/// `DockMetrics.AutoHideDelayMs`: delayed hide after the pointer leaves the dock.
pub const AUTOHIDE_DELAY_MS: u64 = 400;
/// `DockScrollViewer`: one wheel notch advances two cells.
pub const SCROLL_STEP_CELLS: f32 = 2.0;
/// An overflow smaller than half a DIP is just scroll-settling noise.
pub const OVERFLOW_THRESHOLD_DIPS: f32 = 0.5;

// ---- Single horizontal spacing model (#185) ------------------------------------
//
// `dock_icon_padding` belongs to the *gap*, never to the cell width. Applying it
// to both (as the old `cell = cell_h + pad` + `gap = 9 + pad` pairing did) counted
// it twice and made the shell group grow faster than the icons, which in turn
// shifted the Start button/flyout when spacing changed.
/// Baseline app-to-app gap (`DockMetrics` reference: 9 DIP).
pub const BASE_CELL_GAP_DIPS: f32 = 9.0;
/// Baseline gap between neighbouring shell buttons (Start/Search/TaskView).
pub const SHELL_GAP_DIPS: f32 = 4.0;
/// Baseline gap between widget chips and trailing tray/bin buttons.
pub const WIDGET_GAP_DIPS: f32 = 6.0;

pub use opentaskbar_design::small_dock_factor;
pub use opentaskbar_ui::layout::{
    CONTENT_EDGE_PAD_DIPS, ICON_RESERVED_SHELF_DIPS, PREVIEW_CARD_DIPS, PREVIEW_CARD_LARGE_DIPS,
    PROFILE_CELL_DIPS, PROFILE_HEADROOM_DIPS, PROFILE_ICON_DIPS, PROFILE_RADIUS_DIPS,
    PROFILE_SECONDARY_SHELF_DIPS, PROFILE_SHELF_DIPS, SizeProfile, effective_edge,
    magnification_expands_dock, profile_index, size_profile, size_profile_for_height,
    vertical_dock_enabled,
};

/// Top/bottom inset of widget, stack and tray hit cells inside the pill (6 DIP
/// on a regular dock).
pub fn cell_inset_dips(shelf_dips: f32) -> f32 {
    6.0 * small_dock_factor(shelf_dips)
}

/// Smallest shell glyph: 22 DIP on a standard dock.
pub fn shell_glyph_floor_dips(shelf_dips: f32) -> f32 {
    22.0 * small_dock_factor(shelf_dips)
}

/// Height of the section dividers (26 DIP on a regular dock).
pub fn divider_height_dips(shelf_dips: f32) -> f32 {
    26.0 * small_dock_factor(shelf_dips)
}

/// `RunningAppProjection.AggregateByExecutablePath`: merge all windows of a
/// shared host into one executable-keyed slot instead of grouping by AUMID.
/// On by default: windows of one app must appear as one dock icon with a
/// multi-window picker, not as separate icons. UWP frame-host windows stay
/// separated by AUMID in `running_group_key`.
pub fn aggregate_by_executable_path(settings: &DockSettings) -> bool {
    settings
        .extra
        .get("AggregateByExecutablePath")
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

/// Closest two neighbouring icons may come, edge to edge.
pub const MIN_ICON_SEPARATION_DIPS: f32 = 2.0;
/// Closest two widget cards may come.
pub const MIN_CARD_GAP_DIPS: f32 = 2.0;

/// The only place `dock_icon_padding` enters horizontal layout.
pub fn icon_padding_dips(settings: &DockSettings) -> f32 {
    settings
        .dock_icon_padding
        .clamp(MIN_ICON_PADDING, MAX_ICON_PADDING) as f32
}

/// Lowest gap between icon cells for a resolved profile. A cell is wider than
/// its icon, so cells may overlap (a negative gap) while the icons stay apart.
pub fn min_icon_gap_with(profile: SizeProfile) -> f32 {
    (profile.icon + MIN_ICON_SEPARATION_DIPS - profile.cell).min(0.0)
}

/// Single gap function: a baseline gap plus the user spacing, applied once.
///
/// Every section uses this helper (apps `9`, shell `4`, widgets/trail `6`), so a
/// spacing change grows all strides by exactly `padding` and never by `2*padding`.
pub fn gap_for_with(settings: &DockSettings, profile: SizeProfile, baseline: f32) -> f32 {
    let factor = small_dock_factor(profile.shelf);
    let baseline = if factor < 1.0 {
        (baseline * factor).round()
    } else {
        baseline
    };
    baseline + icon_padding_dips(settings)
}

// Nominal-profile entry point kept for the layout API and unit tests; the live
// dock resolves gaps from its per-monitor profile through `slot_gap_with`.
#[allow(dead_code)]
pub fn slot_gap(settings: &DockSettings) -> f32 {
    slot_gap_with(settings, size_profile(settings))
}

pub fn slot_gap_with(settings: &DockSettings, profile: SizeProfile) -> f32 {
    gap_for_with(settings, profile, BASE_CELL_GAP_DIPS).max(min_icon_gap_with(profile))
}

#[allow(dead_code)]
pub fn shell_gap(settings: &DockSettings) -> f32 {
    shell_gap_with(settings, size_profile(settings))
}

pub fn shell_gap_with(settings: &DockSettings, profile: SizeProfile) -> f32 {
    gap_for_with(settings, profile, SHELL_GAP_DIPS).max(min_icon_gap_with(profile))
}

#[allow(dead_code)]
pub fn widget_gap(settings: &DockSettings) -> f32 {
    widget_gap_with(settings, size_profile(settings))
}

pub fn widget_gap_with(settings: &DockSettings, profile: SizeProfile) -> f32 {
    // Widget cards fill their cells, so they cannot overlap like icon cells.
    gap_for_with(settings, profile, WIDGET_GAP_DIPS).max(MIN_CARD_GAP_DIPS)
}

/// Width of `count` equal cells separated by `gap` (no trailing gap).
pub fn section_width(cell: f32, gap: f32, count: usize) -> f32 {
    if count == 0 {
        0.0
    } else {
        cell * count as f32 + gap * (count.saturating_sub(1) as f32)
    }
}

/// Total content width of the four dock sections, including both inner edges.
/// Shared by pill auto-sizing and the scroll viewport so they cannot drift.
#[cfg(test)]
pub fn content_strip_width(shell_w: f32, apps_w: f32, widgets_w: f32, trail_w: f32) -> f32 {
    content_strip_width_with_edge_pad(shell_w, apps_w, widgets_w, trail_w, CONTENT_EDGE_PAD_DIPS)
}

pub(crate) fn content_strip_width_with_edge_pad(
    shell_w: f32,
    apps_w: f32,
    widgets_w: f32,
    trail_w: f32,
    edge_pad: f32,
) -> f32 {
    shell_w + apps_w + widgets_w + trail_w + edge_pad * 2.0
}

/// DIP rect of a shell cell centered on `center_x` (anchor/hit-test/draw parity).
#[cfg(test)]
pub fn centered_shell_rect(
    center_x: f32,
    base: f32,
    top: f32,
    bottom: f32,
) -> (f32, f32, f32, f32) {
    (center_x - base * 0.5, top, center_x + base * 0.5, bottom)
}

/// `content_alignment` decides where the content strip sits inside a wide pill:
/// returns `(strip_shift, widgets_shift)`. `strip_shift` moves the whole run;
/// `widgets_shift` additionally moves only the widgets and trailing group, so
/// `Split` opens the slack between the apps and the widgets.
pub fn content_alignment_offset(
    available: f32,
    used: f32,
    alignment: DockContentAlignment,
) -> (f32, f32) {
    let slack = (available - used).max(0.0);
    match alignment {
        DockContentAlignment::Left => (0.0, 0.0),
        DockContentAlignment::Center | DockContentAlignment::Unknown => {
            ((slack * 0.5).round(), 0.0)
        }
        DockContentAlignment::Right => (slack.round(), 0.0),
        DockContentAlignment::Split => (0.0, slack.round()),
    }
}

/// Plain wheel step for an overflowing dock (two cells per notch, C parity).
pub fn wheel_scroll_step(cell: f32, gap: f32) -> f32 {
    (cell + gap) * SCROLL_STEP_CELLS
}

pub fn has_scroll_overflow(max_scroll: f32) -> bool {
    max_scroll > OVERFLOW_THRESHOLD_DIPS
}

/// Returns the scroll offset that reveals an item rect in a shared viewport.
/// Item and viewport coordinates are measured at `current_offset`.
pub fn scroll_offset_for_visible_rect(
    current_offset: f32,
    max_scroll: f32,
    item_start: f32,
    item_end: f32,
    viewport_start: f32,
    viewport_end: f32,
) -> f32 {
    let max_scroll = if max_scroll.is_finite() {
        max_scroll.max(0.0)
    } else {
        0.0
    };
    let current_offset = if current_offset.is_finite() {
        current_offset.clamp(0.0, max_scroll)
    } else {
        0.0
    };
    if !item_start.is_finite()
        || !item_end.is_finite()
        || !viewport_start.is_finite()
        || !viewport_end.is_finite()
        || item_end < item_start
        || viewport_end <= viewport_start
    {
        return current_offset;
    }

    let offset_delta = if item_start < viewport_start {
        item_start - viewport_start
    } else if item_end > viewport_end {
        item_end - viewport_end
    } else {
        0.0
    };
    (current_offset + offset_delta).clamp(0.0, max_scroll)
}

// `DockFisheyeLayout` constants.
pub const SLOT_EXPANSION_FACTOR: f32 = 0.95;
pub const MAX_LIFT_DIPS: f32 = 4.0;
pub const MIN_NO_OVERLAP_GAP_DIPS: f32 = 4.0;
/// Crisp tracking spring while the pointer is over the apps strip.
pub const HOVER_SPRING_STIFFNESS: f32 = 500.0;
/// Sum of the raised-cosine weights across a full magnification arch.
pub const FULL_ARCH_WEIGHT_SUM: f32 = 2.8;

/// `DockSettings.NotificationBadgesEnabled` (default on). The value is a
/// typed settings field; an unknown `extra` key must never override it.
pub fn notification_badges_enabled(settings: &DockSettings) -> bool {
    settings.notification_badges_enabled
}

/// Secondary monitors get a light strip rather than a full clone by default.
pub fn secondary_light_strip_enabled(settings: &DockSettings) -> bool {
    match settings.extra.get("secondary_light_strip") {
        Some(serde_json::Value::Bool(v)) => *v,
        None => settings.show_on_all_monitors,
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecondaryLayout {
    /// Full dock on the primary monitor.
    PrimaryDock,
    /// Shelf reservation + clock/QS buttons, no widget strip or app list.
    LightStrip,
    /// No window at all (single-monitor mode).
    Hidden,
}

pub fn secondary_layout(settings: &DockSettings, is_primary: bool) -> SecondaryLayout {
    if is_primary {
        return SecondaryLayout::PrimaryDock;
    }
    if !settings.show_on_all_monitors {
        return SecondaryLayout::Hidden;
    }
    if secondary_light_strip_enabled(settings) {
        SecondaryLayout::LightStrip
    } else {
        SecondaryLayout::PrimaryDock
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockAxis {
    Horizontal,
    Vertical,
}

impl DockAxis {
    /// Coordinate of the dock strip's main axis in client DIPs.
    pub(crate) fn main_coordinate(self, x: f32, y: f32) -> f32 {
        match self {
            Self::Horizontal => x,
            Self::Vertical => y,
        }
    }

    /// Maps a main/cross point to client x/y coordinates.
    pub(crate) fn point(self, main: f32, cross: f32) -> (f32, f32) {
        match self {
            Self::Horizontal => (main, cross),
            Self::Vertical => (cross, main),
        }
    }

    /// Maps a main/cross-axis rectangle to physical client coordinates.
    pub(crate) fn rect(
        self,
        main_start: f32,
        cross_start: f32,
        main_end: f32,
        cross_end: f32,
    ) -> crate::dock::DipRect {
        match self {
            Self::Horizontal => (main_start, cross_start, main_end, cross_end),
            Self::Vertical => (cross_start, main_start, cross_end, main_end),
        }
    }

    /// Main-axis span of a physical client rectangle.
    pub(crate) fn main_span(self, rect: crate::dock::DipRect) -> (f32, f32) {
        match self {
            Self::Horizontal => (rect.0, rect.2),
            Self::Vertical => (rect.1, rect.3),
        }
    }

    /// Cross-axis span of a physical client rectangle.
    pub(crate) fn cross_span(self, rect: crate::dock::DipRect) -> (f32, f32) {
        match self {
            Self::Horizontal => (rect.1, rect.3),
            Self::Vertical => (rect.0, rect.2),
        }
    }

    /// Involution mapping logical main <-> physical main across `container`
    /// (`(start, end)`) for horizontal RTL docks.
    #[inline]
    pub(crate) fn phys_main_x(self, container: (f32, f32), x: f32) -> f32 {
        mirror_main_x(self, container, x)
    }

    /// Involution mapping a logical main-axis span `[l, r]` <-> physical span
    /// across `container` (`(start, end)`) for horizontal RTL docks.
    #[inline]
    pub(crate) fn phys_main_span(self, container: (f32, f32), l: f32, r: f32) -> (f32, f32) {
        mirror_main_span(self, container, l, r)
    }

    /// Involution mapping a logical client `DipRect` <-> physical `DipRect`
    /// across `container` (`(start, end)`) for horizontal RTL docks.
    #[inline]
    pub(crate) fn phys_rect(
        self,
        container: (f32, f32),
        rect: crate::dock::DipRect,
    ) -> crate::dock::DipRect {
        if rtl_horizontal(self) {
            (
                container.0 + container.1 - rect.2,
                rect.1,
                container.0 + container.1 - rect.0,
                rect.3,
            )
        } else {
            rect
        }
    }

    /// Mirrors a horizontal item starting at logical `x` with width `w` across
    /// `container`, returning its physical left edge (no-op for LTR/vertical).
    #[inline]
    pub(crate) fn phys_x_from_width(self, container: (f32, f32), x: f32, w: f32) -> f32 {
        if rtl_horizontal(self) {
            container.0 + container.1 - (x + w)
        } else {
            x
        }
    }
}

pub fn axis_for_edge(edge: DockEdge) -> DockAxis {
    match edge {
        DockEdge::Bottom | DockEdge::Unknown => DockAxis::Horizontal,
        DockEdge::Left | DockEdge::Right => DockAxis::Vertical,
    }
}

/// True when the dock lays out horizontally in a right-to-left UI locale.
/// Vertical docks and physical screen edges are intentionally excluded.
#[inline]
pub(crate) fn rtl_horizontal(axis: DockAxis) -> bool {
    axis == DockAxis::Horizontal && opentaskbar_ui::direction::direction().is_rtl()
}

/// Pure involution mapping logical main <-> physical main across `span`
/// (`(start, end)`) for a given `direction` on horizontal docks only.
#[inline]
pub(crate) fn mirror_main_x_for(
    axis: DockAxis,
    direction: opentaskbar_ui::direction::Direction,
    span: (f32, f32),
    x: f32,
) -> f32 {
    if axis == DockAxis::Horizontal && direction.is_rtl() {
        span.0 + span.1 - x
    } else {
        x
    }
}

/// Pointer position on the chip in logical `rect` and the chip's size, both in chip DIPs.
/// Chips with inline controls are painted in one order in every language, so on a
/// right-to-left dock their zones count from the physical left edge as well.
pub(crate) fn chip_point_for(
    axis: DockAxis,
    direction: opentaskbar_ui::direction::Direction,
    container: (f32, f32),
    rect: crate::dock::DipRect,
    fit: f32,
    (mx, my): (f32, f32),
) -> ((f32, f32), (f32, f32)) {
    let left = mirror_main_span_for(axis, direction, container, rect.0, rect.2).0;
    (
        ((mx - left) / fit, (my - rect.1) / fit),
        ((rect.2 - rect.0) / fit, (rect.3 - rect.1) / fit),
    )
}

/// Involution mapping logical main <-> physical main across `span` (`(start, end)`)
/// for horizontal RTL docks. Returns `x` unchanged in LTR and on vertical docks.
#[inline]
pub(crate) fn mirror_main_x(axis: DockAxis, span: (f32, f32), x: f32) -> f32 {
    mirror_main_x_for(axis, opentaskbar_ui::direction::direction(), span, x)
}

/// Pure involution mapping a logical main-axis span `[x0, x1]` <-> physical
/// `[p0, p1]` across `container` (`(start, end)`) for a given `direction`.
#[inline]
pub(crate) fn mirror_main_span_for(
    axis: DockAxis,
    direction: opentaskbar_ui::direction::Direction,
    container: (f32, f32),
    x0: f32,
    x1: f32,
) -> (f32, f32) {
    if axis == DockAxis::Horizontal && direction.is_rtl() {
        (
            container.0 + container.1 - x1,
            container.0 + container.1 - x0,
        )
    } else {
        (x0, x1)
    }
}

/// Involution mapping a logical main-axis span `[x0, x1]` <-> physical `[p0, p1]`
/// across `container` (`(start, end)`) for horizontal RTL docks.
#[inline]
pub(crate) fn mirror_main_span(
    axis: DockAxis,
    container: (f32, f32),
    x0: f32,
    x1: f32,
) -> (f32, f32) {
    mirror_main_span_for(
        axis,
        opentaskbar_ui::direction::direction(),
        container,
        x0,
        x1,
    )
}

pub fn is_vertical(edge: DockEdge) -> bool {
    axis_for_edge(edge) == DockAxis::Vertical
}

/// Sign that turns a positive bounce height into motion away from the screen
/// edge, inward onto the desktop: `-Y` on a bottom dock, `+X` on a left dock and
/// `-X` on a right dock.
pub fn bounce_direction(edge: DockEdge) -> f32 {
    match edge {
        DockEdge::Bottom | DockEdge::Unknown => -1.0,
        DockEdge::Left => 1.0,
        DockEdge::Right => -1.0,
    }
}

/// Signed off-screen offset used by auto-hide (negative hides to the left).
pub fn hide_offset(edge: DockEdge, cross_size_dips: f32) -> f32 {
    let magnitude = HIDDEN_OFFSET_MIN_DIPS.max(cross_size_dips + 16.0);
    if edge == DockEdge::Left {
        -magnitude
    } else {
        magnitude
    }
}

/// Computes the horizontal window origin along a bottom dock's monitor for a
/// normalized `0.0..=1.0` ratio, keeping the window inside `[monitor.left, monitor.right]`
/// with `margin_px` edge inset whenever the dock is narrower than the inset span.
pub fn horizontal_dock_origin_x(
    monitor: &MonitorInfo,
    window_w: i32,
    margin_px: i32,
    ratio: f32,
) -> i32 {
    let ratio = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let max_unclamped = monitor.right - window_w;
    if max_unclamped <= monitor.left {
        return monitor.left;
    }
    let centered = monitor.left + (monitor.width() - window_w) / 2;
    if (ratio - 0.5).abs() < f32::EPSILON {
        return centered.clamp(monitor.left, max_unclamped);
    }
    let margin = margin_px.max(0);
    let min_x = (monitor.left + margin).min(centered);
    let max_x = (monitor.right - window_w - margin)
        .max(centered)
        .min(max_unclamped);
    let span = (max_x - min_x).max(0);
    let x = min_x + (span as f32 * ratio).round() as i32;
    x.clamp(monitor.left, max_unclamped)
}

/// Computes exact signed physical window coordinates for a monitor.
/// `along_dips` is the strip length (width on Bottom, height on Left/Right);
/// `cross_dips` is its thickness (height on Bottom, width on Left/Right).
pub fn window_rect_for_edge(
    edge: DockEdge,
    monitor: &MonitorInfo,
    position: DockPosition,
    along_dips: f32,
    cross_dips: f32,
    margin_px: i32,
    full_width: bool,
) -> (i32, i32, i32, i32) {
    window_rect_for_edge_with_ratio(
        edge, monitor, position, None, along_dips, cross_dips, margin_px, full_width,
    )
}

/// Same as [`window_rect_for_edge`] with an optional per-display normalized
/// horizontal ratio (`0.0..=1.0`) for bottom docks.
#[allow(clippy::too_many_arguments)]
pub fn window_rect_for_edge_with_ratio(
    edge: DockEdge,
    monitor: &MonitorInfo,
    position: DockPosition,
    horizontal_ratio: Option<f32>,
    along_dips: f32,
    cross_dips: f32,
    margin_px: i32,
    full_width: bool,
) -> (i32, i32, i32, i32) {
    let dpi = monitor.dpi_scale.max(0.01);
    let along_px = ((along_dips * dpi).ceil() as i32).min(if is_vertical(edge) {
        monitor.height()
    } else {
        monitor.width()
    });
    let cross_px = ((cross_dips * dpi).ceil() as i32).min(if is_vertical(edge) {
        monitor.width()
    } else {
        monitor.height()
    });

    if is_vertical(edge) {
        let w = cross_px;
        let h = if full_width {
            (monitor.height() - margin_px * 2).max(1)
        } else {
            along_px.max(1)
        };
        let x = if edge == DockEdge::Left {
            monitor.left + margin_px
        } else {
            monitor.right - margin_px - w
        };
        let y = monitor.top + (monitor.height() - h) / 2;
        (x, y, w, h)
    } else {
        let w = if full_width {
            (monitor.width() - margin_px * 2).max(1)
        } else {
            along_px.max(1)
        };
        let h = cross_px;
        let ratio = horizontal_ratio.unwrap_or_else(|| position.horizontal_ratio());
        let x = horizontal_dock_origin_x(monitor, w, margin_px, ratio);
        (x, monitor.bottom - h, w, h)
    }
}

#[cfg(test)]
/// Returns `(start, size)` of the dock's main axis inside a physical rect.
pub fn axis_extent(edge: DockEdge, rect: (i32, i32, i32, i32)) -> (i32, i32) {
    let (x, y, w, h) = rect;
    if is_vertical(edge) { (y, h) } else { (x, w) }
}

#[cfg(test)]
/// Returns `(start, size)` of the dock's cross axis inside a physical rect.
pub fn cross_extent(edge: DockEdge, rect: (i32, i32, i32, i32)) -> (i32, i32) {
    let (x, y, w, h) = rect;
    if is_vertical(edge) { (x, w) } else { (y, h) }
}

/// Wheel delta resolution along the dock's main axis. `DockScrollViewer` always
/// applies `offset -= delta / 120 * cell * 2`, independent of the dock edge: a wheel-up
/// notch moves content toward the start on both bottom and side docks. Only the
/// horizontal wheel on a bottom dock keeps the +delta convention (Shift+wheel there
/// stands in for a horizontal swipe).
pub fn wheel_to_axis_delta(delta: i16, horizontal: bool, edge: DockEdge, step: f32) -> f32 {
    let dist = f32::from(delta) / 120.0 * step;
    match edge {
        DockEdge::Bottom | DockEdge::Unknown => {
            if horizontal {
                dist
            } else {
                -dist
            }
        }
        DockEdge::Left | DockEdge::Right => -dist,
    }
}

/// Show-desktop corner strip. Bottom: 10x~66 at the right edge. Side docks: a thin
/// horizontal strip at the bottom of the vertical dock.
pub fn show_desktop_strip_rect(
    edge: DockEdge,
    monitor: MonitorInfo,
    thick_dips: f32,
    length_dips: f32,
    dpi: f32,
) -> (i32, i32, i32, i32) {
    let t = (thick_dips.max(1.0) * dpi).round() as i32;
    let l = (length_dips.max(1.0) * dpi).round() as i32;
    match edge {
        DockEdge::Bottom | DockEdge::Unknown => (monitor.right - t, monitor.bottom - l, t, l),
        DockEdge::Left => (monitor.left, monitor.bottom - t, l, t),
        DockEdge::Right => (monitor.right - l, monitor.bottom - t, l, t),
    }
}

/// True when a cursor (physical pixels) lies in the auto-hide edge-trigger strip.
pub fn is_at_edge_trigger(edge: DockEdge, monitor: &MonitorInfo, x: i32, y: i32, dpi: f32) -> bool {
    let in_monitor =
        x >= monitor.left && x < monitor.right && y >= monitor.top && y < monitor.bottom;
    if !in_monitor {
        return false;
    }
    let band = ((EDGE_TRIGGER_DIPS * dpi).ceil() as i32).max(4) + 2;
    match edge {
        DockEdge::Left => x <= monitor.left + band,
        DockEdge::Right => x >= monitor.right - band,
        DockEdge::Bottom | DockEdge::Unknown => y >= monitor.bottom - band,
    }
}

/// Height of a side dock derived from content count (`ResizeSideDockToContent`).
pub fn side_dock_height_dips(
    item_count: usize,
    cell_dips: f32,
    chrome_dips: f32,
    show_desktop: bool,
    available_dips: f32,
) -> f32 {
    let count = item_count.max(1) as f32;
    let desktop_inset = if show_desktop { 7.0 } else { 0.0 };
    let natural = cell_dips * count + chrome_dips + 24.0 + desktop_inset;
    let available = available_dips.max(MIN_CELL_SIZE_DIPS);
    natural.clamp((MIN_CELL_SIZE_DIPS + chrome_dips).min(available), available)
}

/// `WM_APP_WINKEY_REVEAL` posts from the low-level hook must ignore injected
/// key events (synthetic Win taps from RemoteDesktop, automation, IME, ...).
pub fn is_injected_key_event(flags: u32) -> bool {
    flags & LLKHF_INJECTED != 0
}

/// A standalone Win tap is not standalone when Alt (hook flag), Ctrl or Shift
/// (`GetAsyncKeyState` high bit) was held. `ctrl_down`/`shift_down` are the raw
/// signed values from `GetAsyncKeyState`.
pub fn win_key_modifier_pressed(flags: u32, ctrl_down: i16, shift_down: i16) -> bool {
    flags & LLKHF_ALTDOWN != 0 || ctrl_down < 0 || shift_down < 0
}

/// Final gate for the low-level hook. The injected/modifier checks run before
/// the feature gate so `WIN_KEY_ALONE` is cleared on every rejected event.
pub fn win_key_reveal_allowed(gate: bool, injected: bool, modifier: bool) -> bool {
    gate && !injected && !modifier
}

/// A Win key-down the low-level hook swallowed instead of letting the system
/// see it, so a later alone-tap keyup can be swallowed too without leaving
/// other consumers believing Win is still held (the buffered-key pattern:
/// PowerToys/AutoHotkey style). While one is buffered, the first other-key
/// keydown replays a synthetic Win down so real chords keep working.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferedWinKey {
    /// `VK_LWIN`/`VK_RWIN` code of the swallowed press.
    pub vk_code: u32,
    /// Monitor snapshotted at keydown, forwarded to the reveal/toggle posts.
    pub monitor: usize,
    /// Set once another key was pressed while buffered (a chord, not a tap):
    /// the synthetic Win down has been replayed and the keyup must pass.
    pub combo_seen: bool,
    /// System tick of the last event that proved the key is held.
    pub last_seen: u32,
}

/// Longest pause between two events of a Win key that is still held: it repeats
/// until another key is pressed, at most 2 s apart with accessibility filters.
const WIN_REPEAT_GAP_MS: i32 = 3_000;
/// Time a replayed Win down gets to show up in the system key state.
const WIN_REPLAY_SETTLE_MS: i32 = 1_000;

/// Whether the keyup of a buffered press never reached the hook: an elevated
/// window or the secure desktop had the input by then, or the hook timed out.
/// Nobody holds Win any more, so later keys must not be read as Win chords.
/// `system_down` is the system's own state of the buffered side.
#[must_use]
pub fn win_press_lost(buffered: BufferedWinKey, system_down: bool, now: u32) -> bool {
    let silent = now.wrapping_sub(buffered.last_seen).cast_signed();
    if buffered.combo_seen {
        !system_down && silent > WIN_REPLAY_SETTLE_MS
    } else {
        silent > WIN_REPEAT_GAP_MS
    }
}

/// Decision of [`win_tap_decide`] for one keyboard-hook event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinTapAction {
    /// Leave the event (and any buffered press) untouched.
    Pass,
    /// Swallow this Win keydown (initial press or auto-repeat).
    SwallowDown,
    /// Replay a synthetic Win down for the buffered side, then keep
    /// processing the current event normally.
    InjectWinDown,
    /// Alone tap: swallow the keyup and toggle Start through the dock.
    SwallowUpToggle,
    /// Chord keyup: pass it so it pairs with the replayed synthetic down.
    PassUpAfterInject,
    /// Alone tap the reveal debounce rejected: replay the Win down now and
    /// pass the keyup, so the system still sees a complete native tap.
    InjectWinDownAndPassUp,
}

/// Caller-supplied context for [`win_tap_decide`], consulted only on the
/// branches that need it (eligibility at an unbuffered Win down, the reveal
/// debounce at a buffered keyup, plus the monitor snapshot to store).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WinTapContext {
    pub swallow_eligible: bool,
    pub debounce_allowed: bool,
    pub monitor: usize,
    /// At a buffered keyup: the system already has this side down. Windows
    /// ignores the swallow of a hook call that ran past its time limit.
    pub system_down: bool,
}

/// One hook event handed to [`win_tap_decide`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WinTapEvent {
    pub vk_code: u32,
    pub is_win: bool,
    pub is_key_down: bool,
    pub injected: bool,
    /// System tick of the event.
    pub time: u32,
    pub context: WinTapContext,
}

/// Pure buffered-key decision table for `win_key_hook`. Injected events
/// (including our own replayed Win down) always pass and never mutate state,
/// so a replay cannot re-enter the buffering logic.
#[must_use]
pub fn win_tap_decide(state: &mut Option<BufferedWinKey>, event: WinTapEvent) -> WinTapAction {
    if event.injected {
        return WinTapAction::Pass;
    }
    if let Some(mut buffered) = *state {
        // The buffered side itself: repeats swallow, a keyup ends the press.
        if event.is_win && event.vk_code == buffered.vk_code {
            if event.is_key_down {
                buffered.last_seen = event.time;
                *state = Some(buffered);
                return WinTapAction::SwallowDown;
            }
            *state = None;
            if buffered.combo_seen {
                return WinTapAction::PassUpAfterInject;
            }
            if event.context.system_down {
                // The swallowed down reached the system after all. Its keyup
                // must follow, or Win stays down for every later key.
                return WinTapAction::Pass;
            }
            if event.context.debounce_allowed {
                return WinTapAction::SwallowUpToggle;
            }
            return WinTapAction::InjectWinDownAndPassUp;
        }
        // Any other keydown (including the opposite Win side) is a chord
        // candidate: replay the buffered Win down exactly once.
        if event.is_key_down {
            if buffered.combo_seen {
                return WinTapAction::Pass;
            }
            buffered.combo_seen = true;
            buffered.last_seen = event.time;
            *state = Some(buffered);
            return WinTapAction::InjectWinDown;
        }
        return WinTapAction::Pass;
    }
    if event.is_win && event.is_key_down && event.context.swallow_eligible {
        *state = Some(BufferedWinKey {
            vk_code: event.vk_code,
            monitor: event.context.monitor,
            combo_seen: false,
            last_seen: event.time,
        });
        return WinTapAction::SwallowDown;
    }
    WinTapAction::Pass
}

pub(crate) const WIN_TRAY_FOCUS_KEY: u32 = 0x42; // B

/// Latch bit for a digit or the tray focus key (`0` for other keys).
#[must_use]
pub const fn win_slot_latch_bit(vk_code: u32) -> u16 {
    if vk_code >= 0x30 && vk_code <= 0x39 {
        1 << (vk_code - 0x30)
    } else if vk_code == WIN_TRAY_FOCUS_KEY {
        1 << 10
    } else {
        0
    }
}

/// True for auto-repeat of a `Win+digit` or `Win+B` press already dispatched.
#[must_use]
pub const fn win_slot_is_repeat(latch: u16, vk_code: u32) -> bool {
    latch & win_slot_latch_bit(vk_code) != 0
}

/// Phase of one `D` press seen by the hook. `Repeat` is an auto-repeat of a
/// press the hook already owned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShowDesktopKeyPhase {
    Down,
    Repeat,
    Up,
}

/// One keyboard event considered by the `Win+D` interception in
/// [`crate::dock::run::win_key_hook`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShowDesktopShortcutEvent {
    pub mode: ShowDesktopMode,
    pub vk: u32,
    pub d_vk: u32,
    pub phase: ShowDesktopKeyPhase,
    /// The event was produced by software (`LLKHF_INJECTED`), including our own
    /// replayed Win key and mask key.
    pub injected: bool,
    /// The Windows key is physically held or was swallowed by this hook.
    pub win_held: bool,
    /// Ctrl, Shift or Alt is held: the chord belongs to the shell or the app.
    pub modifier: bool,
}

/// What `win_key_hook` does with one `Win+D` event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShowDesktopShortcutAction {
    /// Leave the event to Windows and to the rest of the hook.
    Pass,
    /// Own the event: dispatch one Show Desktop operation for the target monitor.
    Dispatch,
    /// Auto-repeat of an already dispatched press: swallow without dispatching.
    SwallowRepeat,
}

/// Pure `Win+D` interception table. Only a physical `D` key-down with Win held
/// and no other modifier is owned; key-ups, injected events and every other key
/// pass. In the native mode nothing is ever owned, so Windows keeps handling
/// its global Show Desktop.
#[must_use]
pub fn show_desktop_shortcut_decide(event: ShowDesktopShortcutEvent) -> ShowDesktopShortcutAction {
    if event.injected || event.vk != event.d_vk || !event.mode.intercepts_win_d() {
        return ShowDesktopShortcutAction::Pass;
    }
    match event.phase {
        ShowDesktopKeyPhase::Up => ShowDesktopShortcutAction::Pass,
        ShowDesktopKeyPhase::Repeat => ShowDesktopShortcutAction::SwallowRepeat,
        ShowDesktopKeyPhase::Down if !event.win_held || event.modifier => {
            ShowDesktopShortcutAction::Pass
        }
        ShowDesktopKeyPhase::Down => ShowDesktopShortcutAction::Dispatch,
    }
}

/// Monitor a `Win+D` press targets. `None` means the press is not owned by
/// OpenTaskbar (native Windows behavior). `cursor_monitor` is the monitor under
/// the pointer; `active_window_monitor` is the monitor of the eligible
/// foreground application window, `0` when none exists. A result of `0` lets
/// the receiving Dock fall back to its own monitor.
#[must_use]
pub fn show_desktop_shortcut_target(
    mode: ShowDesktopMode,
    cursor_monitor: usize,
    active_window_monitor: usize,
) -> Option<usize> {
    match mode {
        ShowDesktopMode::WindowsDefault | ShowDesktopMode::Unknown => None,
        ShowDesktopMode::MonitorUnderCursor => Some(cursor_monitor),
        ShowDesktopMode::ActiveWindowMonitor => Some(if active_window_monitor != 0 {
            active_window_monitor
        } else {
            cursor_monitor
        }),
    }
}

/// Whether a settings change stops `Win+D` interception. Such a transition
/// must restore the outstanding Show Desktop sessions first: Windows' native
/// Show Desktop keeps no record of the windows this engine minimized, so they
/// would otherwise stay minimized behind a key that can no longer restore
/// them. Moving between interception modes (or into interception) keeps the
/// sessions reachable and changes nothing.
#[must_use]
pub fn show_desktop_mode_change_needs_restore(
    previous: ShowDesktopMode,
    next: ShowDesktopMode,
) -> bool {
    previous.intercepts_win_d() && !next.intercepts_win_d()
}

/// Single decision table for the Win-key reveal and its grace window: a Win tap
/// reveals the dock whenever the option is on. Fullscreen apps suppress the dock
/// in *every* `AutoHideMode`, including the default `AutoHideMode::Disabled`,
/// so the reveal must work there too. The mode stays in the signature so call
/// sites stay explicit about the policy they gate.
pub fn win_key_reveal_enabled(reveal_dock_on_win_key: bool, _auto_hide: AutoHideMode) -> bool {
    reveal_dock_on_win_key
}

/// Start flyout policy: when Start is open but the shell reposition thread could
/// not anchor it above the dock, hide the dock instead of leaving an overlap.
/// An attempt still in flight (`anchor_pending`) is *not* a failure: the ~800 ms
/// reposition window must not make the dock flicker while the shell animates.
pub fn start_menu_hide_fallback(
    menu_open: bool,
    anchored: bool,
    anchor_pending: bool,
    auto_hide: AutoHideMode,
) -> bool {
    menu_open && !anchored && !anchor_pending && auto_hide != AutoHideMode::Disabled
}

/// Converts a DIP button rect inside the dock window into a physical screen rect.
/// `window` is `(left, top, right, bottom)` in physical pixels; `button` is a
/// DIP rect relative to the window's client origin.
pub fn anchor_from_window_rect(
    window: (i32, i32, i32, i32),
    button: (f32, f32, f32, f32),
    dpi: f32,
) -> (i32, i32, i32, i32) {
    // Same floor as the other DPI consumers (wndproc, autohide, island): the
    // combined Windows DPI x dock multiplier is a valid 0.5 on a 50% dock at
    // 100% Windows scale, and the button is painted at that scale too.
    let scale = dpi.max(0.5);
    let (left, top, _, _) = window;
    let (bl, bt, br, bb) = button;
    (
        left + (bl * scale).round() as i32,
        top + (bt * scale).round() as i32,
        left + (br * scale).round() as i32,
        top + (bb * scale).round() as i32,
    )
}

/// Fullscreen detection used to suppress the secondary strip / island on a game.
pub fn is_full_screen_on_monitor(
    win: (i32, i32, i32, i32),
    monitor: &MonitorInfo,
    tolerance_px: i32,
) -> bool {
    let (x, y, w, h) = win;
    x <= monitor.left + tolerance_px
        && y <= monitor.top + tolerance_px
        && x + w >= monitor.right - tolerance_px
        && y + h >= monitor.bottom - tolerance_px
}

#[cfg(test)]
pub fn needs_own_shelf(existing_shelf_px: i32, dpi: f32, shelf_dips: f32) -> bool {
    needed_shelf_px(shelf_dips, dpi) > existing_shelf_px
}

#[cfg(test)]
pub fn needed_shelf_px(shelf_dips: f32, dpi: f32) -> i32 {
    (shelf_dips * dpi.max(0.01)).round() as i32
}

/// Missing shelf pixels the secondary dock must reserve.
#[cfg(test)]
pub fn missing_shelf_pixels(shelf_dips: f32, existing_shelf_px: i32, dpi: f32) -> i32 {
    (needed_shelf_px(shelf_dips, dpi) - existing_shelf_px).max(0)
}

/// `SHAppBarMessage` position flags: `ABE_LEFT=0, ABE_TOP=1, ABE_RIGHT=2, ABE_BOTTOM=3`;
/// bit `0x0040` (`ABM_NEW` caller refresh) is set only for side shelves.
pub fn appbar_position_flags(edge: DockEdge) -> u32 {
    match edge {
        DockEdge::Left => 0x0040,
        DockEdge::Right => 0x0042,
        DockEdge::Bottom | DockEdge::Unknown => 3,
    }
}

#[cfg(test)]
mod dock_axis_rtl_tests {
    use super::*;

    #[test]
    fn chip_points_count_from_the_physical_left_edge_in_both_directions() {
        use opentaskbar_ui::direction::Direction;

        // A 100 DIP chip at 2x near the start of a dock from 40 to 1040.
        let (dock, chip, fit) = ((40.0, 1040.0), (60.0, 10.0, 260.0, 90.0), 2.0);
        let point =
            |axis, direction, pointer| chip_point_for(axis, direction, dock, chip, fit, pointer);
        let horizontal = DockAxis::Horizontal;
        assert_eq!(
            point(horizontal, Direction::Ltr, (80.0, 50.0)),
            ((10.0, 20.0), (100.0, 40.0))
        );
        // Right to left, the same chip is drawn from 820 to 1020.
        assert_eq!(
            point(horizontal, Direction::Rtl, (840.0, 50.0)),
            ((10.0, 20.0), (100.0, 40.0))
        );
        assert_eq!(
            point(horizontal, Direction::Rtl, (1020.0, 50.0)).0,
            (100.0, 20.0)
        );
        for direction in [Direction::Ltr, Direction::Rtl] {
            assert_eq!(
                point(DockAxis::Vertical, direction, (80.0, 50.0)).0,
                (10.0, 20.0)
            );
        }
    }
    use opentaskbar_ui::direction::Direction;

    #[test]
    fn horizontal_rtl_involution_round_trips_points_and_spans() {
        let span = (100.0, 900.0);
        let p = 140.0;
        let mirrored = mirror_main_x_for(DockAxis::Horizontal, Direction::Rtl, span, p);
        assert_eq!(mirrored, 860.0);
        assert_eq!(
            mirror_main_x_for(DockAxis::Horizontal, Direction::Rtl, span, mirrored),
            p
        );
        let cell = (120.0, 168.0);
        let m_cell =
            mirror_main_span_for(DockAxis::Horizontal, Direction::Rtl, span, cell.0, cell.1);
        assert_eq!(m_cell, (832.0, 880.0));
        assert_eq!(
            mirror_main_span_for(
                DockAxis::Horizontal,
                Direction::Rtl,
                span,
                m_cell.0,
                m_cell.1
            ),
            cell
        );
    }

    #[test]
    fn ltr_and_vertical_axes_stay_unmirrored() {
        let span = (-1920.0, -920.0);
        assert_eq!(
            mirror_main_x_for(DockAxis::Horizontal, Direction::Ltr, span, -1800.0),
            -1800.0
        );
        assert_eq!(
            mirror_main_x_for(DockAxis::Vertical, Direction::Rtl, span, -1800.0),
            -1800.0
        );
        assert_eq!(
            mirror_main_span_for(DockAxis::Vertical, Direction::Rtl, span, -1800.0, -1750.0),
            (-1800.0, -1750.0)
        );
        // Negative multi-monitor horizontal coordinates mirror cleanly around their span.
        let neg_m =
            mirror_main_span_for(DockAxis::Horizontal, Direction::Rtl, span, -1800.0, -1750.0);
        assert_eq!(neg_m, (-1090.0, -1040.0));
        assert_eq!(
            mirror_main_span_for(DockAxis::Horizontal, Direction::Rtl, span, neg_m.0, neg_m.1),
            (-1800.0, -1750.0)
        );
    }
}
