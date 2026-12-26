#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
use crate::dock::dcomp::*;

const FROSTED_PILL_RIM_DIPS: f32 = 1.0;

type ChipColor = (u8, u8, u8, f32);

/// Effective outer decorative border for one chip paint pass.
///
/// The user's configured widget border width is authoritative: a width of zero
/// disables every outer rim fallback (frosted pill, solid hairline, theme
/// stroke, glass gradient, atmospheric accent). Fills, album artwork,
/// atmosphere washes, hover/press overlays and focus indicators are painted
/// independently of this policy.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ChipBorder {
    pub(crate) rgb: Option<Rgb>,
    pub(crate) width_dips: f32,
}

impl ChipBorder {
    pub(crate) fn resolve(rgb: Option<Rgb>, width_dips: f32) -> Self {
        Self {
            rgb,
            width_dips: if width_dips.is_finite() {
                width_dips.max(0.0)
            } else {
                0.0
            },
        }
    }

    pub(crate) fn enabled(self) -> bool {
        self.width_dips > 0.0
    }
}

/// Alpha of a themed material brush in the Solid/Frosted chip branches.
///
/// Those branches paint the material itself, so a partial authored alpha is an
/// overlay weight (built-in theme packs author `WidgetCard` as `0x18`-`0x42`
/// tints), not a surface opacity: multiplying it into the stock material alpha
/// would make every themed chip nearly invisible. Only an explicit transparent
/// brush (alpha 0) is honoured, matching the surface transparency policy.
/// Composing partial authored alpha with the optical material alpha is still an
/// open policy decision that needs visual verification.
fn material_alpha(stock: f32, authored: u8) -> f32 {
    if authored == 0 { 0.0 } else { stock }
}

fn frosted_pill_colors(is_dark: bool, interaction: WidgetInteraction) -> (ChipColor, ChipColor) {
    let hover = interaction != WidgetInteraction::Idle;
    if is_dark {
        (
            (14, 18, 26, if hover { 0.68 } else { 0.56 }),
            (255, 255, 255, if hover { 0.34 } else { 0.22 }),
        )
    } else {
        (
            (246, 248, 252, if hover { 0.84 } else { 0.74 }),
            (18, 24, 34, if hover { 0.26 } else { 0.16 }),
        )
    }
}

#[cfg(test)]
#[test]
fn bare_dock_uses_frosted_pills_and_invalidates_the_glass_surface_key() {
    use opentaskbar_core::settings::{DockSettings, DockShellStyle, GlassRimStyle};

    let mut settings = DockSettings::default();
    let chip = WidgetChipSpec::Audio {
        volume: 0,
        muted: true,
    };
    let mut key = String::new();
    let mut key_for = |shell_style| {
        settings.dock_shell_style = shell_style;
        let chrome = ChipChrome::for_dock(&settings);
        chip.write_dock_surface_key(
            &mut key,
            (90.0, 36.0),
            true,
            (None, 1.0),
            WidgetInteraction::Idle,
            chrome,
        );
        (chrome, key.clone())
    };
    let (bare, bare_key) = key_for(DockShellStyle::Bare);
    let (glass, glass_key) = key_for(DockShellStyle::SplitIslands);
    assert_eq!(bare, ChipChrome::FrostedPill);
    assert_eq!(glass, ChipChrome::Glass);
    assert_ne!(bare_key, glass_key);
    assert_eq!(key_for(DockShellStyle::Bare).1, bare_key);
    for shell in [DockShellStyle::FloatingPill, DockShellStyle::FullWidthBar] {
        settings.dock_shell_style = shell;
        settings.glass_rim_style = GlassRimStyle::Sheen;
        assert_eq!(ChipChrome::for_dock(&settings), ChipChrome::Card);
        settings.glass_rim_style = GlassRimStyle::GradientRim;
        assert_eq!(ChipChrome::for_dock(&settings), ChipChrome::Glass);
    }
    assert_eq!(FROSTED_PILL_RIM_DIPS, 1.0);
    assert_eq!(
        frosted_pill_colors(true, WidgetInteraction::Idle),
        ((14, 18, 26, 0.56), (255, 255, 255, 0.22))
    );
    assert_eq!(
        frosted_pill_colors(true, WidgetInteraction::Hovered(None)),
        ((14, 18, 26, 0.68), (255, 255, 255, 0.34))
    );
    assert_eq!(
        frosted_pill_colors(false, WidgetInteraction::Idle),
        ((246, 248, 252, 0.74), (18, 24, 34, 0.16))
    );
    assert_eq!(
        frosted_pill_colors(false, WidgetInteraction::Hovered(None)),
        ((246, 248, 252, 0.84), (18, 24, 34, 0.26))
    );
}

