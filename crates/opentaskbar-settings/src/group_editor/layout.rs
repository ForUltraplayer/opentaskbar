//! Pure geometry and colours of the app-group editor dialog.
//!
//! Every measure is in DIPs and mirrors the owner's dialog prototype so the
//! view stays a thin painter: dialog width and grid columns follow the
//! prototype's responsive breakpoints, the grid height absorbs short work
//! areas, and the dock-icon preview reproduces the dock mosaic.

use opentaskbar_design::tokens::TypeRole;

/// Widest dialog the prototype allows.
pub(crate) const DIALOG_MAX_WIDTH: f32 = 674.0;
/// Space kept between the dialog and the dock reserve / screen edge.
pub(crate) const DIALOG_EDGE_GAP: f32 = 24.0;
/// Horizontal dialog padding (`--pad`).
pub(crate) const PAD: f32 = 26.0;

/// Gap between tiles, both ways.
pub(crate) const TILE_GAP: f32 = 6.0;
/// Tile icon edge.
pub(crate) const TILE_ICON: f32 = 40.0;
/// Editor controls retain their established corner geometry.
pub(crate) const CONTROL_RADIUS: f32 = 10.0;
/// Tile outlines and their focus rings share this radius.
pub(crate) const TILE_RADIUS: f32 = 10.0;
pub(crate) const TILE_TOP: f32 = 12.0;
pub(crate) const TILE_BOTTOM: f32 = 5.0;
pub(crate) const TILE_CONTENT_GAP: f32 = 8.0;

/// Reserve two name lines and one group label at the selected text scale.
pub(crate) fn tile_height(text_scale: f32) -> f32 {
    let name_lines = TypeRole::Control.spec().line_dip * 2.0;
    let label_line = TypeRole::Caption.spec().line_dip;
    (TILE_TOP
        + TILE_ICON
        + TILE_CONTENT_GAP * 2.0
        + TILE_BOTTOM
        + (name_lines + label_line) * text_scale)
        .ceil()
}

/// Grow text inputs when their scaled line and padding exceed the base height.
pub(crate) fn input_height(base: f32, padding: f32, text_scale: f32) -> f32 {
    let line = (TypeRole::Body.spec().size_dip * text_scale * 1.35).ceil();
    base.max(line + padding * 2.0)
}

/// Extra space used by the header and input rows at larger text scales.
pub(crate) fn additional_chrome(text_scale: f32) -> f32 {
    let title = (TypeRole::SectionTitle.spec().line_dip * text_scale - 36.0).max(0.0);
    let label = (TypeRole::Body.spec().line_dip * text_scale - 20.0).max(0.0);
    title + label + input_height(48.0, 13.0, text_scale) - 48.0
        + input_height(42.0, 10.0, text_scale)
        - 42.0
}
/// Minimum useful width for an app name and its selection marker.
const MIN_TILE_WIDTH: f32 = 110.0;
/// Grid height on a roomy work area.
pub(crate) const GRID_MAX_HEIGHT: f32 = 320.0;
/// Grid height floor on a short work area.
pub(crate) const GRID_MIN_HEIGHT: f32 = 128.0;
/// Grid vertical padding (top + bottom).
pub(crate) const GRID_PADDING_Y: f32 = 8.0;
/// Everything in the dialog except the grid: header, identity row, tools
/// row, grid margin and padding, and footer.
pub(crate) const DIALOG_CHROME_HEIGHT: f32 = 74.0 + 75.0 + 70.0 + 14.0 + GRID_PADDING_Y + 72.0;
/// Work areas shorter than this use the compact layout and omit the dock reserve.
pub(crate) const SHORT_AREA_HEIGHT: f32 = 640.0;
/// Outer edge of the dock-icon preview tile.
pub(crate) const PREVIEW_TILE: f32 = 48.0;

/// Dialog width for a work area `area_width` wide.
pub(crate) fn dialog_width(area_width: f32) -> f32 {
    DIALOG_MAX_WIDTH.min(area_width * 0.96).max(0.0)
}

