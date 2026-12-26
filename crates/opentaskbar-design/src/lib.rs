//! Single source of truth for OpenTaskBar's Slate Neutral + Aurora design tokens,
//! ported 1-to-1 from `Design/Palettes/Dark.xaml` and `Design/Palettes/Light.xaml`.
//!
//! Shared across DirectComposition (`dock/dcomp.rs`), Win32 flyouts/menus (`ui/flyout.rs`,
//! `ui/menu.rs`), and GPUI (`ui/components.rs`, `ui/settings.rs`) so every surface speaks
//! one cohesive visual language.
//!
//! Kept free of `gpui` by default (the `gpui` feature gates only the font/asset
//! registration glue in `fonts`) so the native dock compiles without the GPUI
//! dependency tree.
#![cfg(windows)]
// Legacy Win32/DirectComposition FFI glue carried over from `opentaskbar-app`;
// new code must satisfy the workspace lints.
#![allow(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::bool_to_int_with_if)]
// Two `syn` majors come from third-party build/proc-macro dependencies; the
// workspace dependency versions are outside this crate's control.
#![allow(clippy::multiple_crate_versions)]
// Tests exercise failure paths by design: `unwrap`/`expect`/`panic!` keep assertions
// terse, and `let _ = ...` is best-effort cleanup of temp files/directories.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

// Bundled resource paths, anchored to the crate manifest (same depth as
// `opentaskbar-app`, so `../../resources/` still resolves to the repo root):
//   crate::resource!("themes/nord") -> &'static str            (runtime paths)
//   include_bytes!(concat!(crate::resource!("fonts/Inter-Bold.ttf")))
#[cfg(windows)]
macro_rules! resource {
    ($path:literal) => {
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources/", $path)
    };
}
#[cfg(windows)]
pub(crate) use resource;

pub mod attached_island;
pub mod brand_paths;
pub mod brush;
pub mod d2d;
pub mod fonts;
pub mod glass_guard;
pub mod icons;
pub mod radius;
pub mod shell_style;
pub mod spatial_glass;
pub mod theme;
pub mod theme_packs;
pub mod tokens;
pub mod widget_pack;
pub mod windows_palette;

/// Windows 11 Acrylic transient-window backdrop (`DWMWA_SYSTEMBACKDROP_TYPE`).
pub const DWMSBT_TRANSIENTWINDOW: u32 = 3;

/// RGB color tuple `(r, g, b)`.
pub type Rgb = (u8, u8, u8);

/// Unified semantic color palette for both Dark and Light themes (neutral Zinc/Carbon + Aurora).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub canvas: Rgb,
    pub sidebar: Rgb,
    pub surface: Rgb,
    pub elevated: Rgb,
    pub hover: Rgb,
    pub border_rgb: Rgb,
    pub specular_top: Rgb,
    pub sep_rgb: Rgb,
    pub dock_pill: Rgb,
    pub text_primary: Rgb,
    pub text_secondary: Rgb,
    pub accent: Rgb,
    /// Aurora teal (`WidgetAccent` in reference): `#2DD4BF` dark / `#0D9488` light.
    pub widget_accent: Rgb,
    /// Soft sky blue (`WidgetBlue` in reference): `#A2C0FF` dark / `#1D66D7` light.
    pub widget_blue: Rgb,
    /// Selected pill fill blended on popup surface (`WidgetSelectedFill` in reference).
    pub selected_fill: Rgb,
    /// Selected pill border (`WidgetSelectedStroke` in reference).
    pub selected_stroke: Rgb,
    /// Selected pill text/icon (`WidgetSelectedForeground` in reference).
    pub selected_fg: Rgb,
    pub success: Rgb,
    pub warning: Rgb,
    pub danger: Rgb,
    pub danger_hover_bg: Rgb,
    pub danger_fg: Rgb,
    pub switch_off: Rgb,
}

/// One authored RGB for the selected foreground and the widget blue: the
/// reference design uses the same blue for both, so they cannot drift apart.
const DARK_WIDGET_BLUE: Rgb = (0xa2, 0xc0, 0xff);
const LIGHT_WIDGET_BLUE: Rgb = (0x16, 0x51, 0xae);

