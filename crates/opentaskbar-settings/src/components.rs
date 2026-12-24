//! Shared desktop controls for OpenTaskBar settings.
//!
//! Features:
//! - Semantic Light/Dark tokens
//! - Strict `min_w_0()` / `w_full()` / `shrink_0()` layout discipline (zero horizontal overflow)
//! - Native Windows 11 `Segoe Fluent Icons` glyphs
//! - Grouped inset `setting_section`, concise `setting_row`, `ios_switch`, `segmented_track`,
//!   `stepper`, `button`, `badge`, `sidebar_nav_item`, and `scrollbar_overlay`.
#![allow(clippy::assigning_clones, clippy::unreadable_literal)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Div, FocusHandle, KeyDownEvent, MouseButton, ScrollAnchor, SharedString, deferred,
    div, img, prelude::*, px, rgba,
};

use opentaskbar_core::i18n as loc;

use opentaskbar_design::tokens::ShadowLayer;
use opentaskbar_design::{self, fonts, gpui_rgba};

/// Translate shared logical shadow geometry into GPUI's surface representation.
pub(crate) fn shadow_layer(color: gpui::Hsla, layer: ShadowLayer) -> gpui::BoxShadow {
    gpui::BoxShadow {
        color,
        offset: gpui::point(px(0.0), px(layer.offset_y)),
        blur_radius: px(layer.blur),
        spread_radius: px(0.0),
        inset: false,
    }
}

/// Settings surface radii, independent of the user-configurable dock radii.
pub(crate) const RADIUS_LG: f32 = 10.0;
pub(crate) const RADIUS_XL: f32 = 14.0;
pub(crate) const POPOVER_RADIUS: f32 = RADIUS_LG;
pub(crate) const CARD_RADIUS: f32 = 12.0;
pub(crate) const DIALOG_RADIUS: f32 = RADIUS_XL;
pub(crate) const CONTROL_RADIUS: f32 = 8.0;
/// One vertical rhythm for settings inputs, dropdown triggers, standard buttons and
/// stepper rails. Controls stay optically aligned across a row instead of each tier
/// deriving a slightly different height from its own padding.
pub(crate) const CONTROL_HEIGHT: f32 = 32.0;
/// Standard text-input height. Inputs sit inside [`CONTROL_HEIGHT`] rows with 2 DIP
/// breathing room above and below, matching the dropdown/stepper baseline.
pub(crate) const INPUT_HEIGHT: f32 = 28.0;
/// Concentric inner radius for controls nested inside a `CONTROL_RADIUS` container
/// (segmented track items and stepper buttons).
pub(crate) const CONTROL_INNER_RADIUS: f32 = CONTROL_RADIUS - 3.0;
/// Corner radius for the small colour swatch inside a settings control.
pub(crate) const SWATCH_RADIUS: f32 = 4.0;
pub(crate) const ROW_INSET: f32 = 16.0;
/// Descriptions wrap at a readable measure instead of stretching across a wide row.
pub(crate) const SETTING_DESCRIPTION_MAX_WIDTH: f32 = 420.0;
/// Shared icon well beside settings rows and widget-card titles.
pub(crate) const SETTING_ICON_SLOT: f32 = 28.0;
pub(crate) const SETTING_ICON_GLYPH: f32 = 16.0;
/// Widget-card icons need a little more presence than inline row icons.
pub(crate) const WIDGET_ICON_SLOT: f32 = 26.0;
pub(crate) const WIDGET_ICON_GLYPH: f32 = 20.0;

/// Spacing scale for GPUI Settings. Values are the optical measurements the
/// current UI was authored with; components use the step that matches their role
/// (inside a control, between controls, between sections) instead of arbitrary literals.
pub(crate) mod spacing {
    pub const XS: f32 = 2.0;
    pub const SM: f32 = 4.0;
    pub const MD: f32 = 6.0;
    pub const LG: f32 = 8.0;
    pub const XL: f32 = 12.0;
    #[cfg(test)]
    pub const XXL: f32 = 16.0;
}

pub(crate) mod widget_card {
    pub const COLUMN_GAP: f32 = 14.0;
    pub const RADIUS: f32 = super::CARD_RADIUS;
    pub const STATUS_SIZE: f32 = opentaskbar_design::tokens::TypeRole::Metadata
        .spec()
        .size_dip;
}

/// Base font size for standard GPUI controls (buttons, dropdown triggers/options,
/// segmented items, slider readouts) authored for the 13 px reference scale.
const CONTROL_FONT_SIZE: f32 = opentaskbar_design::tokens::TypeRole::Control
    .spec()
    .size_dip;
