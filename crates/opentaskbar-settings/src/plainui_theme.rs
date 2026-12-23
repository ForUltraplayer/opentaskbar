//! Bridge from OpenTaskbar's live [`UiTheme`] to PlainUI's [`Theme`].
//!
//! Keeps PlainUI controls pixel-aligned with OpenTaskbar's 32 DIP control height,
//! 8 DIP radius, scaled typography, live border width, keyboard focus-visible
//! gating, and Light / Dark / OLED / Glass / High Contrast surfaces.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use gpui::Hsla;
use opentaskbar_design::fonts;
use opentaskbar_design::tokens::{MotionTokens, TypeRole, ease_in_out};
use plainui::components::ButtonStyleOverride;
use plainui::semantic::SemanticColors;
use plainui::theme::{self, Theme, ThemeMode};
use plainui::tokens::{Tokens, TypographyTokens};

use crate::components::{
    CONTROL_HEIGHT, CONTROL_RADIUS, DISABLED_OPACITY, RADIUS_LG, RADIUS_XL, UiTheme,
};

#[derive(Clone, Copy, PartialEq)]
struct ThemeSyncKey {
    /// The whole `UiTheme` participates in the cache key, so a new field can
    /// never be omitted from invalidation by accident.
    theme: UiTheme,
    /// Polarity is kept because it is also the fallback when the painted ink
    /// is invisible: it can change without any `UiTheme` field changing.
    is_dark: bool,
    /// Global UI font scale is not part of `UiTheme` but changes every token.
    font_size_bits: u32,
}

impl ThemeSyncKey {
    fn capture(t: &UiTheme, is_dark: bool) -> Self {
        Self {
            theme: *t,
            is_dark,
            font_size_bits: fonts::font_size().to_bits(),
        }
    }
}

thread_local! {
    static LAST_SYNCED_THEME: RefCell<Option<ThemeSyncKey>> = const { RefCell::new(None) };
    /// Running colour cross-fade, if any. Bounded: at most one blend.
    static THEME_BLEND: RefCell<Option<ThemeBlend>> = const { RefCell::new(None) };
    /// Theme currently pushed into PlainUI's global slot (for retargeting).
    static LAST_PRESENTED_THEME: RefCell<Option<Theme>> = const { RefCell::new(None) };
}

/// One ease-in-out colour cross-fade between two complete PlainUI themes.
struct ThemeBlend {
    from: Theme,
    to: Theme,
    /// Identity of the target theme; a blend keeps running only while it
    /// matches the requested theme.
    key: ThemeSyncKey,
    started: Instant,
}

/// Converts OpenTaskbar's packed `0xRRGGBBAA` color to GPUI [`Hsla`].
#[inline]
pub(crate) fn rgba_u32_to_hsla(hex: u32) -> Hsla {
    Hsla::from(gpui::rgba(hex))
}

#[inline]
fn with_alpha(color: Hsla, a: f32) -> Hsla {
    Hsla {
        a: a.clamp(0.0, 1.0),
        ..color
    }
}