/// Unified neutral Carbon/Zinc + Aurora dark palette across Dock, Flyouts, Menus, and Settings.
pub const DARK: Palette = Palette {
    canvas: (0x11, 0x11, 0x14),          // Neutral Zinc canvas #111114
    sidebar: (0x0d, 0x0d, 0x10),         // Unified sidebar #0D0D10
    surface: (0x18, 0x18, 0x1c),         // Popup / Card surface #18181C
    elevated: (0x22, 0x22, 0x27),        // Elevated control / tile #222227
    hover: (0x2c, 0x2c, 0x33),           // Hover surface #2C2C33
    border_rgb: (0x2e, 0x2e, 0x36),      // Subtle neutral hairline #2E2E36
    specular_top: (0x46, 0x46, 0x52),    // Top specular edge highlight
    sep_rgb: (0x26, 0x26, 0x2e),         // Hairline divider #26262E
    dock_pill: (0x16, 0x16, 0x1a),       // Dock glass pill base #16161A
    text_primary: (0xf4, 0xf4, 0xf5),    // Zinc-100 #F4F4F5
    text_secondary: (0xa1, 0xa1, 0xaa),  // Zinc-400 #A1A1AA
    accent: (0x38, 0xbd, 0xf8),          // Aurora Sky #38BDF8
    widget_accent: (0x2d, 0xd4, 0xbf),   // Aurora Teal #2DD4BF
    widget_blue: DARK_WIDGET_BLUE,       // WidgetBlue #A2C0FF
    selected_fill: (0x23, 0x33, 0x4d),   // Selected pill fill
    selected_stroke: (0x52, 0x6f, 0x9e), // Selected pill border
    selected_fg: DARK_WIDGET_BLUE,       // Selected pill foreground
    success: (0x58, 0xd8, 0xb2),         // WidgetGreen #58D8B2
    warning: (0xfb, 0xbf, 0x24),         // WidgetWarning #FBBF24
    danger: (0xef, 0x44, 0x44),          // Danger #EF4444
    danger_hover_bg: (0x3a, 0x1f, 0x24), // Soft translucent red hover
    danger_fg: (0xf8, 0x71, 0x71),       // Danger text #F87171
    // Neutral Zinc slate reaching >= 3.0:1 against both DARK canvas and surface (WCAG 1.4.11).
    switch_off: (0x65, 0x66, 0x72),
};

/// Unified neutral Zinc + Aurora light palette across Dock, Flyouts, Menus, and Settings.
pub const LIGHT: Palette = Palette {
    canvas: (0xfa, 0xfa, 0xfa),       // Zinc-50 #FAFAFA
    sidebar: (0xf4, 0xf4, 0xf5),      // Zinc-100 #F4F4F5
    surface: (0xff, 0xff, 0xff),      // Pure white surface #FFFFFF
    elevated: (0xf4, 0xf4, 0xf5),     // Zinc-100 elevated control #F4F4F5
    hover: (0xe4, 0xe4, 0xe7),        // Zinc-200 neutral hover #E4E4E7
    border_rgb: (0xe4, 0xe4, 0xe7),   // Zinc-200 crisp hairline #E4E4E7
    specular_top: (0xff, 0xff, 0xff), // Top specular edge highlight
    sep_rgb: (0xe4, 0xe4, 0xe7),      // Zinc-200 divider #E4E4E7
    dock_pill: (0xfa, 0xfa, 0xfa),    // Dock glass pill base #FAFAFA
    text_primary: (0x18, 0x18, 0x1b), // Zinc-900 #18181B
    text_secondary: (0x45, 0x46, 0x50),
    accent: (0x03, 0x69, 0xa1), // Accent #0369A1
    widget_accent: (0x00, 0x65, 0x61),
    widget_blue: LIGHT_WIDGET_BLUE,
    selected_fill: (0xde, 0xea, 0xfc),   // Selected fill
    selected_stroke: (0x92, 0xb7, 0xf4), // Selected stroke
    selected_fg: LIGHT_WIDGET_BLUE,      // Selected fg
    success: (0x00, 0x67, 0x4b),
    warning: (0x8d, 0x48, 0x04),
    danger: (0xb1, 0x1c, 0x32),
    danger_hover_bg: (0xfb, 0xe6, 0xe8), // Soft danger hover
    danger_fg: (0xb1, 0x1c, 0x32),
    switch_off: (0x72, 0x75, 0x80),
};