/// Shared press-state opacity for non-primary buttons, card pills, and segmented items.
const BUTTON_ACTIVE_OPACITY: f32 = 0.84;
/// Shared width of right-column controls (dropdown triggers, steppers) so a card's
/// controls form one aligned vertical rail.
const CONTROL_RAIL_WIDTH: f32 = 164.0;
/// Fixed, right-aligned slider readout column wide enough for localized mode + value labels.
const STEPPER_BUTTON_W: f32 = 28.0;
const STEPPER_READOUT_MIN_W: f32 = 46.0;
// Stepper = 2 x STEPPER_BUTTON_W buttons + STEPPER_READOUT_MIN_W readout + gaps/padding/border;
// it must fit the rail.
const _: () =
    assert!(CONTROL_RAIL_WIDTH >= STEPPER_BUTTON_W * 2.0 + STEPPER_READOUT_MIN_W + 8.0 + 4.0 + 2.0);

/// Rows kept alive in a virtualized searchable dropdown at once. A 10 000-city
/// list costs ~10 row elements per keystroke instead of 10 000.
const SEARCH_VIEWPORT_ROWS: usize = 6;
const SEARCH_OVERSCAN_ROWS: usize = 2;
const SEARCH_ROW_H_PX: f32 = 30.0;
/// Every dropdown popover stays at most this tall so it always fits either above or
/// below its trigger inside the 740 px Settings window.
const POPOVER_MAX_H: f32 = 240.0;
const SEARCH_MENU_H: f32 = SEARCH_VIEWPORT_ROWS as f32 * SEARCH_ROW_H_PX + 36.0;
const _: () = assert!(SEARCH_MENU_H <= POPOVER_MAX_H);
/// While typing, re-filter every frame; once the query settles, reuse the cached
/// index list across repaints and arrow-key navigation.
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(120);

/// Unified neutral Zinc/Carbon palette for GPUI surfaces (shared with Dock & Flyout).
#[derive(Clone, Copy, PartialEq)]
pub struct UiTheme {
    pub canvas_bg: u32,
    pub sidebar_bg: u32,
    pub surface: u32,
    pub surface_muted: u32,
    pub surface_hover: u32,
    pub popover_bg: u32,
    pub border: u32,
    pub border_width: f32,
    pub separator: u32,
    /// Focus rings, selections, carets and slider fills. Follows the active
    /// theme's `StrokeFocus` token when a pack/editor theme is loaded.
    pub line_strong: u32,
    /// Keyboard focus indicator. Kept separate from `line_strong` so a theme
    /// or control border change cannot silently redefine accessibility affordances.
    pub focus_indicator: u32,
    /// Whether `FocusPolicy::FocusVisible` controls should render keyboard focus rings
    /// in the current frame for the owning window.
    pub focus_visible: bool,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_pressed: u32,
    pub accent_soft: u32,
    pub accent_fg: u32,
    pub switch_off: u32,
    pub switch_on: u32,
    pub switch_thumb: u32,
    pub destructive: u32,
    pub destructive_soft: u32,
    pub destructive_hover: u32,
    /// Readable foreground on a solid [`destructive`](Self::destructive) fill.
    pub destructive_fg: u32,
    /// Opaque hover fill for solid danger buttons (the soft variant uses
    /// [`destructive_hover`](Self::destructive_hover)).
    pub destructive_hover_solid: u32,
    pub warning: u32,
    pub warning_soft: u32,
    pub warning_hover: u32,
    /// Readable text on the soft warning surface.
    pub warning_fg: u32,
    /// Readable text on the solid warning surface used by PlainUI.
    pub warning_solid_fg: u32,
    pub success: u32,
    pub success_fg: u32,
    pub scrollbar_thumb: u32,
}

/// Dimming scrim for modal overlays, tinted by the active theme canvas.
pub(crate) fn modal_scrim(t: &UiTheme, alpha: u8) -> u32 {
    (t.canvas_bg & 0xffff_ff00) | u32::from(alpha)
}

/// Settings and Group Editor colors resolved at one point in a theme transition.
#[derive(Clone, Copy)]
pub(crate) struct SettingsColors {
    pub(crate) palette: opentaskbar_design::Palette,
    pub(crate) accent_text: Option<opentaskbar_design::tokens::Rgba>,
    border: opentaskbar_design::Rgb,
    focus: Option<opentaskbar_design::tokens::Rgba>,
    customized: bool,
}