fn build_semantic_colors(t: &UiTheme, is_dark: bool) -> SemanticColors {
    let black = Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: 1.0,
    };
    let focus_ring_rgba = if t.focus_visible {
        t.focus_indicator
    } else {
        0x0000_0000
    };
    let ink = rgba_u32_to_hsla(t.text_primary);
    let (overlay, hover, pressed, shadow) = if is_dark {
        (
            with_alpha(black, 0.60),
            Hsla { a: 0.08, ..ink },
            Hsla { a: 0.16, ..ink },
            Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.0,
                a: 0.50,
            },
        )
    } else {
        (
            with_alpha(black, 0.45),
            Hsla { a: 0.06, ..ink },
            Hsla { a: 0.12, ..ink },
            Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.0,
                a: 0.18,
            },
        )
    };

    SemanticColors {
        background: rgba_u32_to_hsla(t.canvas_bg),
        foreground: rgba_u32_to_hsla(t.text_primary),
        surface: rgba_u32_to_hsla(t.surface),
        surface_foreground: rgba_u32_to_hsla(t.text_primary),
        surface_elevated: rgba_u32_to_hsla(t.popover_bg),
        surface_elevated_foreground: rgba_u32_to_hsla(t.text_primary),
        surface_sunken: rgba_u32_to_hsla(t.sidebar_bg),
        primary: rgba_u32_to_hsla(t.accent),
        primary_foreground: rgba_u32_to_hsla(t.accent_fg),
        secondary: rgba_u32_to_hsla(t.surface_muted),
        secondary_foreground: rgba_u32_to_hsla(t.text_primary),
        // `Accent` is the decorative/interaction accent (avatar fallbacks,
        // chart series), not a hover overlay: it follows the theme accent and
        // its contrast-checked foreground.
        accent: rgba_u32_to_hsla(t.accent),
        accent_foreground: rgba_u32_to_hsla(t.accent_fg),
        muted: rgba_u32_to_hsla(t.surface_muted),
        muted_foreground: rgba_u32_to_hsla(t.text_secondary),
        border: rgba_u32_to_hsla(t.border),
        divider: rgba_u32_to_hsla(t.separator),
        input: rgba_u32_to_hsla(t.surface_muted),
        input_foreground: rgba_u32_to_hsla(t.text_primary),
        input_border: rgba_u32_to_hsla(t.border),
        focus_ring: rgba_u32_to_hsla(focus_ring_rgba),
        selection: rgba_u32_to_hsla(t.accent_soft),
        selection_foreground: rgba_u32_to_hsla(t.text_primary),
        overlay,
        destructive: rgba_u32_to_hsla(t.destructive),
        destructive_foreground: rgba_u32_to_hsla(t.destructive_fg),
        success: rgba_u32_to_hsla(t.success),
        success_foreground: rgba_u32_to_hsla(t.success_fg),
        warning: rgba_u32_to_hsla(t.warning),
        warning_foreground: rgba_u32_to_hsla(t.warning_solid_fg),
        info: rgba_u32_to_hsla(t.accent),
        info_foreground: rgba_u32_to_hsla(t.accent_fg),
        disabled: rgba_u32_to_hsla(t.surface_muted),
        disabled_foreground: rgba_u32_to_hsla(t.text_secondary),
        hover,
        pressed,
        link: rgba_u32_to_hsla(t.accent),
        shadow,
        custom: Arc::new(BTreeMap::new()),
    }
}

fn build_tokens(t: &UiTheme) -> Tokens {
    Tokens {
        control_md: CONTROL_HEIGHT,
        radius_sm: 6.0,
        radius_md: CONTROL_RADIUS,
        radius_lg: RADIUS_LG,
        radius_xl: RADIUS_XL,
        border_thin: t.border_width,
        opacity_disabled: DISABLED_OPACITY,
        // Map the whole OpenTaskbar type ramp, not just the three smallest
        // steps: PlainUI section and group headings read Md/Lg and must follow
        // the user's UI font size like the rest of Settings. Sizes
        // already aligned with an OpenTaskbar role use that role; the rest
        // scale their existing default so appearance is unchanged at 100%.
        typography: TypographyTokens {
            size_xs: fonts::scaled_role_size(TypeRole::Metadata),
            size_sm: fonts::scaled_role_size(TypeRole::Compact),
            size_base: fonts::scaled_role_size(TypeRole::Control),
            size_md: fonts::scaled_role_size(TypeRole::Subheading),
            size_lg: fonts::scaled_role_size(TypeRole::SectionTitle),
            size_xl: fonts::scaled_size(20.0),
            size_2xl: fonts::scaled_role_size(TypeRole::PageTitle),
            size_3xl: fonts::scaled_role_size(TypeRole::Display),
            ..TypographyTokens::default()
        },
        ..Tokens::default()
    }
}

