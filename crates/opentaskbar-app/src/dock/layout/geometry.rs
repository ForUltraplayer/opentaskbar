// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::redundant_closure_for_method_calls)]
use crate::dock::layout::*;
use opentaskbar_core::settings::{MAX_ICON_PADDING, MIN_ICON_PADDING, dock_metrics};

// `DockMetrics` constants.
pub const HEADROOM_DIPS: f32 = 24.0;
pub const EDGE_TRIGGER_DIPS: f32 = 5.0;
pub const HIDDEN_OFFSET_MIN_DIPS: f32 = 72.0;
pub const MIN_CELL_SIZE_DIPS: f32 = 24.0;
pub const HOVER_SCALE: f32 = 1.5;
pub const INFLUENCE_RADIUS_DIPS: f32 = 135.0;
pub const PREVIEW_GAP_DIPS: f32 = 18.0;

// Motion / gesture timings in milliseconds (`DockMetrics`, `WidgetHoverCoordinator`,
// `WindowThumbnailPreview`, `MainWindow.DragDrop`).
pub const REVEALED_GUARD_MS: u64 = 200;
pub const WIN_KEY_GRACE_MS: u64 = 600;
/// `LLKHF_INJECTED` in the low-level keyboard hook flags (`KBDLLHOOKSTRUCT`).
pub const LLKHF_INJECTED: u32 = 0x10;
/// `LLKHF_ALTDOWN`: an Alt modifier was held for the low-level key event.
pub const LLKHF_ALTDOWN: u32 = 0x20;
/// Win32 class name of the shell's per-monitor XAML/CoreWindow island host.
pub const CORE_WINDOW_CLASS: &str = "windows.ui.core.corewindow";
pub const HOVER_INTENT_MS: u64 = 350;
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

// `DockMetrics.For` size profiles at 100% scale, in `profile_index` order:
// ExtraSmall / Small / Compact / Medium / Large / ExtraLarge.
pub const PROFILE_SHELF_DIPS: [f32; 6] = [32.0, 40.0, 48.0, 58.0, 66.0, 76.0];
pub const PROFILE_CELL_DIPS: [f32; 6] = [26.0, 32.0, 38.0, 44.0, 50.0, 58.0];
pub const PROFILE_ICON_DIPS: [f32; 6] = [19.0, 23.0, 28.0, 34.0, 38.0, 44.0];
pub const PROFILE_RADIUS_DIPS: [f32; 6] = [11.0, 13.0, 16.0, 19.0, 22.0, 25.0];
/// Secondary light-strip shelf reservation per profile (`SecondaryDockWindow`).
pub const PROFILE_SECONDARY_SHELF_DIPS: [f32; 6] = [36.0, 44.0, 52.0, 60.0, 68.0, 78.0];
/// Full dock window height (headroom + shelf) per profile.
pub const PROFILE_HEADROOM_DIPS: [f32; 6] = [60.0, 68.0, 76.0, 84.0, 92.0, 102.0];
/// The standard dock (Compact at 100%). A thinner shelf is drawn as this one
/// scaled down: spacing, corners, indicators and widgets shrink together.
pub const SMALL_DOCK_SHELF_DIPS: f32 = 48.0;
/// Shelf height an icon cannot use on a regular dock: the inset above it plus
/// the indicator below, less half a DIP of tolerated overlap.
pub const ICON_RESERVED_SHELF_DIPS: f32 = 11.0;
/// Magnification never exceeds 2x (the presets stop at `HOVER_SCALE`).
pub const MAX_FISHEYE_SCALE: f32 = 2.0;
/// `DockMetrics.AutoHideDelayMs`: delayed hide after the pointer leaves the dock.
pub const AUTOHIDE_DELAY_MS: u64 = 400;
/// `DockScrollViewer`: one wheel notch advances two cells.
pub const SCROLL_STEP_CELLS: f32 = 2.0;
/// An overflow smaller than half a DIP is just scroll-settling noise.
pub const OVERFLOW_THRESHOLD_DIPS: f32 = 0.5;
/// Thumbnail card size (`Design/Tokens/Layout.xaml` PreviewWidth/PreviewHeight).
pub const PREVIEW_CARD_DIPS: (f32, f32) = (228.0, 154.0);
/// Enlarged card used for the Large profile / expanded preview strip.
pub const PREVIEW_CARD_LARGE_DIPS: (f32, f32) = (250.0, 180.0);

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
/// Inner horizontal padding on each end of the content strip.
pub const CONTENT_EDGE_PAD_DIPS: f32 = 14.0;