impl SettingsColors {
    pub(crate) fn active(is_dark: bool) -> Self {
        use opentaskbar_design::theme;

        theme::read(|reader| {
            let visible =
                |keys: &[&str]| reader.custom(keys).as_ref().and_then(theme::visible_rgba);
            Self {
                palette: opentaskbar_design::active_palette_in(reader, is_dark),
                accent_text: opentaskbar_design::active_accent_text_in(reader),
                // Dock border tokens must not repaint Settings chrome.
                border: visible(&["StrokeSubtle"])
                    .map(|color| (color.r, color.g, color.b))
                    .unwrap_or(opentaskbar_design::palette(is_dark).border_rgb),
                // Resolve layers before aliases, including during transitions.
                focus: visible(&["StrokeFocus", "WidgetSelectedStroke"]),
                customized: reader.has_customization(),
            }
        })
    }
}

impl UiTheme {
    /// Opaque GPUI theme driven by the live (theme-pack / editor aware) palette.
    ///
    /// Accent foreground and interaction colors are derived from the live accent.
    pub fn new(is_dark: bool) -> Self {
        Self::from_colors(SettingsColors::active(is_dark), is_dark)
    }

    fn from_colors(colors: SettingsColors, is_dark: bool) -> Self {
        use opentaskbar_design::tokens::Rgba;
        let p = &colors.palette;
        let accent = Rgba::from_rgb(p.accent.0, p.accent.1, p.accent.2);
        let accent_fg = accent.best_foreground(colors.accent_text, 4.5);
        // Move hover/pressed away from the foreground luminance so contrast stays >= 4.5:1.
        let fg_is_light = accent_fg.luminance() > 0.5;
        let accent_hover = if fg_is_light {
            accent.darken(0.1)
        } else {
            accent.lighten(0.1)
        };
        let accent_pressed = if fg_is_light {
            accent.darken(0.2)
        } else {
            accent.lighten(0.2)
        };
        let destructive =
            opentaskbar_design::tokens::Rgba::from_rgb(p.danger.0, p.danger.1, p.danger.2);
        let destructive_fg = destructive.best_foreground(None, 4.5);
        let destructive_hover_solid = if destructive_fg.luminance() > 0.5 {
            destructive.darken(0.1)
        } else {
            destructive.lighten(0.1)
        };
        let warning =
            opentaskbar_design::tokens::Rgba::from_rgb(p.warning.0, p.warning.1, p.warning.2);
        // Soft warning buttons sit on the elevated control surface; pick the readable
        // foreground from the actual composite, not from the unblended accent.
        let warning_surface =
            opentaskbar_design::tokens::Rgba::from_rgb(p.elevated.0, p.elevated.1, p.elevated.2);
        let warning_fg = warning
            .with_alpha(0x22)
            .composite_over(warning_surface)
            .best_foreground(None, 4.5);
        let success = Rgba::from_rgb(p.success.0, p.success.1, p.success.2);
        let success_fg = success.best_foreground(None, 4.5);
        let surface = Rgba::from_rgb(p.surface.0, p.surface.1, p.surface.2);
        let elevated = Rgba::from_rgb(p.elevated.0, p.elevated.1, p.elevated.2);
        let focus_line = |candidate: Rgba| {
            let legible = candidate.contrast_ratio(surface) >= 3.0
                && candidate.contrast_ratio(elevated) >= 3.0;
            if legible {
                candidate.to_gpui()
            } else if is_dark {
                0xffff_ff73
            } else {
                0x7171_7aff
            }
        };
        let neutral_focus = if is_dark { 0xffff_ff73 } else { 0x7171_7aff };
        let focus = if colors.customized {
            colors.focus.map(focus_line).unwrap_or(neutral_focus)
        } else {
            neutral_focus
        };
        Self {
            canvas_bg: gpui_rgba(p.canvas, 0xff),
            sidebar_bg: gpui_rgba(p.sidebar, 0xff),
            surface: gpui_rgba(p.surface, 0xff),
            surface_muted: gpui_rgba(p.elevated, 0xff),
            surface_hover: gpui_rgba(p.hover, 0xff),
            popover_bg: gpui_rgba(p.surface, 0xff),
            border: gpui_rgba(colors.border, 0xff),
            border_width: 1.0,
            separator: gpui_rgba(p.sep_rgb, 0xff),
            line_strong: focus,
            // Track the same token as `line_strong` so focus stays consistent with
            // strong lines while remaining an independently named accessibility field.
            focus_indicator: focus,
            focus_visible: true,
            text_primary: gpui_rgba(p.text_primary, 0xff),
            text_secondary: gpui_rgba(p.text_secondary, 0xff),
            accent: gpui_rgba(p.accent, 0xff),
            accent_hover: accent_hover.to_gpui(),
            accent_pressed: accent_pressed.to_gpui(),
            accent_soft: gpui_rgba(p.accent, 0x22),
            accent_fg: accent_fg.to_gpui(),
            switch_off: gpui_rgba(p.switch_off, 0xff),
            switch_on: gpui_rgba(p.accent, 0xff),
            switch_thumb: gpui_rgba(p.text_primary, 0xff),
            destructive: gpui_rgba(p.danger, 0xff),
            destructive_soft: gpui_rgba(p.danger, 0x20),
            destructive_hover: gpui_rgba(p.danger, 0x38),
            destructive_fg: destructive_fg.to_gpui(),
            destructive_hover_solid: destructive_hover_solid.to_gpui(),
            warning: gpui_rgba(p.warning, 0xff),
            warning_soft: gpui_rgba(p.warning, 0x22),
            warning_hover: gpui_rgba(p.warning, 0x38),
            warning_fg: warning_fg.to_gpui(),
            warning_solid_fg: warning.best_foreground(None, 4.5).to_gpui(),
            success: gpui_rgba(p.success, 0xff),
            success_fg: success_fg.to_gpui(),
            scrollbar_thumb: gpui_rgba(p.text_primary, 0x38),
        }
    }