/// Effective polarity of the colours that will actually be painted.
///
/// `UiTheme::for_settings_background` may return a dark OLED palette even when
/// the app theme flag says light, so the caller's flag can disagree with the
/// colours it passes. Text ink is always opaque and its lightness is the
/// authoritative signal; `fallback` is used only for invisible ink.
fn effective_is_dark(t: &UiTheme, fallback: bool) -> bool {
    let ink = rgba_u32_to_hsla(t.text_primary);
    if ink.a > 0.0 { ink.l > 0.5 } else { fallback }
}

/// Builds a complete PlainUI [`Theme`] from OpenTaskbar's live [`UiTheme`].
pub(crate) fn from_ui_theme(t: &UiTheme, is_dark: bool) -> Theme {
    let is_dark = effective_is_dark(t, is_dark);
    Theme {
        name: if is_dark {
            "OpenTaskBar Dark".to_owned()
        } else {
            "OpenTaskBar Light".to_owned()
        },
        mode: if is_dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        tokens: build_tokens(t),
        colors: build_semantic_colors(t, is_dark),
    }
}

fn sync_global_theme_if_changed(t: &UiTheme, is_dark: bool) -> bool {
    let key = ThemeSyncKey::capture(t, is_dark);
    let unchanged = LAST_SYNCED_THEME.with(|cell| *cell.borrow() == Some(key));
    if unchanged {
        return false;
    }
    // An immediate sync supersedes any in-flight fade.
    THEME_BLEND.with(|cell| *cell.borrow_mut() = None);
    set_presented(from_ui_theme(t, is_dark));
    remember_synced(key);
    true
}

/// Updates PlainUI's global theme slot whenever any color, border width, focus
/// visibility, polarity, or font scale has changed on the current thread.
pub(crate) fn sync_global_theme(t: &UiTheme, is_dark: bool) {
    let _ = sync_global_theme_if_changed(t, is_dark);
}

fn set_presented(theme: Theme) {
    theme::set_global_theme(theme.clone());
    LAST_PRESENTED_THEME.with(|cell| *cell.borrow_mut() = Some(theme));
}

fn remember_synced(key: ThemeSyncKey) {
    LAST_SYNCED_THEME.with(|cell| *cell.borrow_mut() = Some(key));
}

/// Animated variant of [`sync_global_theme`]: colour changes ease over
/// [`MotionTokens::THEME_MS`] when `animate` is set, retargeting from the value
/// currently on screen when another theme arrives mid-fade.
///
/// Returns `true` while another frame is needed, so the caller can request
/// one; once settled it returns `false` and nothing keeps scheduling frames.
pub(crate) fn sync_global_theme_animated(t: &UiTheme, is_dark: bool, animate: bool) -> bool {
    let now = Instant::now();
    let key = ThemeSyncKey::capture(t, is_dark);

    if let Some(blend) = THEME_BLEND.with(|cell| cell.borrow_mut().take()) {
        if blend.key == key {
            // Steady target while the fade runs: reuse the stored theme instead
            // of rebuilding the token maps on every frame.
            let progress = if animate {
                blend_progress(&blend, now)
            } else {
                1.0
            };
            set_presented(blend_theme(&blend.from, &blend.to, progress));
            if progress < 1.0 {
                THEME_BLEND.with(|cell| *cell.borrow_mut() = Some(blend));
                return true;
            }
            remember_synced(key);
            return false;
        }
        let target = from_ui_theme(t, is_dark);
        if !animate {
            // Motion was just disabled: land on the target immediately.
            set_presented(target);
            remember_synced(key);
            return false;
        }
        // A newer theme arrived mid-fade: retarget from what is on screen.
        let current = blend_theme(&blend.from, &blend.to, blend_progress(&blend, now));
        if current.colors == target.colors {
            // Only non-colour tokens (typography, spacing) changed.
            set_presented(target);
            remember_synced(key);
            return false;
        }
        set_presented(current.clone());
        THEME_BLEND.with(|cell| {
            *cell.borrow_mut() = Some(ThemeBlend {
                from: current,
                to: target,
                key,
                started: now,
            });
        });
        return true;
    }

    if LAST_SYNCED_THEME.with(|cell| *cell.borrow() == Some(key)) {
        return false;
    }
    let target = from_ui_theme(t, is_dark);
    let previous = LAST_PRESENTED_THEME.with(|cell| cell.borrow().clone());
    if animate && let Some(from) = previous {
        if from.colors == target.colors {
            // Non-colour change only: tokens can jump without a fade.
            set_presented(target);
            remember_synced(key);
            return false;
        }
        THEME_BLEND.with(|cell| {
            *cell.borrow_mut() = Some(ThemeBlend {
                from,
                to: target,
                key,
                started: now,
            });
        });
        return true;
    }
    set_presented(target);
    remember_synced(key);
    false
}