pub const fn palette(is_dark: bool) -> Palette {
    if is_dark { DARK } else { LIGHT }
}

/// Parses `#RGB` / `#ARGB` / `#RRGGBB` / `#AARRGGBB` or a named colour into the
/// RGB tuple used by DComp/GDI surfaces. Alpha is intentionally discarded here.
pub fn parse_hex_rgb(value: &str) -> Option<Rgb> {
    let color = tokens::Rgba::from_hex(value)?;
    Some((color.r, color.g, color.b))
}

fn blend_over(fg: tokens::Rgba, bg: Rgb) -> Rgb {
    if fg.a == 255 {
        return (fg.r, fg.g, fg.b);
    }
    let a = f32::from(fg.a) / 255.0;
    let inv = 1.0 - a;
    let mix = |f: u8, b: u8| -> u8 {
        (f32::from(f) * a + f32::from(b) * inv)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    (mix(fg.r, bg.0), mix(fg.g, bg.1), mix(fg.b, bg.2))
}

/// Resolves the live palette for `is_dark`, overlaying the active Windows accent
/// and any loaded theme pack / manual editor token overrides from `ThemeManager`.
///
/// Surface fields follow the role ladder documented on
/// [`theme::SurfaceRole`]: an alias group resolves the highest layer first, so a
/// manual override of a later alias is not shadowed by a pack value of an
/// earlier one. `surface` is the general popup fallback; renderers with a
/// specific role should resolve it instead of assuming every surface is equal.
pub fn active_palette(is_dark: bool) -> Palette {
    theme::read(|reader| active_palette_in(reader, is_dark))
}

/// Projects a palette from the same snapshot as other roles resolved by `reader`.
pub fn active_palette_in(reader: &theme::ThemeReader<'_>, is_dark: bool) -> Palette {
    let mut p = palette(is_dark);

    let windows_visible = |key: &str| -> Option<tokens::Rgba> {
        reader.windows(key).as_ref().and_then(theme::visible_rgba)
    };
    if let Some(accent) = windows_visible("AccentBrush") {
        p.accent = (accent.r, accent.g, accent.b);
    }
    if let Some(widget_accent) = windows_visible("WidgetAccent") {
        p.widget_accent = (widget_accent.r, widget_accent.g, widget_accent.b);
    }

    // Do not apply custom overrides authored for the opposite polarity (for
    // example, white `TextPrimary` from a dark theme pack) onto a stock
    // opposite-polarity preview palette.
    if !reader.has_customization() || (reader.is_initialized() && !reader.matches_polarity(is_dark))
    {
        return p;
    }

    // Authored layers only: the stock base/Windows values must not shadow an
    // explicit role token, and layer precedence beats alias order.
    let custom = |keys: &[&str]| -> Option<tokens::Rgba> {
        reader
            .custom(keys)
            .and_then(|value| theme::token_rgba(&value))
    };
    // Ink, accent and border roles cannot render an explicit transparent
    // value, so alpha 0 is treated as unset there.
    let custom_visible = |keys: &[&str]| custom(keys).filter(|color| color.a > 0);
    let custom_rgb = |keys: &[&str]| custom_visible(keys).map(|color| (color.r, color.g, color.b));
    // Surface roles honour an explicit transparent brush: compositing it over
    // the backdrop yields the backdrop instead of a stock fallback colour.
    let custom_surface =
        |keys: &[&str], backdrop: Rgb| custom(keys).map(|color| blend_over(color, backdrop));

    if let Some(c) = custom_surface(&["SettingsBackground"], p.canvas) {
        p.canvas = c;
    }
    if let Some(c) = custom_surface(&["SettingsSidebarOverlay"], p.canvas) {
        p.sidebar = c;
    } else if custom_visible(&["SettingsBackground"]).is_some() {
        let darkened = tokens::Rgba::from_rgb(p.canvas.0, p.canvas.1, p.canvas.2).darken(0.14);
        p.sidebar = (darkened.r, darkened.g, darkened.b);
    }
    // General popup surface. Settings control and menu fills have their own
    // roles and must not bleed into every popup.
    if let Some(c) =
        custom(theme::SurfaceRole::Popup.surface_keys()).map(|color| blend_over(color, p.canvas))
    {
        p.surface = c;
    }
    if let Some(c) = custom_surface(&["SettingsControl"], p.surface) {
        p.elevated = c;
    }
    if let Some(c) = custom_surface(&["SettingsControlHover", "SurfaceHover"], p.surface) {
        p.hover = c;
    }
    if let Some(c) = custom_surface(&["DockMaterial"], p.canvas) {
        p.dock_pill = c;
    }
    // General border role. The dock's own `DockBorderMaterial` is resolved by
    // the dock role/material snapshot and must not repaint menu or settings
    // chrome through the shared palette.
    if let Some(c) = custom_rgb(&["StrokeSubtle", "WidgetCardStroke"]) {
        p.border_rgb = c;
    }
    if let Some(c) = custom_rgb(&["DockHighlight"]) {
        p.specular_top = c;
    }
    if let Some(c) = custom_rgb(&["MenuDivider", "StrokeSubtle"]) {
        p.sep_rgb = c;
    }
    if let Some(c) = custom_rgb(&["TextPrimary"]) {
        p.text_primary = c;
    }
    if let Some(c) = custom_rgb(&["TextSecondary"]) {
        p.text_secondary = c;
    }
    if let Some(c) = custom_rgb(&["AccentBrush"]) {
        p.accent = c;
    }
    // Simple accent is the shared source for decorative/interaction roles;
    // an explicitly authored advanced token still wins.
    if let Some(c) = custom_rgb(&["WidgetAccent", "AccentBrush"]) {
        p.widget_accent = c;
    }
    if let Some(c) = custom_rgb(&["WidgetBlue", "WidgetAccent", "AccentBrush"]) {
        p.widget_blue = c;
    }
    if let Some(c) = custom_surface(&["WidgetSelectedFill", "SurfaceSelected"], p.surface) {
        p.selected_fill = c;
    }
    if let Some(c) = custom_rgb(&["WidgetSelectedStroke", "StrokeFocus"]) {
        p.selected_stroke = c;
    }
    if let Some(c) = custom_rgb(&["WidgetSelectedForeground", "AccentBrush"]) {
        p.selected_fg = c;
    }
    if let Some(c) = custom_rgb(&["WidgetWarning"]) {
        p.warning = c;
    }
    if let Some(c) = custom_rgb(&["SurfaceDanger"]) {
        p.danger = c;
        // Keep the derived danger text/hover tones coherent with the overridden base.
        let danger = tokens::Rgba::from_rgb(c.0, c.1, c.2);
        p.danger_fg = if is_dark {
            let fg = danger.lighten(0.15);
            (fg.r, fg.g, fg.b)
        } else {
            c
        };
        p.danger_hover_bg = blend_over(danger.with_alpha(0x2e), p.surface);
    }
    p
}

/// Resolves the authored `AccentText` override from the active theme pack or Windows palette,
/// if present and non-transparent. Callers should validate its contrast via
/// [`tokens::Rgba::best_foreground`].
pub fn active_accent_text() -> Option<tokens::Rgba> {
    theme::read(active_accent_text_in)
}

/// Resolves the authored accent foreground within an existing theme read.
pub fn active_accent_text_in(reader: &theme::ThemeReader<'_>) -> Option<tokens::Rgba> {
    let resolve =
        |val: Option<tokens::TokenValue>| -> Option<tokens::Rgba> { theme::visible_rgba(&val?) };
    if reader.has_customization()
        && let Some(c) = resolve(reader.custom(&["AccentText"]))
    {
        return Some(c);
    }
    resolve(reader.windows("AccentText"))
}

/// Resolves the live palette for `is_dark` and applies an optional explicit border override.
pub fn active_palette_with_border(is_dark: bool, border: Option<Rgb>) -> Palette {
    let mut p = active_palette(is_dark);
    if let Some(rgb) = border {
        p.border_rgb = rgb;
    }
    p
}

/// Converts `(r, g, b)` to Win32 GDI `COLORREF` (`0x00BBGGRR`).
pub const fn gdi_rgb(c: Rgb) -> u32 {
    (c.0 as u32) | ((c.1 as u32) << 8) | ((c.2 as u32) << 16)
}

/// Converts `(r, g, b)` + alpha `a` to GPUI `rgba` (`0xRRGGBBAA`).
pub const fn gpui_rgba(c: Rgb, a: u8) -> u32 {
    ((c.0 as u32) << 24) | ((c.1 as u32) << 16) | ((c.2 as u32) << 8) | (a as u32)
}

/// `SystemStatsWidget.LoadBrushKey` threshold (`<75%` accent, `75-89%` amber, `>=90%` red).
pub fn meter_color(p: &Palette, ratio: f32) -> Rgb {
    if ratio >= 0.90 {
        p.danger
    } else if ratio >= 0.75 {
        p.warning
    } else {
        p.widget_accent
    }
}

/// Remaining capacity: low is critical (<=25% red, <=50% warning, otherwise success).
pub fn level_color(p: &Palette, ratio: f32) -> Rgb {
    if ratio <= 0.25 {
        p.danger
    } else if ratio <= 0.50 {
        p.warning
    } else {
        p.success
    }
}

/// Shelf thickness (DIP) at or above which chips render at their standard size.
pub const SMALL_DOCK_SHELF_DIPS: f32 = 48.0;

/// `1.0` for shelves of at least [`SMALL_DOCK_SHELF_DIPS`], shrinking in
/// proportion below that.
pub fn small_dock_factor(shelf_dips: f32) -> f32 {
    (shelf_dips / SMALL_DOCK_SHELF_DIPS).clamp(0.4, 1.0)
}

/// Uniform zoom applied to widget chips on docks thinner than the standard one:
/// chips are laid out at standard size, then drawn, spaced and hit-tested at
/// this scale.
pub fn widget_fit_scale(pill_h_dips: f32) -> f32 {
    small_dock_factor(pill_h_dips)
}

/// 5-level contribution/submission heatmap palette shared by Dock chips, Flyouts, and Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeatmapPalette {
    /// GitHub contribution greens (dark `#0e4429` -> `#39d353`, light `#9be9a8` -> `#216e39`).
    GitHubGreen,
    /// LeetCode warm amber/orange (dark `#5c3411` -> `#ffb830`, light equivalents).
    LeetCodeAmber,
}