    /// Settings window theme: opaque in Solid mode, pure black in TrueBlack (OLED) mode,
    /// flat opaque in None mode, and in Glass mode lets the unified Clear Crystal
    /// `SpatialGlassHost` shine cleanly across the whole window.
    ///
    /// The Settings window is a real desktop window, not a desktop-attached surface: every
    /// non-Glass mode must paint an opaque canvas, otherwise GPUI's premultiplied swapchain
    /// composites alpha 0 through DWM and the dialog becomes see-through over whatever is
    /// behind it.
    pub fn for_settings_background(
        is_dark: bool,
        background: opentaskbar_core::settings::SurfaceBackground,
        opacity: f64,
    ) -> Self {
        let mut theme = Self::for_settings_background_inner(is_dark, background, opacity);
        // High Contrast is never disabled: while it is active, the OpenTaskbar-painted
        // chrome follows the Windows system pair. PlainUI keeps its own high-contrast
        // adaptation on top of the bridged theme.
        if let Some((foreground, background)) =
            opentaskbar_platform::win32_helpers::forced_window_colors()
        {
            theme.apply_forced_colors(gpui_rgba(foreground, 0xff), gpui_rgba(background, 0xff));
        }
        theme
    }

    /// Levels of the frosted Settings window that follows a clear dock. One blurred body
    /// carries the window; each level above it is a thin neutral veil. Only for a glass
    /// config with a frosted body, which excludes theme packs and high contrast.
    #[must_use]
    pub(crate) fn with_frosted_levels(mut self, is_dark: bool) -> Self {
        let t = &mut self;
        t.canvas_bg = 0x0000_0000;
        if is_dark {
            // Darker rail and title bar, lighter cards and controls.
            t.sidebar_bg = 0x0000_0038;
            t.surface = 0xffff_ff10;
            t.surface_muted = 0xffff_ff18;
            t.surface_hover = 0xffff_ff1e;
            t.popover_bg = 0x1e1e_20f7;
            t.border = 0xffff_ff33;
            t.separator = 0xffff_ff1f;
            t.text_primary = 0xffff_ffff;
            t.text_secondary = 0xe8ea_eeff;
            t.switch_off = 0xffff_ff40;
        } else {
            let p = opentaskbar_design::active_palette(false);
            t.sidebar_bg = gpui_rgba(p.sidebar, 0x99);
            t.surface = gpui_rgba(p.surface, 0xa8);
            // Controls sit on light cards, so their veil darkens instead.
            t.surface_muted = 0x0000_0010;
            t.surface_hover = 0x0000_001a;
            t.popover_bg = gpui_rgba(p.surface, 0xf7);
            t.text_secondary = gpui_rgba(
                opentaskbar_design::spatial_glass::FrostedBody::secondary_ink(false),
                0xff,
            );
        }
        self
    }