/// Eased progress of a blend in `0..=1`.
fn blend_progress(blend: &ThemeBlend, now: Instant) -> f32 {
    let elapsed = now.saturating_duration_since(blend.started).as_secs_f32();
    let raw = elapsed / (MotionTokens::THEME_MS as f32 / 1000.0);
    ease_in_out(f64::from(raw.clamp(0.0, 1.0))) as f32
}

/// Blends two complete themes: semantic colours interpolate; tokens and
/// identity are discrete and come from the target immediately.
fn blend_theme(from: &Theme, to: &Theme, t: f32) -> Theme {
    if t >= 1.0 {
        return to.clone();
    }
    Theme {
        name: to.name.clone(),
        mode: to.mode,
        tokens: to.tokens.clone(),
        colors: blend_semantic_colors(&from.colors, &to.colors, t),
    }
}

/// Hue interpolation on the shortest arc; keeps the opaque side's hue when
/// one endpoint is fully transparent so a fade never spins around the wheel.
fn lerp_hsla(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    let (from_h, to_h) = if from.a <= 0.0 {
        (to.h, to.h)
    } else if to.a <= 0.0 {
        (from.h, from.h)
    } else {
        (from.h, to.h)
    };
    let mut delta = to_h - from_h;
    if delta > 0.5 {
        delta -= 1.0;
    } else if delta < -0.5 {
        delta += 1.0;
    }
    Hsla {
        h: (from_h + delta * t).rem_euclid(1.0),
        s: from.s + (to.s - from.s) * t,
        l: from.l + (to.l - from.l) * t,
        a: from.a + (to.a - from.a) * t,
    }
}

macro_rules! blend_colors {
    ($from:expr, $to:expr, $t:expr, $($field:ident),+ $(,)?) => {
        SemanticColors {
            $($field: lerp_hsla($from.$field, $to.$field, $t),)+
            custom: $to.custom.clone(),
        }
    };
}

fn blend_semantic_colors(from: &SemanticColors, to: &SemanticColors, t: f32) -> SemanticColors {
    blend_colors!(
        from,
        to,
        t,
        background,
        foreground,
        surface,
        surface_foreground,
        surface_elevated,
        surface_elevated_foreground,
        surface_sunken,
        primary,
        primary_foreground,
        secondary,
        secondary_foreground,
        accent,
        accent_foreground,
        muted,
        muted_foreground,
        border,
        divider,
        input,
        input_foreground,
        input_border,
        focus_ring,
        selection,
        selection_foreground,
        overlay,
        destructive,
        destructive_foreground,
        success,
        success_foreground,
        warning,
        warning_foreground,
        info,
        info_foreground,
        disabled,
        disabled_foreground,
        hover,
        pressed,
        link,
        shadow,
    )
}

/// Restores OpenTaskbar's exact 1 px border and hover fill for secondary PlainUI
/// buttons across Solid, OLED, Glass, and High Contrast surfaces.
pub(crate) fn secondary_button_override(t: &UiTheme) -> ButtonStyleOverride {
    ButtonStyleOverride {
        border_color: Some(rgba_u32_to_hsla(t.border)),
        hover_background: Some(rgba_u32_to_hsla(t.surface_hover)),
        ..ButtonStyleOverride::default()
    }
}

