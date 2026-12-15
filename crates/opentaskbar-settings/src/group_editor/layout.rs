//! Pure geometry and colours of the app-group editor dialog.
//!
//! Every measure is in DIPs and mirrors the owner's dialog prototype so the
//! view stays a thin painter: dialog width and grid columns follow the
//! prototype's responsive breakpoints, the grid height absorbs short work
//! areas, and the dock-icon preview reproduces the dock mosaic.

/// Widest dialog the prototype allows.
pub(crate) const DIALOG_MAX_WIDTH: f32 = 674.0;
/// Space kept between the dialog and the dock reserve / screen edge.
pub(crate) const DIALOG_EDGE_GAP: f32 = 24.0;
/// Horizontal dialog padding (`--pad`).
pub(crate) const PAD: f32 = 26.0;
/// Height of one app tile.
pub(crate) const TILE_HEIGHT: f32 = 98.0;
/// Gap between tiles, both ways.
pub(crate) const TILE_GAP: f32 = 6.0;
/// Vertical distance between two tile rows.
pub(crate) const ROW_PITCH: f32 = TILE_HEIGHT + TILE_GAP;
/// Tile icon edge.
pub(crate) const TILE_ICON: f32 = 40.0;
/// Grid height on a roomy work area.
pub(crate) const GRID_MAX_HEIGHT: f32 = 320.0;
/// Grid height floor on a short work area.
pub(crate) const GRID_MIN_HEIGHT: f32 = 128.0;
/// Grid vertical padding (top + bottom).
pub(crate) const GRID_PADDING_Y: f32 = 8.0;
/// Everything in the dialog except the grid: header, identity row, tools
/// row, grid margin and padding, and footer.
pub(crate) const DIALOG_CHROME_HEIGHT: f32 = 74.0 + 75.0 + 70.0 + 14.0 + GRID_PADDING_Y + 72.0;
/// Work areas shorter than this use the prototype's compact layout: a
/// stronger scrim and no dock reserve.
pub(crate) const SHORT_AREA_HEIGHT: f32 = 640.0;
/// Outer edge of the dock-icon preview tile.
pub(crate) const PREVIEW_TILE: f32 = 48.0;

/// Dialog width for a work area `area_width` wide.
pub(crate) fn dialog_width(area_width: f32) -> f32 {
    DIALOG_MAX_WIDTH.min(area_width * 0.96).max(0.0)
}

/// Grid columns for a dialog `width` wide (prototype breakpoints).
pub(crate) fn grid_columns(width: f32) -> usize {
    if width < 450.0 {
        3
    } else if width < 620.0 {
        4
    } else {
        5
    }
}

/// Whether the work area is short enough for the compact layout.
pub(crate) fn is_short_area(area_height: f32) -> bool {
    area_height < SHORT_AREA_HEIGHT
}

/// Room the dialog may use vertically: the work area minus the dock
/// reserve (dropped on short areas, like the prototype) and the edge gap.
pub(crate) fn dialog_max_height(area_height: f32, dock_reserve: f32) -> f32 {
    let reserve = if is_short_area(area_height) {
        0.0
    } else {
        dock_reserve.max(0.0)
    };
    (area_height - reserve - DIALOG_EDGE_GAP).max(0.0)
}

/// Grid viewport height: as tall as the prototype allows, shrinking on
/// short areas but never below a usable two-thirds row.
pub(crate) fn grid_height(dialog_max_height: f32) -> f32 {
    (dialog_max_height - DIALOG_CHROME_HEIGHT).clamp(GRID_MIN_HEIGHT, GRID_MAX_HEIGHT)
}

/// Whole rows one PageUp/PageDown moves for a grid `grid_height` tall.
pub(crate) fn rows_per_page(grid_height: f32) -> usize {
    (((grid_height - GRID_PADDING_Y) / ROW_PITCH).floor() as usize).max(1)
}

/// One icon of the dock-icon preview: `(x, y, edge)` in DIPs from the
/// preview's inner (padded) origin.
pub(crate) type MosaicSlot = (f32, f32, f32);