    /// Projects the Windows forced-colours text/background pair onto every
    /// semantic role. Only called while High Contrast is active.
    pub(crate) fn apply_forced_colors(&mut self, foreground: u32, background: u32) {
        self.canvas_bg = background;
        self.sidebar_bg = background;
        self.surface = background;
        self.surface_muted = background;
        // Hover surfaces retain the system background because their labels use
        // the system foreground; inverting only the fill would hide the label
        // (or collapse it to 1:1 contrast).
        self.surface_hover = background;
        self.popover_bg = background;
        self.border = foreground;
        self.separator = foreground;
        self.line_strong = foreground;
        self.focus_indicator = foreground;
        self.text_primary = foreground;
        self.text_secondary = foreground;
        self.accent = foreground;
        self.accent_hover = foreground;
        self.accent_pressed = foreground;
        self.accent_soft = background;
        self.accent_fg = background;
        self.switch_off = background;
        self.switch_on = foreground;
        self.switch_thumb = background;
        self.destructive = foreground;
        self.destructive_soft = background;
        self.destructive_hover = background;
        self.destructive_fg = background;
        self.destructive_hover_solid = foreground;
        self.warning = foreground;
        self.warning_soft = background;
        self.warning_hover = background;
        self.warning_fg = foreground;
        self.warning_solid_fg = background;
        self.success = foreground;
        self.success_fg = background;
        self.scrollbar_thumb = foreground;
    }

    fn for_settings_background_inner(
        is_dark: bool,
        background: opentaskbar_core::settings::SurfaceBackground,
        opacity: f64,
    ) -> Self {
        use opentaskbar_core::settings::SurfaceBackground;
        // The GPUI theme must follow the same effective-background decision as the
        // glass host: Glass at full opacity is Solid (opaque canvas), Glass at zero
        // opacity is None. Otherwise the host detaches while this theme keeps
        // painting a transparent canvas over the window background.
        let background = opentaskbar_design::theme::background_for_opacity(background, opacity);
        let palette_is_dark = matches!(background, SurfaceBackground::TrueBlack) || is_dark;
        let colors = SettingsColors::active(palette_is_dark);
        // General surface opacity: in Solid/TrueBlack the canvas (and its
        // sidebar) carry the opacity alpha like the dock pill does; text and
        // controls stay opaque. At opacity 1.0 nothing changes.
        let scale_alpha = |argb: u32| -> u32 {
            let alpha = (f64::from(argb & 0xff)
                * opentaskbar_design::theme::clamp_opacity(opacity))
            .round();
            (argb & !0xff) | (alpha as u32).min(0xff)
        };
        match background {
            // Every surface/text/accent token follows the live palette.
            SurfaceBackground::Solid => {
                let mut t = Self::from_colors(colors, is_dark);
                t.canvas_bg = scale_alpha(t.canvas_bg);
                t.sidebar_bg = scale_alpha(t.sidebar_bg);
                t
            }
            // OLED care: the canvas and sidebar stay black. An unthemed OLED
            // surface keeps its fixed neutral text/borders; a theme pack or editor
            // theme keeps its own surface/text tokens on top of the black canvas.
            SurfaceBackground::TrueBlack => {
                let mut t = Self::from_colors(colors, true);
                t.canvas_bg = scale_alpha(0x0000_00ff);
                t.sidebar_bg = scale_alpha(0x0000_00ff);
                if !colors.customized {
                    t.surface = 0x0c0c_0eff;
                    t.surface_muted = 0x1414_18ff;
                    t.surface_hover = 0x1e1e_24ff;
                    t.popover_bg = 0x0a0a_0cff;
                    t.border = 0xffff_ff18;
                    t.separator = 0xffff_ff14;
                    t.text_primary = 0xf4f4_f5ff;
                    t.text_secondary = 0xa1a1_aaff;
                    t.switch_off = 0x2a2a_32ff;
                }
                t
            }
            // `None` means "no blur / no glass", not "no surface": the dialog keeps a fully
            // opaque flat canvas so text stays crisp and readable over the apps behind it.
            SurfaceBackground::None => {
                let mut t = Self::from_colors(colors, is_dark);
                t.canvas_bg = gpui_rgba(colors.palette.canvas, 0xff);
                t.sidebar_bg = gpui_rgba(colors.palette.sidebar, 0xff);
                t
            }
            SurfaceBackground::Glass | SurfaceBackground::Unknown => {
                let mut t = Self::from_colors(colors, is_dark);
                if colors.customized {
                    // Themed glass: translucent palette tints over the transparent canvas
                    // so the tinted `SpatialGlassHost` keeps shining through.
                    let p = colors.palette;
                    let (sidebar_a, surface_a, muted_a, hover_a, popover_a, line_a) = if is_dark {
                        (0x40, 0x66, 0x80, 0xa0, 0xf2, 0xcc)
                    } else {
                        (0x50, 0x80, 0x90, 0xb0, 0xf5, 0xdd)
                    };
                    t.canvas_bg = 0x0000_0000;
                    t.sidebar_bg = gpui_rgba(p.sidebar, sidebar_a);
                    t.surface = gpui_rgba(p.surface, surface_a);
                    t.surface_muted = gpui_rgba(p.elevated, muted_a);
                    t.surface_hover = gpui_rgba(p.hover, hover_a);
                    t.popover_bg = gpui_rgba(p.surface, popover_a);
                    t.border = gpui_rgba(colors.border, line_a);
                    t.separator = gpui_rgba(p.sep_rgb, line_a);
                    t.text_primary = gpui_rgba(p.text_primary, 0xff);
                    t.text_secondary = gpui_rgba(p.text_secondary, 0xff);
                    t.switch_off = gpui_rgba(p.switch_off, muted_a);
                } else if is_dark {
                    t.canvas_bg = 0x0000_0000;
                    t.sidebar_bg = 0x0000_001e;
                    t.surface = 0xffff_ff0f;
                    t.surface_muted = 0xffff_ff18;
                    t.surface_hover = 0xffff_ff28;
                    t.popover_bg = 0x1216_20f2;
                    t.border = 0xffff_ff26;
                    t.separator = 0xffff_ff18;
                    t.text_primary = 0xffff_ffff;
                    t.text_secondary = 0xe2e8_f0dc;
                    t.switch_off = 0xffff_ff36;
                } else {
                    let p = colors.palette;
                    t.canvas_bg = 0x0000_0000;
                    t.sidebar_bg = gpui_rgba(p.sidebar, 0x66);
                    t.surface = gpui_rgba(p.surface, 0xa8);
                    t.surface_muted = gpui_rgba(p.elevated, 0x80);
                    t.surface_hover = gpui_rgba(p.hover, 0x99);
                    t.popover_bg = gpui_rgba(p.surface, 0xf7);
                    t.border = gpui_rgba(colors.border, 0xd8);
                    t.separator = gpui_rgba(p.sep_rgb, 0xb8);
                    t.text_primary = gpui_rgba(p.text_primary, 0xff);
                    t.text_secondary = gpui_rgba(p.text_secondary, 0xff);
                    t.switch_off = gpui_rgba(p.switch_off, 0xd8);
                }
                t
            }
        }
    }