/// Fills a chip card with the colour and opacity the user chose for that widget. One
/// solid fill inside the rim: the backdrop itself stays the Dock's, so a tinted chip adds
/// no blur pass and no extra visual.
pub(crate) unsafe fn draw_chip_glass(
    dc: &ID2D1RenderTarget,
    card: &D2D1_ROUNDED_RECT,
    glass: ChipGlass,
    interaction: WidgetInteraction,
) -> Result<()> {
    let (r, g, b) = glass.rgb;
    // SAFETY: the caller supplies the live D2D context for the chip surface.
    unsafe {
        let fill =
            dc.CreateSolidColorBrush(&color_rgba(r, g, b, glass.alpha(interaction)), None)?;
        dc.FillRoundedRectangle(card, &fill);
    }
    Ok(())
}

/// Shared widget card material used by every dock widget so all cards read as one family:
/// a frosted-glass surface (vertical fill gradient) and, while the user's widget border is
/// enabled, a 1px rim that is brightest at the top edge. Hover and press raise fill and rim
/// opacity. No inner highlight line is drawn: it floated under the rim and read as a stray
/// notch on the card's top edge.
#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_chip_card(
    style: &ChipCardStyle,
    dc: &ID2D1RenderTarget,
    width_dips: f32,
    height_dips: f32,
    is_dark: bool,
    _active_tint: Option<Rgb>,
    interaction: WidgetInteraction,
    border_rgb: Option<Rgb>,
    border_width_dips: f32,
) -> Result<()> {
    let ink = if is_dark { 0xff } else { 0x00 };
    let border = ChipBorder::resolve(border_rgb, border_width_dips);
    let rounded = |radius: f32, inset: f32| D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: inset,
            top: inset,
            right: (width_dips - inset).max(inset),
            bottom: (height_dips - inset).max(inset),
        },
        radiusX: (radius - inset).max(0.0),
        radiusY: (radius - inset).max(0.0),
    };

    // An explicit Solid/TrueBlack widget surface wins over the Glass and
    // FrostedPill shell chrome: those branches must not silently ignore it
    // (white mode + Solid + full opacity still rendered a nearly invisible
    // 6% white wash while the Quick Settings flyout, drawn through the
    // surface materials, was correctly opaque). The Solid branch below
    // handles it. `Bare` (Dynamic Island) is exempt on purpose, island
    // widgets keep their own per-widget designs and backgrounds.
    let solid_surface = matches!(
        style.surface.background,
        opentaskbar_core::settings::SurfaceBackground::Solid
            | opentaskbar_core::settings::SurfaceBackground::TrueBlack
    );

    // Dynamic Island: frameless chip, only a soft rounded hover/press pill.
    // Island widgets keep their own per-widget designs/backgrounds, so the
    // dock widget surface (Solid included) never draws a card here.
    if style.chrome == ChipChrome::Bare {
        let alpha = match interaction {
            WidgetInteraction::Idle => return Ok(()),
            WidgetInteraction::Hovered(_) => 0.08,
            WidgetInteraction::Pressed(_) => 0.13,
        };
        let radius = 12.0_f32.min(height_dips * 0.5);
        unsafe {
            let brush = dc.CreateSolidColorBrush(&color_rgba(ink, ink, ink, alpha), None)?;
            dc.FillRoundedRectangle(&rounded(radius, 0.0), &brush);
        }
        return Ok(());
    }

    if style.chrome == ChipChrome::FrostedPill && !solid_surface {
        let ((r, g, b, a), (rr, rg, rb, ra)) = frosted_pill_colors(is_dark, interaction);
        // A theme's widget card brush replaces the fixed light/dark frosted
        // colours; the rim keeps its stock optical alpha because it is
        // decoration, not a surface.
        let themed_fill = style.themed.and_then(|theme| theme.fill);
        let (r, g, b) = themed_fill.map_or((r, g, b), |color| (color.r, color.g, color.b));
        let a = themed_fill.map_or(a, |color| material_alpha(a, color.a));
        let (rr, rg, rb) = style
            .themed
            .and_then(|theme| theme.stroke)
            .map_or((rr, rg, rb), |color| (color.r, color.g, color.b));
        let radius = width_dips.min(height_dips) * 0.5;
        // SAFETY: the caller supplies the live D2D context for the chip surface.
        unsafe {
            let fill = dc.CreateSolidColorBrush(&color_rgba(r, g, b, a), None)?;
            dc.FillRoundedRectangle(&rounded(radius, 0.0), &fill);
            if border.enabled() {
                let rim = dc.CreateSolidColorBrush(&color_rgba(rr, rg, rb, ra), None)?;
                dc.DrawRoundedRectangle(
                    &rounded(radius, FROSTED_PILL_RIM_DIPS * 0.5),
                    &rim,
                    FROSTED_PILL_RIM_DIPS,
                    None,
                );
            }
        }
        return Ok(());
    }

    if style.chrome == ChipChrome::Glass && !solid_surface {
        let pressed = matches!(interaction, WidgetInteraction::Pressed(_));
        let (fill_rgb, fill_alpha, default_rim, rim_alpha) = if is_dark {
            (
                (255, 255, 255),
                if pressed { 0.10 } else { 0.06 },
                (255, 255, 255),
                0.11,
            )
        } else {
            (
                (18, 24, 34),
                if pressed { 0.09 } else { 0.05 },
                (18, 24, 34),
                0.14,
            )
        };
        let (r, g, b) = border.rgb.unwrap_or(default_rim);
        let radius = if style.orientation == ChipCardOrientation::Vertical {
            style.radius(height_dips)
        } else {
            GLASS_CHIP_RADIUS_DIPS.min(height_dips * 0.5)
        };
        // SAFETY: the caller supplies the live D2D context for the chip surface.
        unsafe {
            let fill = dc.CreateSolidColorBrush(
                &color_rgba(fill_rgb.0, fill_rgb.1, fill_rgb.2, fill_alpha),
                None,
            )?;
            dc.FillRoundedRectangle(&rounded(radius, 0.0), &fill);
            let rim_width = border.width_dips.min(1.0);
            if border.enabled() {
                let rim = dc.CreateSolidColorBrush(&color_rgba(r, g, b, rim_alpha), None)?;
                dc.DrawRoundedRectangle(&rounded(radius, rim_width * 0.5), &rim, rim_width, None);
            }
        }
        return Ok(());
    }

    if style.surface.background == opentaskbar_core::settings::SurfaceBackground::None
        && matches!(interaction, WidgetInteraction::Idle)
        && border_rgb.is_none()
    {
        return Ok(());
    }

    if matches!(
        style.surface.background,
        opentaskbar_core::settings::SurfaceBackground::Solid
            | opentaskbar_core::settings::SurfaceBackground::TrueBlack
    ) {
        let true_black =
            style.surface.background == opentaskbar_core::settings::SurfaceBackground::TrueBlack;
        let alpha = if true_black {
            1.0
        } else {
            style.surface.opacity as f32
        };
        let (r, g, b, fill_alpha) = if true_black {
            (0, 0, 0, 1.0)
        } else if let Some(fill) = style.themed.and_then(|theme| theme.fill) {
            // Solid shells honour the widget card brush instead of a fixed
            // light/dark neutral; see `material_alpha` for the alpha policy.
            (fill.r, fill.g, fill.b, material_alpha(alpha, fill.a))
        } else if is_dark {
            (24, 24, 27, alpha)
        } else {
            (255, 255, 255, alpha)
        };
        unsafe {
            let brush = dc.CreateSolidColorBrush(&color_rgba(r, g, b, fill_alpha), None)?;
            let radius = style.radius(height_dips);
            dc.FillRoundedRectangle(&rounded(radius, 0.0), &brush);
            if border.enabled() {
                let border_rgb = if style.orientation == ChipCardOrientation::Vertical {
                    Some(
                        border
                            .rgb
                            .unwrap_or(design::active_palette(is_dark).border_rgb),
                    )
                } else {
                    border.rgb
                };
                if let Some(rgb) = border_rgb {
                    let border_alpha = if style.orientation == ChipCardOrientation::Vertical {
                        1.0
                    } else {
                        0.85
                    };
                    let border_brush = dc.CreateSolidColorBrush(
                        &color_rgba(rgb.0, rgb.1, rgb.2, border_alpha),
                        None,
                    )?;
                    dc.DrawRoundedRectangle(
                        &rounded(radius, border.width_dips * 0.5),
                        &border_brush,
                        border.width_dips,
                        None,
                    );
                } else {
                    // No user border color: keep the stock hairline rim so the card
                    // edge still reads. A Solid white card on the near-white
                    // light pill (#FAFAFA) otherwise vanishes entirely, while
                    // chips that paint their own segments (Quick Settings)
                    // stay visible.
                    let rim_rgb = design::active_palette(is_dark).border_rgb;
                    let rim_alpha = if is_dark { 0.35 } else { 0.55 } * alpha;
                    let rim = dc.CreateSolidColorBrush(
                        &color_rgba(rim_rgb.0, rim_rgb.1, rim_rgb.2, rim_alpha),
                        None,
                    )?;
                    dc.DrawRoundedRectangle(&rounded(radius, 0.5), &rim, 1.0, None);
                }
            }
        }
        return Ok(());
    }

    // Theme pack / editor overrides: tint the card from `ThemeManager` tokens.
    if let Some(theme) = style.themed {
        let radius = style.radius(height_dips);
        let palette = design::active_palette_with_border(is_dark, border_rgb);
        let solid = |color: design::tokens::Rgba, alpha_scale: f32| {
            color_rgba(
                color.r,
                color.g,
                color.b,
                (f32::from(color.a) / 255.0 * alpha_scale).clamp(0.0, 1.0),
            )
        };
        unsafe {
            if let Some(fill) = theme.fill {
                let brush =
                    dc.CreateSolidColorBrush(&solid(fill, style.surface.opacity as f32), None)?;
                dc.FillRoundedRectangle(&rounded(radius, 0.0), &brush);
            } else if style.orientation == ChipCardOrientation::Vertical {
                let brush = dc.CreateSolidColorBrush(
                    &color_rgba(
                        palette.surface.0,
                        palette.surface.1,
                        palette.surface.2,
                        style.surface.opacity as f32,
                    ),
                    None,
                )?;
                dc.FillRoundedRectangle(&rounded(radius, 0.0), &brush);
            } else {
                let base_alpha = if is_dark { 0.08 } else { 0.06 };
                let brush = dc.CreateSolidColorBrush(
                    &color_rgba(ink, ink, ink, base_alpha * style.surface.opacity as f32),
                    None,
                )?;
                dc.FillRoundedRectangle(&rounded(radius, 0.0), &brush);
            }
            let overlay = match interaction {
                WidgetInteraction::Idle => None,
                WidgetInteraction::Hovered(_) => Some(theme.hover.map_or_else(
                    || color_rgba(ink, ink, ink, if is_dark { 0.10 } else { 0.07 }),
                    |c| solid(c, 1.0),
                )),
                WidgetInteraction::Pressed(_) => Some(match theme.pressed {
                    Some(c) => solid(c, 1.0),
                    None => theme.hover.map_or_else(
                        || color_rgba(ink, ink, ink, if is_dark { 0.16 } else { 0.12 }),
                        |c| solid(design::theme::pressed_from_hover(c), 1.0),
                    ),
                }),
            };
            if let Some(color) = overlay {
                let brush = dc.CreateSolidColorBrush(&color, None)?;
                dc.FillRoundedRectangle(&rounded(radius, 0.0), &brush);
            }
            let stroke = match (border.rgb, theme.stroke) {
                (Some(rgb), _) if border.enabled() => {
                    let alpha = if style.orientation == ChipCardOrientation::Vertical {
                        1.0
                    } else {
                        0.85
                    };
                    Some((color_rgba(rgb.0, rgb.1, rgb.2, alpha), border.width_dips))
                }
                (_, Some(token)) if border.enabled() => Some((solid(token, 1.0), 1.0)),
                (None, None)
                    if style.orientation == ChipCardOrientation::Vertical && border.enabled() =>
                {
                    Some((
                        color_rgba(
                            palette.border_rgb.0,
                            palette.border_rgb.1,
                            palette.border_rgb.2,
                            1.0,
                        ),
                        border.width_dips,
                    ))
                }
                _ => None,
            };
            if let Some((color, width)) = stroke {
                let brush = dc.CreateSolidColorBrush(&color, None)?;
                dc.DrawRoundedRectangle(&rounded(radius, width * 0.5), &brush, width, None);
            }
        }
        return Ok(());
    }

    if style.orientation == ChipCardOrientation::Vertical
        && style.surface.background == opentaskbar_core::settings::SurfaceBackground::Glass
    {
        let palette = design::active_palette_with_border(is_dark, border_rgb);
        let radius = style.radius(height_dips);
        let hover_alpha = match interaction {
            WidgetInteraction::Idle => 0.0,
            WidgetInteraction::Hovered(_) => {
                if is_dark {
                    0.10
                } else {
                    0.07
                }
            }
            WidgetInteraction::Pressed(_) => {
                if is_dark {
                    0.16
                } else {
                    0.12
                }
            }
        };
        unsafe {
            let fill = dc.CreateSolidColorBrush(
                &color_rgba(
                    palette.surface.0,
                    palette.surface.1,
                    palette.surface.2,
                    style.surface.opacity as f32,
                ),
                None,
            )?;
            dc.FillRoundedRectangle(&rounded(radius, 0.0), &fill);
            if hover_alpha > 0.0 {
                let overlay =
                    dc.CreateSolidColorBrush(&color_rgba(ink, ink, ink, hover_alpha), None)?;
                dc.FillRoundedRectangle(&rounded(radius, 0.0), &overlay);
            }
            if border.enabled() {
                let rgb = border.rgb.unwrap_or(palette.border_rgb);
                let border_brush =
                    dc.CreateSolidColorBrush(&color_rgba(rgb.0, rgb.1, rgb.2, 1.0), None)?;
                dc.DrawRoundedRectangle(
                    &rounded(radius, border.width_dips * 0.5),
                    &border_brush,
                    border.width_dips,
                    None,
                );
            }
        }
        return Ok(());
    }

    // (top fill alpha, bottom fill alpha, rim top alpha, rim bottom alpha)
    let (fill_top, fill_bottom, rim_top, rim_bottom) = match (is_dark, interaction) {
        (true, WidgetInteraction::Idle) => (0.105, 0.050, 0.24, 0.06),
        (true, WidgetInteraction::Hovered(_)) => (0.170, 0.100, 0.34, 0.12),
        (true, WidgetInteraction::Pressed(_)) => (0.230, 0.150, 0.28, 0.14),
        (false, WidgetInteraction::Idle) => (0.075, 0.045, 0.14, 0.06),
        (false, WidgetInteraction::Hovered(_)) => (0.115, 0.075, 0.20, 0.09),
        (false, WidgetInteraction::Pressed(_)) => (0.165, 0.120, 0.22, 0.11),
    };
    let base = if is_dark { 0xff } else { 0x00 };
    let rim_base = if is_dark { 0xff } else { 0x00 };
    let gradient = |top: f32, bottom: f32, c: u8| -> Result<ID2D1LinearGradientBrush> {
        unsafe {
            linear_grad_brush(
                dc,
                (0.0, 0.0),
                (0.0, height_dips),
                &[
                    (0.0, color_rgba(c, c, c, top * style.surface.opacity as f32)),
                    (
                        1.0,
                        color_rgba(c, c, c, bottom * style.surface.opacity as f32),
                    ),
                ],
            )
        }
    };
    unsafe {
        let radius = style.radius(height_dips);
        let fill_rr = rrect(0.0, 0.0, width_dips, height_dips, radius);
        dc.FillRoundedRectangle(&fill_rr, &gradient(fill_top, fill_bottom, base)?);
        if border.enabled() {
            let rim_rr = rrect(
                0.5,
                0.5,
                width_dips - 0.5,
                height_dips - 0.5,
                (radius - 0.5).max(0.0),
            );
            dc.DrawRoundedRectangle(
                &rim_rr,
                &gradient(rim_top, rim_bottom, rim_base)?,
                1.0,
                None,
            );
            if let Some(rgb) = border.rgb {
                let brush =
                    dc.CreateSolidColorBrush(&color_rgba(rgb.0, rgb.1, rgb.2, 0.85), None)?;
                dc.DrawRoundedRectangle(&rim_rr, &brush, border.width_dips, None);
            }
        }
    }
    Ok(())
}

