//! Dock size-profile and edge-resolution geometry shared by the dock
//! layout engine and the Settings displays/theme previews.
//! Extracted from the dock layout module so the GPUI settings layer can
//! preview dock geometry without depending on dock internals.

use opentaskbar_core::settings::{DockEdge, DockSettings, DockSize, dock_metrics};
use opentaskbar_design::small_dock_factor;
use opentaskbar_design::tokens::resolve_motion_policy;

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

/// Shelf height an icon cannot use on a regular dock: the inset above it plus
/// the indicator below, less half a DIP of tolerated overlap.
pub const ICON_RESERVED_SHELF_DIPS: f32 = 11.0;

/// Thumbnail card size (`Design/Tokens/Layout.xaml` PreviewWidth/PreviewHeight).
pub const PREVIEW_CARD_DIPS: (f32, f32) = (228.0, 154.0);

/// Enlarged card used for the Large profile / expanded preview strip.
pub const PREVIEW_CARD_LARGE_DIPS: (f32, f32) = (250.0, 180.0);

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

/// The typed `DockSettings::magnification_expands_dock` field is the single
/// source of truth. A stale `extra["MagnificationExpandsDock"]` is only a
/// migration input for `normalize_legacy_json` and must never override an
/// explicit typed value (a persisted PascalCase key is deserialized straight
/// into the typed field, so no lookup in `extra` is needed here).
pub fn magnification_expands_dock(settings: &DockSettings) -> bool {
    settings.magnification_expands_dock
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

/// Feature flag living in `DockSettings.extra`. Vertical docking is the default;
/// a JSON `"enable_vertical_dock": false` forces every edge back to `Bottom`.
pub fn vertical_dock_enabled(settings: &DockSettings) -> bool {
    match settings.extra.get("enable_vertical_dock") {
        Some(serde_json::Value::Bool(v)) => *v,
        _ => true,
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

pub fn themed_full_width_active(settings: &DockSettings) -> bool {
    settings.dock_width_mode == opentaskbar_core::settings::DockWidthMode::Fill
        || settings.dock_shell_style == opentaskbar_core::settings::DockShellStyle::FullWidthBar
}

/// Effective animation gate that also honors the Windows `SPI_GETCLIENTAREAANIMATION`
/// accessibility preference for non-critical decorative motion (such as charging waves
/// and secondary transitions).
pub fn effective_decorative_motion_enabled(animations_enabled: bool, focus_mode: bool) -> bool {
    resolve_motion_policy(
        animations_enabled,
        focus_mode,
        opentaskbar_platform::win32_helpers::client_area_animations_enabled(),
    )
    .allows_motion()
}

/// Settings key of the user-adjustable end padding, in DIPs.
pub const CONTENT_EDGE_PAD_SETTING: &str = "DockContentEdgePad";
/// Largest end padding the setting accepts.
pub const CONTENT_EDGE_PAD_MAX_DIPS: i64 = 24;
/// Inner horizontal padding on each end of the content strip.
pub const CONTENT_EDGE_PAD_DIPS: f32 = 14.0;