/// Icon placement of the dock mosaic for `count` selected apps, matching the
/// dock's group tile: one app is a centred 32 px icon, two apps sit
/// top-left / bottom-right at 24 px, three put two 18 px icons on top and
/// one centred below, four or more fill a 2x2 grid of 18 px icons.
pub(crate) fn mosaic_slots(count: usize) -> Vec<MosaicSlot> {
    match count {
        0 => Vec::new(),
        1 => vec![(3.0, 3.0, 32.0)],
        2 => vec![(0.0, 0.0, 24.0), (14.0, 14.0, 24.0)],
        3 => vec![(0.0, 0.0, 18.0), (20.0, 0.0, 18.0), (10.0, 20.0, 18.0)],
        _ => vec![
            (0.0, 0.0, 18.0),
            (20.0, 0.0, 18.0),
            (0.0, 20.0, 18.0),
            (20.0, 20.0, 18.0),
        ],
    }
}

/// Packed `0xRRGGBBAA` colours of the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Palette {
    pub text: u32,
    pub muted: u32,
    pub placeholder: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub line: u32,
    pub field: u32,
    pub surface: u32,
    pub footer: u32,
    pub hover: u32,
    pub dialog_border: u32,
    pub selected_bg: u32,
    pub selected_hover: u32,
    pub check_fg: u32,
    pub summary_pressed: u32,
    pub danger: u32,
    pub error: u32,
    pub disabled_bg: u32,
    pub disabled_fg: u32,
    pub tile_border: u32,
    pub tile_top: u32,
    pub tile_bottom: u32,
    pub tool_bg: u32,
    pub action_bg: u32,
    pub scrim: u32,
    pub scrim_short: u32,
    pub shadow_far: u32,
    pub shadow_near: u32,
    pub scrollbar: u32,
}

impl Palette {
    /// The prototype's dark palette, value for value.
    pub(crate) const DARK: Palette = Palette {
        text: 0xf5f6_faff,
        muted: 0xb5ba_c5ff,
        placeholder: 0xa2a7_b1ff,
        accent: 0x98c5_ffff,
        on_accent: 0x101c_2aff,
        line: 0xffff_ff1c,
        field: 0x1517_1bff,
        surface: 0x2022_26ff,
        footer: 0x191b_1fff,
        hover: 0xffff_ff10,
        dialog_border: 0xffff_ff26,
        selected_bg: 0x2b3c_52ff,
        selected_hover: 0x364d_68ff,
        check_fg: 0x1220_33ff,
        summary_pressed: 0x3246_5fff,
        danger: 0xffaa_a2ff,
        error: 0xffb9_aeff,
        disabled_bg: 0x393d_44ff,
        disabled_fg: 0xb4ba_c4ff,
        tile_border: 0xffff_ff38,
        tile_top: 0xffff_ff25,
        tile_bottom: 0xffff_ff10,
        tool_bg: 0xffff_ff08,
        action_bg: 0xffff_ff09,
        scrim: 0x1014_1b26,
        scrim_short: 0x1014_1bbf,
        shadow_far: 0x0000_0066,
        shadow_near: 0x0000_0033,
        scrollbar: 0x6266_6dff,
    };

    /// Light counterpart with the same structure; every text/surface pair
    /// keeps at least 4.5:1 contrast.
    pub(crate) const LIGHT: Palette = Palette {
        text: 0x1b1d_22ff,
        muted: 0x5560_6eff,
        placeholder: 0x6b72_80ff,
        accent: 0x0f5f_c8ff,
        on_accent: 0xffff_ffff,
        line: 0x0000_001f,
        field: 0xffff_ffff,
        surface: 0xf7f8_faff,
        footer: 0xeef0_f3ff,
        hover: 0x0000_000d,
        dialog_border: 0x0000_0026,
        selected_bg: 0xdce9_fbff,
        selected_hover: 0xcadf_f9ff,
        check_fg: 0xffff_ffff,
        summary_pressed: 0xd5e4_f7ff,
        danger: 0xb423_18ff,
        error: 0xb423_18ff,
        disabled_bg: 0xe1e3_e7ff,
        disabled_fg: 0x5d64_70ff,
        tile_border: 0x0000_0026,
        tile_top: 0xffff_ffff,
        tile_bottom: 0xeef0_f3ff,
        tool_bg: 0x0000_0005,
        action_bg: 0x0000_0005,
        scrim: 0x1014_1b26,
        scrim_short: 0x1014_1b99,
        shadow_far: 0x0000_0040,
        shadow_near: 0x0000_0026,
        scrollbar: 0x8a90_99ff,
    };

    /// Palette for the given polarity.
    pub(crate) fn for_dark(is_dark: bool) -> Palette {
        if is_dark { Self::DARK } else { Self::LIGHT }
    }
}