/// Grid columns that fit the minimum useful tile width inside the dialog.
pub(crate) fn grid_columns(width: f32, text_scale: f32) -> usize {
    if !width.is_finite() || !text_scale.is_finite() || text_scale <= 0.0 {
        return 1;
    }
    let min_tile_width = MIN_TILE_WIDTH * text_scale.max(1.0);
    (2..=5)
        .rev()
        .find(|&columns| {
            width >= PAD * 2.0 + min_tile_width * columns as f32 + TILE_GAP * (columns - 1) as f32
        })
        .unwrap_or(1)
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
pub(crate) fn rows_per_page(grid_height: f32, tile_height: f32) -> usize {
    (((grid_height - GRID_PADDING_Y) / (tile_height + TILE_GAP)).floor() as usize).max(1)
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
    pub danger: u32,
    pub error: u32,
    pub disabled_bg: u32,
    pub disabled_fg: u32,
    pub tile_border: u32,
    pub tile_top: u32,
    pub tile_bottom: u32,
    pub tool_bg: u32,
    pub action_bg: u32,
    pub shadow_far: u32,
    pub shadow_near: u32,
    pub scrollbar: u32,
}

impl Palette {
    /// Dialog colours derived from the live palette so theme packs, editor
    /// overrides and the Windows accent reach the editor like every other
    /// Settings surface.
    pub(crate) fn for_dark(is_dark: bool) -> Palette {
        use opentaskbar_design::tokens::Rgba;

        let colors = crate::components::SettingsColors::active(is_dark);
        let p = colors.palette;
        let packed = |c: opentaskbar_design::Rgb, a: u8| -> u32 {
            (u32::from(c.0) << 24) | (u32::from(c.1) << 16) | (u32::from(c.2) << 8) | u32::from(a)
        };
        let overlay = |alpha: u8| packed(p.text_primary, alpha);

        let accent = Rgba::from_rgb(p.accent.0, p.accent.1, p.accent.2);
        let on_accent = accent.best_foreground(colors.accent_text, 4.5);
        let selected = Rgba::from_rgb(p.selected_fill.0, p.selected_fill.1, p.selected_fill.2);
        let selected_hover = selected.mix(
            Rgba::from_rgb(p.text_primary.0, p.text_primary.1, p.text_primary.2),
            0.08,
        );
        let palette = Palette {
            text: packed(p.text_primary, 0xff),
            muted: packed(p.text_secondary, 0xff),
            placeholder: packed(p.text_secondary, 0xff),
            accent: packed(p.accent, 0xff),
            on_accent: on_accent.to_gpui(),
            line: packed(p.sep_rgb, 0xff),
            field: packed(p.surface, 0xff),
            surface: packed(p.elevated, 0xff),
            footer: packed(p.surface, 0xff),
            hover: packed(p.hover, 0xff),
            dialog_border: packed(p.border_rgb, 0xff),
            selected_bg: packed(p.selected_fill, 0xff),
            selected_hover: selected_hover.to_gpui(),
            check_fg: on_accent.to_gpui(),
            danger: packed(p.danger_fg, 0xff),
            error: packed(p.danger_fg, 0xff),
            disabled_bg: if is_dark {
                packed(p.elevated, 0xff)
            } else {
                packed(p.hover, 0xff)
            },
            disabled_fg: packed(p.text_secondary, 0xff),
            tile_border: overlay(if is_dark { 0x38 } else { 0x26 }),
            tile_top: overlay(if is_dark { 0x25 } else { 0x0d }),
            tile_bottom: overlay(if is_dark { 0x10 } else { 0x05 }),
            tool_bg: overlay(if is_dark { 0x08 } else { 0x05 }),
            action_bg: overlay(if is_dark { 0x09 } else { 0x05 }),
            shadow_far: 0x0000_0066,
            shadow_near: 0x0000_0033,
            scrollbar: packed(p.text_secondary, if is_dark { 0x99 } else { 0xbb }),
        };
        match opentaskbar_platform::win32_helpers::forced_window_colors() {
            Some((foreground, background)) => palette.with_forced_colors(foreground, background),
            None => palette,
        }
    }

    /// Keep the editor's text and selection indicators visible in Windows contrast themes.
    pub(crate) fn with_forced_colors(
        self,
        foreground: (u8, u8, u8),
        background: (u8, u8, u8),
    ) -> Self {
        let pack = |(r, g, b): (u8, u8, u8)| {
            (u32::from(r) << 24) | (u32::from(g) << 16) | (u32::from(b) << 8) | 0xff
        };
        let (ink, canvas) = (pack(foreground), pack(background));
        Self {
            text: ink,
            muted: ink,
            placeholder: ink,
            accent: ink,
            on_accent: canvas,
            line: ink,
            field: canvas,
            surface: canvas,
            footer: canvas,
            hover: canvas,
            dialog_border: ink,
            selected_bg: canvas,
            selected_hover: canvas,
            check_fg: canvas,
            danger: ink,
            error: ink,
            disabled_bg: canvas,
            disabled_fg: ink,
            tile_border: ink,
            tile_top: 0,
            tile_bottom: 0,
            tool_bg: canvas,
            action_bg: canvas,
            shadow_far: 0,
            shadow_near: 0,
            scrollbar: ink,
        }
    }
}