impl HeatmapPalette {
    /// Returns `(rgb, alpha)` for intensity level `0..=4` under the active dark/light mode.
    #[must_use]
    pub const fn level_rgba(self, level: u8, is_dark: bool) -> (Rgb, f32) {
        match (self, is_dark, level) {
            (_, true, 0) => ((0x21, 0x26, 0x2d), 0.72),
            (_, false, 0) => ((0xeb, 0xed, 0xf0), 0.92),
            (Self::GitHubGreen, true, 1) => ((0x0e, 0x44, 0x29), 1.0),
            (Self::GitHubGreen, true, 2) => ((0x00, 0x6d, 0x32), 1.0),
            (Self::GitHubGreen, true, 3) => ((0x26, 0xa6, 0x41), 1.0),
            (Self::GitHubGreen, true, _) => ((0x39, 0xd3, 0x53), 1.0),
            (Self::GitHubGreen, false, 1) => ((0x9b, 0xe9, 0xa8), 1.0),
            (Self::GitHubGreen, false, 2) => ((0x40, 0xc4, 0x63), 1.0),
            (Self::GitHubGreen, false, 3) => ((0x30, 0xa1, 0x4e), 1.0),
            (Self::GitHubGreen, false, _) => ((0x21, 0x6e, 0x39), 1.0),
            (Self::LeetCodeAmber, true, 1) => ((0x5c, 0x34, 0x11), 1.0),
            (Self::LeetCodeAmber, true, 2) => ((0x94, 0x52, 0x18), 1.0),
            (Self::LeetCodeAmber, true, 3) => ((0xd9, 0x82, 0x1f), 1.0),
            (Self::LeetCodeAmber, true, _) => ((0xff, 0xb8, 0x30), 1.0),
            (Self::LeetCodeAmber, false, 1) => ((0xfe, 0xe2, 0xb3), 1.0),
            (Self::LeetCodeAmber, false, 2) => ((0xfd, 0xba, 0x4d), 1.0),
            (Self::LeetCodeAmber, false, 3) => ((0xe8, 0x88, 0x12), 1.0),
            (Self::LeetCodeAmber, false, _) => ((0xb4, 0x53, 0x09), 1.0),
        }
    }
}

/// Convert a provider's consumed quota into the remaining presentation ratio.
pub use opentaskbar_core::remaining_quota_ratio;

#[cfg(test)]
mod tests;