/// Slider theme for settings rows.
///
/// PlainUI paints the trough with `SemanticColor::Muted`, which our palette
/// maps to the card surface, so the track disappears inside cards. Use the
/// border tone so the trough reads. The thumb is painted with
/// `SemanticColor::Surface`, which is a translucent *material* in Glass mode;
/// keep its hue but make the thumb opaque so the track cannot show through it
///.
pub(crate) fn slider_theme(t: &UiTheme) -> plainui::theme::Theme {
    let mut theme = plainui::theme::global_theme().unwrap_or_default();
    theme.colors.set(
        plainui::semantic::SemanticColor::Muted,
        rgba_u32_to_hsla(t.border),
    );
    let surface = rgba_u32_to_hsla(t.surface);
    theme.colors.set(
        plainui::semantic::SemanticColor::Surface,
        Hsla { a: 1.0, ..surface },
    );
    theme
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use opentaskbar_core::settings::SurfaceBackground;

    use super::*;

    static GLOBAL_THEME_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn light_dark_oled_glass_and_high_contrast_map_all_roles() {
        let light_ui = UiTheme::for_settings_background(false, SurfaceBackground::Solid, 1.0)
            .with_focus_visible(true);
        let light = from_ui_theme(&light_ui, false);
        assert_eq!(light.mode, ThemeMode::Light);
        assert_eq!(light.name, "OpenTaskBar Light");
        assert_eq!(
            light.colors.background,
            rgba_u32_to_hsla(light_ui.canvas_bg)
        );
        assert_eq!(
            light.colors.foreground,
            rgba_u32_to_hsla(light_ui.text_primary)
        );
        assert_eq!(light.colors.primary, rgba_u32_to_hsla(light_ui.accent));
        assert_eq!(
            light.colors.focus_ring,
            rgba_u32_to_hsla(light_ui.focus_indicator)
        );
        assert_eq!(light.tokens.control_md, CONTROL_HEIGHT);
        assert_eq!(light.tokens.radius_md, CONTROL_RADIUS);
        // Settings section cards render with `Radius::Lg`; lock the 10 DIP
        // corner the legacy section card used.
        assert_eq!(light.tokens.radius_lg, 10.0);
        assert_eq!(light.tokens.radius_lg, RADIUS_LG);
        assert_eq!(light.tokens.radius_xl, RADIUS_XL);
        assert_eq!(light.tokens.border_thin, light_ui.border_width);
        assert_eq!(light.tokens.opacity_disabled, DISABLED_OPACITY);
        assert_eq!(
            light.tokens.typography.size_xs,
            fonts::scaled_role_size(TypeRole::Metadata)
        );
        assert_eq!(
            light.tokens.typography.size_base,
            fonts::scaled_role_size(TypeRole::Control)
        );

        let dark_ui = UiTheme::for_settings_background(true, SurfaceBackground::Solid, 1.0)
            .with_focus_visible(false);
        let dark = from_ui_theme(&dark_ui, true);
        assert_eq!(dark.mode, ThemeMode::Dark);
        assert_eq!(dark.name, "OpenTaskBar Dark");
        assert_eq!(dark.colors.focus_ring.a, 0.0);
        assert_eq!(dark.colors.overlay.a, 0.60);
        assert_eq!(light.colors.overlay.a, 0.45);
        assert_eq!(dark.colors.success, rgba_u32_to_hsla(dark_ui.success));
        assert_eq!(
            dark.colors.success_foreground,
            rgba_u32_to_hsla(dark_ui.success_fg)
        );
        assert_ne!(dark_ui.success, dark_ui.accent);
        let ink = rgba_u32_to_hsla(dark_ui.text_primary);
        assert_eq!(dark.colors.hover.h, ink.h);
        assert_eq!(dark.colors.hover.s, ink.s);
        assert_eq!(dark.colors.hover.l, ink.l);
        assert_eq!(dark.colors.hover.a, 0.08);
        assert_eq!(dark.colors.pressed.a, 0.16);

        let oled_ui = UiTheme::for_settings_background(true, SurfaceBackground::TrueBlack, 1.0)
            .with_focus_visible(true);
        let oled = from_ui_theme(&oled_ui, true);
        assert_eq!(oled.colors.background, rgba_u32_to_hsla(0x0000_00ff));
        assert_eq!(oled.colors.surface, rgba_u32_to_hsla(0x0c0c_0eff));
        assert_eq!(oled.colors.secondary, rgba_u32_to_hsla(0x1414_18ff));

        let glass_ui = UiTheme::for_settings_background(true, SurfaceBackground::Glass, 0.65)
            .with_focus_visible(true);
        let glass = from_ui_theme(&glass_ui, true);
        assert_eq!(glass.colors.background.a, 0.0);
        assert_eq!(glass.colors.surface, rgba_u32_to_hsla(glass_ui.surface));
        assert_eq!(glass.colors.border, rgba_u32_to_hsla(glass_ui.border));

        let mut hc_ui = UiTheme::for_settings_background(true, SurfaceBackground::Solid, 1.0)
            .with_focus_visible(true);
        hc_ui.border_width = 2.0;
        hc_ui.border = 0xffff_ffff;
        hc_ui.focus_indicator = 0xffff_00ff;
        let hc = from_ui_theme(&hc_ui, true);
        assert_eq!(hc.tokens.border_thin, 2.0);
        assert_eq!(hc.colors.border, rgba_u32_to_hsla(0xffff_ffff));
        assert_eq!(hc.colors.focus_ring, rgba_u32_to_hsla(0xffff_00ff));

        hc_ui.apply_forced_colors(0xffff_ffff, 0x0000_00ff);
        let forced = from_ui_theme(&hc_ui, true);
        assert_eq!(forced.colors.warning, rgba_u32_to_hsla(0xffff_ffff));
        assert_eq!(
            forced.colors.warning_foreground,
            rgba_u32_to_hsla(0x0000_00ff)
        );
    }

    #[test]
    fn sync_global_theme_updates_global_slot_and_deduplicates() {
        let _guard = GLOBAL_THEME_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        LAST_SYNCED_THEME.with(|cell| {
            *cell.borrow_mut() = None;
        });

        let dark_hidden = UiTheme::for_settings_background(true, SurfaceBackground::Solid, 1.0)
            .with_focus_visible(false);
        assert!(sync_global_theme_if_changed(&dark_hidden, true));
        assert!(!sync_global_theme_if_changed(&dark_hidden, true));

        let first = theme::global_theme();
        assert!(first.is_some());
        if let Some(first) = first {
            assert_eq!(first.mode, ThemeMode::Dark);
            assert_eq!(first.colors.focus_ring.a, 0.0);
        }

        let dark_visible = dark_hidden.with_focus_visible(true);
        assert!(sync_global_theme_if_changed(&dark_visible, true));
        assert!(!sync_global_theme_if_changed(&dark_visible, true));

        let second = theme::global_theme();
        assert!(second.is_some());
        if let Some(second) = second {
            assert_eq!(
                second.colors.focus_ring,
                rgba_u32_to_hsla(dark_visible.focus_indicator)
            );
        }
    }

    #[test]
    fn secondary_button_override_preserves_border_and_glass_hover() {
        for (is_dark, background, opacity) in [
            (false, SurfaceBackground::Solid, 1.0),
            (true, SurfaceBackground::TrueBlack, 1.0),
            (true, SurfaceBackground::Glass, 0.65),
            (false, SurfaceBackground::Glass, 0.65),
        ] {
            let ui = UiTheme::for_settings_background(is_dark, background, opacity);
            let override_style = secondary_button_override(&ui);
            assert_eq!(
                override_style.border_color,
                Some(rgba_u32_to_hsla(ui.border))
            );
            assert_eq!(
                override_style.hover_background,
                Some(rgba_u32_to_hsla(ui.surface_hover))
            );
            assert!(override_style.background.is_none());
            assert!(override_style.foreground.is_none());
            assert!(override_style.active_background.is_none());
        }
    }
}