    pub fn with_focus_visible(mut self, focus_visible: bool) -> Self {
        self.focus_visible = focus_visible;
        self
    }
}

/// Semantic button hierarchy shared by settings rows, dialogs and card actions.
///
/// Disabled is an explicit state, not a colour variant: use
/// [`button_with_state`](crate::components::button_with_state) with `enabled = false`
/// so hover, focus and click handling are removed as well as the dimmed styling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonVariant {
    /// The committing action in a group (Save, Apply, Approve).
    Primary,
    /// Neutral action (Cancel, Open, Reset, secondary save variants).
    Secondary,
    /// Irreversible/destructive action that warrants a solid danger fill.
    Danger,
    /// Lower-risk destructive action (Clear, Remove, Restore) with a soft danger fill.
    DangerSubtle,
    /// Cautionary action that changes OS or shell state (Restore taskbar).
    Warning,
}

/// The one opacity for disabled state: disabled buttons (which also drop hover, focus and
/// click handling) and dimmed dependent setting rows alike.
pub const DISABLED_OPACITY: f32 = 0.45;

/// Semantic button size tiers shared across standard, card, and compact action buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ButtonSize {
    Default,
    Card,
    Compact,
    Dialog,
}

/// Geometry and typography metrics for one [`ButtonSize`] tier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ButtonMetrics {
    pub px: f32,
    pub py: f32,
    pub radius: f32,
    pub font_size: f32,
    pub min_height_base: Option<f32>,
    pub min_height_inset: f32,
}

impl ButtonSize {
    pub(crate) const fn metrics(self) -> ButtonMetrics {
        match self {
            Self::Default => ButtonMetrics {
                px: 12.0,
                py: 7.0,
                radius: CONTROL_RADIUS,
                font_size: CONTROL_FONT_SIZE,
                min_height_base: None,
                min_height_inset: 0.0,
            },
            Self::Card => ButtonMetrics {
                px: 9.0,
                py: 4.0,
                radius: 7.0,
                font_size: 11.5,
                min_height_base: Some(28.0),
                min_height_inset: 4.0,
            },
            Self::Compact => ButtonMetrics {
                px: 7.0,
                py: 4.0,
                radius: 6.0,
                font_size: 10.5,
                min_height_base: Some(24.0),
                min_height_inset: 3.0,
            },
            Self::Dialog => ButtonMetrics {
                px: 12.0,
                py: 14.0,
                radius: 10.0,
                font_size: 12.0,
                min_height_base: Some(48.0),
                min_height_inset: 15.0,
            },
        }
    }
}