/// Exact `WidgetCardBorder` / `WidgetCardButton` hover/press-only overlay (transparent at rest,
/// `#22FFFFFF` dark / `#18000000` light hover, `#38FFFFFF` / `#2A000000` press, `WidgetRadius = 12`).
/// Used where a widget paints its own full-card surface (the liquid Battery card).
pub unsafe fn draw_chip_overlay(
    dc: &ID2D1RenderTarget,
    width_dips: f32,
    height_dips: f32,
    is_dark: bool,
    interaction: WidgetInteraction,
) -> Result<()> {
    let fill_c = match interaction {
        WidgetInteraction::Idle => return Ok(()),
        WidgetInteraction::Hovered(_) => {
            let alpha = design::tokens::InteractionTokens::hover_overlay_alpha(is_dark);
            if is_dark {
                color_rgba(0xff, 0xff, 0xff, f32::from(alpha) / 255.0)
            } else {
                color_rgba(0x00, 0x00, 0x00, f32::from(alpha) / 255.0)
            }
        }
        WidgetInteraction::Pressed(_) => {
            let alpha = design::tokens::InteractionTokens::pressed_overlay_alpha(is_dark);
            if is_dark {
                color_rgba(0xff, 0xff, 0xff, f32::from(alpha) / 255.0)
            } else {
                color_rgba(0x00, 0x00, 0x00, f32::from(alpha) / 255.0)
            }
        }
    };
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: width_dips,
            bottom: height_dips,
        },
        radiusX: 12.0,
        radiusY: 12.0,
    };
    unsafe {
        let fb = dc.CreateSolidColorBrush(&fill_c, None)?;
        dc.FillRoundedRectangle(&rr, &fb);
    }
    Ok(())
}