/// Resolved geometry for one dock size profile. All values are DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SizeProfile {
    pub shelf: f32,
    pub cell: f32,
    pub icon: f32,
    pub radius: f32,
    pub secondary_shelf: f32,
    pub headroom: f32,
    pub preview_card: (f32, f32),
}

/// Index of `size` in the `PROFILE_*_DIPS` tables, smallest first.
pub fn profile_index(size: DockSize) -> usize {
    match size {
        DockSize::ExtraSmall => 0,
        DockSize::Small => 1,
        DockSize::Compact | DockSize::Unknown => 2,
        DockSize::Medium => 3,
        DockSize::Large => 4,
        DockSize::ExtraLarge => 5,
    }
}

/// `1.0` for shelves of at least `SMALL_DOCK_SHELF_DIPS`, shrinking in
/// proportion below that.
pub fn small_dock_factor(shelf_dips: f32) -> f32 {
    (shelf_dips / SMALL_DOCK_SHELF_DIPS).clamp(0.4, 1.0)
}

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

/// The typed `DockSettings::magnification_expands_dock` field is the single
/// source of truth. A stale `extra["MagnificationExpandsDock"]` is only a
/// migration input for `normalize_legacy_json` and must never override an
/// explicit typed value (a persisted PascalCase key is deserialized straight
/// into the typed field, so no lookup in `extra` is needed here).
pub fn magnification_expands_dock(settings: &DockSettings) -> bool {
    settings.magnification_expands_dock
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

/// `DockMetrics.For(size, scale, padding)` — scaled profile. The icon padding is
/// *not* folded into `cell`: it is applied exactly once, through [`gap_for`].
/// That keeps the cell square and makes every section (shell/apps/widgets) grow
/// by the same amount when spacing changes.
pub fn size_profile(settings: &DockSettings) -> SizeProfile {
    size_profile_for_height(settings, None)
}

/// Resolves the dock size profile against an optional effective shelf height
/// override (for example `DockHeightMode::Fill`, `Pixels`, or `Percent`), so
/// app icons, cells, shell buttons, folder stacks, Recycle Bin, and widgets
/// stay proportional to the actual visible dock height.
pub fn size_profile_for_height(
    settings: &DockSettings,
    effective_height_dips: Option<f32>,
) -> SizeProfile {
    let i = profile_index(settings.size);
    let scale = if settings.dock_scale.is_finite() {
        settings
            .dock_scale
            .clamp(dock_metrics::MIN_DOCK_SCALE, dock_metrics::MAX_DOCK_SCALE) as f32
    } else {
        1.0
    };
    let icon_scale = if settings.dock_icon_scale.is_finite() {
        settings
            .dock_icon_scale
            .clamp(dock_metrics::MIN_ICON_SCALE, dock_metrics::MAX_ICON_SCALE) as f32
    } else {
        1.0
    };
    let shelf = PROFILE_SHELF_DIPS[i];
    let base_scaled_shelf = (shelf * scale).round().max(dock_metrics::MIN_SHELF);
    let (scaled_shelf, effective_scale) = match effective_height_dips {
        Some(h) if h.is_finite() && h > 0.0 => {
            let clamped = h.round().max(dock_metrics::MIN_SHELF);
            (clamped, clamped / shelf)
        }
        _ => (base_scaled_shelf, scale),
    };
    let cell_h = (PROFILE_CELL_DIPS[i] * effective_scale).round().clamp(
        dock_metrics::MIN_CELL,
        (scaled_shelf - 4.0).max(dock_metrics::MIN_CELL),
    );
    // The icon must fit its cell and leave the indicator room on the shelf.
    let shelf_room = scaled_shelf - ICON_RESERVED_SHELF_DIPS * small_dock_factor(scaled_shelf);
    let max_icon = (cell_h - 2.0)
        .min(shelf_room.floor())
        .max(dock_metrics::MIN_ICON);
    let radius = (PROFILE_RADIUS_DIPS[i] * effective_scale)
        .round()
        .clamp(6.0, 30.0);
    let secondary_shelf = (PROFILE_SECONDARY_SHELF_DIPS[i] * effective_scale).round();
    // `WindowHeight = Headroom + Shelf`. When magnification is allowed to expand
    // the dock itself, the extra headroom strip is no longer reserved.
    let headroom = if magnification_expands_dock(settings) {
        0.0
    } else {
        (PROFILE_HEADROOM_DIPS[i] - shelf + scaled_shelf)
            .round()
            .max(0.0)
    };
    SizeProfile {
        shelf: scaled_shelf,
        cell: cell_h,
        icon: (PROFILE_ICON_DIPS[i] * effective_scale * icon_scale)
            .round()
            .clamp(dock_metrics::MIN_ICON, max_icon),
        radius,
        secondary_shelf,
        headroom,
        preview_card: if matches!(settings.size, DockSize::Large | DockSize::ExtraLarge) {
            PREVIEW_CARD_LARGE_DIPS
        } else {
            PREVIEW_CARD_DIPS
        },
    }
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

/// Lowest gap between icon cells. A cell is wider than its icon, so cells may
/// overlap (a negative gap) while the icons themselves stay apart.
pub fn min_icon_gap(settings: &DockSettings) -> f32 {
    let profile = size_profile(settings);
    (profile.icon + MIN_ICON_SEPARATION_DIPS - profile.cell).min(0.0)
}

/// Single gap function: a baseline gap plus the user spacing, applied once.
///
/// Every section uses this helper (apps `9`, shell `4`, widgets/trail `6`), so a
/// spacing change grows all strides by exactly `padding` and never by `2*padding`.
pub fn gap_for(settings: &DockSettings, baseline: f32) -> f32 {
    let factor = small_dock_factor(size_profile(settings).shelf);
    let baseline = if factor < 1.0 {
        (baseline * factor).round()
    } else {
        baseline
    };
    baseline + icon_padding_dips(settings)
}

pub fn slot_gap(settings: &DockSettings) -> f32 {
    gap_for(settings, BASE_CELL_GAP_DIPS).max(min_icon_gap(settings))
}

pub fn shell_gap(settings: &DockSettings) -> f32 {
    gap_for(settings, SHELL_GAP_DIPS).max(min_icon_gap(settings))
}

pub fn widget_gap(settings: &DockSettings) -> f32 {
    // Widget cards fill their cells, so they cannot overlap like icon cells.
    gap_for(settings, WIDGET_GAP_DIPS).max(MIN_CARD_GAP_DIPS)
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
pub const SPRING_STIFFNESS: f32 = 280.0;
pub const SPRING_DAMPING: f32 = 30.0;
/// Crisp tracking spring while the pointer is over the apps strip.
pub const HOVER_SPRING_STIFFNESS: f32 = 500.0;
/// Softer decay once the pointer leaves (critically damped, no overshoot).
pub const RELEASE_SPRING_STIFFNESS: f32 = SPRING_STIFFNESS;
/// Sum of the raised-cosine weights across a full magnification arch.
pub const FULL_ARCH_WEIGHT_SUM: f32 = 2.8;

/// Feature flag living in `DockSettings.extra`. Vertical docking is the default;
/// a JSON `"enable_vertical_dock": false` forces every edge back to `Bottom`.
pub fn vertical_dock_enabled(settings: &DockSettings) -> bool {
    match settings.extra.get("enable_vertical_dock") {
        Some(serde_json::Value::Bool(v)) => *v,
        _ => true,
    }
}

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
}

pub fn axis_for_edge(edge: DockEdge) -> DockAxis {
    match edge {
        DockEdge::Bottom | DockEdge::Unknown => DockAxis::Horizontal,
        DockEdge::Left | DockEdge::Right => DockAxis::Vertical,
    }
}

pub fn is_vertical(edge: DockEdge) -> bool {
    axis_for_edge(edge) == DockAxis::Vertical
}

/// Scale origin: bottom-center on the bottom dock, icon-center on side docks.
pub fn icon_scale_origin(edge: DockEdge) -> (f32, f32) {
    if is_vertical(edge) {
        (0.5, 0.5)
    } else {
        (0.5, 1.0)
    }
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

/// Picks the effective edge: `enable_vertical_dock = false` degrades to `Bottom`.
pub fn effective_edge(settings: &DockSettings) -> DockEdge {
    if vertical_dock_enabled(settings) {
        settings.edge
    } else {
        DockEdge::Bottom
    }
}

/// Computes exact signed physical window coordinates for a monitor.
/// `along_dips` is the strip length (width on Bottom, height on Left/Right);
/// `cross_dips` is its thickness (height on Bottom, width on Left/Right).
pub fn window_rect_for_edge(
    edge: DockEdge,
    monitor: MonitorInfo,
    position: DockPosition,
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
        let x = match position {
            DockPosition::Left => monitor.left + margin_px,
            DockPosition::Center | DockPosition::Unknown => {
                monitor.left + (monitor.width() - w) / 2
            }
            DockPosition::Right => monitor.right - w - margin_px,
        };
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
pub fn is_at_edge_trigger(edge: DockEdge, monitor: MonitorInfo, x: i32, y: i32, dpi: f32) -> bool {
    let in_monitor =
        x >= monitor.left && x <= monitor.right && y >= monitor.top && y <= monitor.bottom;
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

/// Window classes that must never be treated as overlapping application windows.
pub fn is_shell_overlay_class(class_name: &str) -> bool {
    matches!(
        class_name.to_ascii_lowercase().as_str(),
        "progman"
            | "workerw"
            | "shell_traywnd"
            | "shell_secondarytraywnd"
            | "xamlexplorerhostislandwindow"
            | "multitaskingviewframe"
            | "taskswitcherwnd"
            // Windows 10/11 Start flyout and its light-dismiss surface. Without these,
            // smart auto-hide sees Start as an overlapping app window.
            | CORE_WINDOW_CLASS
            | "startmenusizingframe"
            | "shell_lightdismissoverlay"
    )
}

/// `is_shell_overlay_class` with host validation for `Windows.UI.Core.CoreWindow`.
/// Any UWP app can own a CoreWindow, so the class alone must not mark it as a
/// shell overlay: only the Start / ShellExperienceHost processes qualify.
/// WS-B's `win32_ex::is_shell_overlay` is the single Win32 call site; this pure
/// helper documents the policy and keeps it unit testable.
pub fn is_shell_overlay_class_for_host(class: &str, trusted_start_host: bool) -> bool {
    if class.trim().eq_ignore_ascii_case(CORE_WINDOW_CLASS) {
        return trusted_start_host;
    }
    is_shell_overlay_class(class)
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
}

/// One hook event handed to [`win_tap_decide`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WinTapEvent {
    pub vk_code: u32,
    pub is_win: bool,
    pub is_key_down: bool,
    pub injected: bool,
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
                return WinTapAction::SwallowDown;
            }
            *state = None;
            if buffered.combo_seen {
                return WinTapAction::PassUpAfterInject;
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
        });
        return WinTapAction::SwallowDown;
    }
    WinTapAction::Pass
}

/// Single decision table for the Win-key reveal and its grace window: a Win tap
/// reveals the dock whenever the option is on. Fullscreen apps suppress the dock
/// in *every* `AutoHideMode` — including the default `AutoHideMode::Disabled` —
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
    let scale = dpi.max(1.0);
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
    monitor: MonitorInfo,
    tolerance_px: i32,
) -> bool {
    let (x, y, w, h) = win;
    x <= monitor.left + tolerance_px
        && y <= monitor.top + tolerance_px
        && x + w >= monitor.right - tolerance_px
        && y + h >= monitor.bottom - tolerance_px
}

/// Whether the secondary monitor needs its own AppBar shelf (`SecondaryDockWindow.NeedsOwnShelf`).
pub fn needs_own_shelf(existing_shelf_px: i32, dpi: f32, shelf_dips: f32) -> bool {
    needed_shelf_px(shelf_dips, dpi) > existing_shelf_px
}

pub fn needed_shelf_px(shelf_dips: f32, dpi: f32) -> i32 {
    (shelf_dips * dpi.max(0.01)).round() as i32
}

/// Missing shelf pixels the secondary dock must reserve.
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