impl ButtonMetrics {
    pub(crate) fn min_height(self) -> Option<f32> {
        self.min_height_base
            .map(|base| fonts::control_min_height(base, self.font_size, self.min_height_inset))
    }
}

/// Callback invoked when a dropdown option is selected.
pub type DropdownSelectHandler = std::rc::Rc<dyn Fn(&mut gpui::Window, &mut gpui::App)>;

/// One selectable entry inside [`dropdown`] and [`searchable_dropdown`].
#[derive(Clone)]
pub struct DropdownOption {
    pub label: SharedString,
    pub flag_path: Option<SharedString>,
    pub glyph: Option<&'static str>,
    pub selected: bool,
    pub on_select: DropdownSelectHandler,
}

/// Height of the custom Settings titlebar a popover must never slide under.
const POPOVER_TOP_CLEARANCE: f32 = 36.0;
/// Minimum distance kept between a popover and every window edge.
const POPOVER_MARGIN: f32 = 8.0;
/// Gap between the trigger and the popover it opens.
const POPOVER_GAP: f32 = 4.0;

/// Bounded viewport placement for a right-aligned popover anchored to a trigger.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PopoverPlacement {
    pub x: f32,
    pub y: f32,
    pub max_w: f32,
    pub max_h: f32,
    pub flipped_up: bool,
}

/// Viewport-aware popover body: right-aligns its child to the trigger and opens it
/// downward, or flips it above the trigger when the window bottom would clip it.
///
/// Rendered inside `deferred(..)`, whose replayed `prepaint` runs under the trigger's
/// absolute element offset, so `bounds` is the live (already scrolled) window-space rect
/// of the trigger container. The child is re-offset in `prepaint`, so painting, hitboxes,
/// mouse and scroll-wheel handling all follow the flipped position.
struct ViewportPopover {
    child: AnyElement,
    trigger_h: f32,
    gap: f32,
    margin: f32,
    top_clearance: f32,
}

impl ViewportPopover {
    fn new(child: AnyElement, trigger_h: f32) -> Self {
        Self {
            child,
            trigger_h,
            gap: POPOVER_GAP,
            margin: POPOVER_MARGIN,
            top_clearance: POPOVER_TOP_CLEARANCE,
        }
    }
}

impl gpui::Element for ViewportPopover {
    type RequestLayoutState = gpui::LayoutId;
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let child_layout_id = self.child.request_layout(window, cx);
        // Absolutely positioned against the trigger wrapper's top-right corner and sized to
        // its content: `bounds.right()` is the trigger's right edge and the child keeps its
        // own fixed width. The wrapper itself paints nothing.
        let vp = window.viewport_size();
        let avail_w = (f32::from(vp.width) - self.margin * 2.0).max(1.0);
        let avail_h = (f32::from(vp.height) - self.top_clearance - self.margin * 2.0).max(1.0);
        let mut style = gpui::Style {
            position: gpui::Position::Absolute,
            ..Default::default()
        };
        let rtl = opentaskbar_ui::direction::direction().is_rtl();
        style.inset.top = px(0.0).into();
        if rtl {
            style.inset.left = px(0.0).into();
        } else {
            style.inset.right = px(0.0).into();
        }
        style.max_size.width = px(avail_w).into();
        style.max_size.height = px(avail_h).into();
        let layout_id = window.request_layout(style, [child_layout_id], cx);
        (layout_id, child_layout_id)
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        child_layout_id: &mut Self::RequestLayoutState,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        let child_bounds = window.layout_bounds(*child_layout_id);
        let vp = window.viewport_size();
        let rtl = opentaskbar_ui::direction::direction().is_rtl();
        let (ltr_x, y, _flipped_up) = compute_popover_placement(
            f32::from(bounds.origin.y),
            f32::from(bounds.right()),
            self.trigger_h,
            f32::from(child_bounds.size.width),
            f32::from(child_bounds.size.height),
            f32::from(vp.width),
            f32::from(vp.height),
            self.gap,
            self.margin,
            self.top_clearance,
        );
        let x = if rtl {
            let max_x = (f32::from(vp.width) - f32::from(child_bounds.size.width) - self.margin)
                .max(self.margin);
            f32::from(bounds.left()).min(max_x).max(self.margin)
        } else {
            ltr_x
        };
        let target = gpui::point(px(x.round()), px(y.round()));
        let child = &mut self.child;
        window.with_element_offset(target - child_bounds.origin, |window| {
            child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        self.child.paint(window, cx);
    }
}

/// Navigation policy shared by the popup menu (wrap) and searchable dropdowns (clamp).
/// Canonical definition lives in `opentaskbar-ui`'s host module.
pub use opentaskbar_ui::host::{StepMode, step_index};

/// State of a [`searchable_dropdown`]. Kept outside the component so the owning entity can
/// update it from GPUI key events and share it with the filter logic in tests.
#[derive(Clone, Debug, Default)]
pub struct SearchableDropdownState {
    pub query: String,
    /// Row index inside the *filtered* list, not the original option index.
    pub active: usize,
}

impl SearchableDropdownState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.query.clear();
        self.active = 0;
    }

    pub fn set_query(&mut self, query: String) {
        self.query = query;
        self.active = 0;
    }

    /// Clamps the highlighted row inside `len`, wrapping neither end.
    pub fn move_active(&mut self, delta: isize, len: usize) {
        self.active = step_index(self.active, len, delta, StepMode::Clamp);
    }

    pub fn filtered_indices(&self, options: &[DropdownOption]) -> Vec<usize> {
        filter_dropdown_options(options, &self.query)
    }
}

/// Key handler forwarded by [`searchable_dropdown`] for text edits and arrow navigation.
pub type SearchableDropdownKeyHandler =
    std::rc::Rc<dyn Fn(&KeyDownEvent, &mut gpui::Window, &mut gpui::App)>;

/// Reads the active row from the owner, so two arrow keys in one frame advance
/// two steps instead of both reusing the value captured at render time.
pub type SearchableDropdownActiveHandler = std::rc::Rc<dyn Fn(&mut gpui::App) -> usize>;

/// Callbacks supplied by the owning entity for a [`searchable_dropdown`].
pub struct SearchableDropdownHandlers {
    pub on_toggle: DropdownSelectHandler,
    /// All keys except Enter/Escape (which the component itself resolves against the
    /// filtered list) are forwarded here so the owner can update its text buffer.
    pub on_key_down: SearchableDropdownKeyHandler,
    pub on_close: DropdownSelectHandler,
    pub active: SearchableDropdownActiveHandler,
}

/// Coalesces repeated filter passes while the user types. This never serves a
/// stale result: a query change always recomputes; once the query is settled the
/// cached index list is reused across repaints / arrow navigation instead of
/// re-scanning thousands of options on every frame.
#[derive(Clone, Debug)]
pub struct SearchDebounce {
    interval: Duration,
    last_query: String,
    last_change: Option<Instant>,
}

impl Default for SearchDebounce {
    fn default() -> Self {
        Self::new(SEARCH_DEBOUNCE)
    }
}

impl SearchDebounce {
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            last_query: String::new(),
            last_change: None,
        }
    }

    /// Records a query observation. `true` means the query actually changed.
    pub fn observe(&mut self, query: &str, now: Instant) -> bool {
        if self.last_query == query {
            return false;
        }
        self.last_query = query.to_owned();
        self.last_change = Some(now);
        true
    }

    /// True once the most recent query has been stable for `interval`.
    #[must_use]
    pub fn settled(&self, now: Instant) -> bool {
        self.last_change
            .is_none_or(|at| now.saturating_duration_since(at) >= self.interval)
    }
}

/// UI-thread state for one virtualized picker. Keyed by element id so the city
/// and country pickers never share a scroll offset or debounce window.
#[derive(Default)]
struct VirtualList {
    debounce: SearchDebounce,
    cached: Vec<usize>,
    cached_query: String,
    cached_fingerprint: u64,
    scroll_top: usize,
    /// True after a wheel scroll so the render pass does not drag the viewport
    /// back to the active row. Keyboard navigation clears it again.
    user_scrolled: bool,
}

thread_local! {
    static SEARCH_LISTS: RefCell<HashMap<SharedString, VirtualList>> =
        RefCell::new(HashMap::new());
}

// Modularized facade: implementation lives in the sibling `mod` files below.
mod buttons;
mod cards;
mod dropdown;
mod focus;
mod layout;
mod search;
mod text;

pub use self::buttons::*;
pub use self::cards::*;
pub use self::dropdown::*;
pub use self::focus::*;
pub use self::layout::*;
pub use self::search::*;
pub use self::text::*;

#[cfg(test)]
mod tests;
