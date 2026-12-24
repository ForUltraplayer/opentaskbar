//! Opt-in dock chip appearances and color emphasis for the Power Mode (`powermode`) widget.
//!
//! Default `PowerModeAppearance::GaugeLabel` with `color_emphasis == false` stays on the
//! exact pre-existing painter in `paint.rs` (preserving its spring transition and look).
//! This module paints the six approved appearances from `power.html` using pure Direct2D
//! vector primitives and cached DirectWrite formats with zero extra polling or animations.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]

use crate::dock::dcomp::*;
use opentaskbar_core::settings::PowerModeAppearance;
use opentaskbar_ui::chip_spec::{
    POWER_MODE_CHIP_GAP, POWER_MODE_CHIP_GAUGE, POWER_MODE_CHIP_PAD, POWER_MODE_STEP_BARS_GAP,
    PowerModeChipLevel,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ELLIPSE, D2D1_QUADRATIC_BEZIER_SEGMENT,
    D2D1_ROUNDED_RECT, ID2D1SolidColorBrush,
};

#[derive(Clone, Copy)]
struct PowerTone {
    rgb: Rgb,
    soft_bg: D2D1_COLOR_F,
    fill_bg: D2D1_COLOR_F,
    border_tint: Option<Rgb>,
    /// Unlit gauge arcs, bars and dots.
    inactive_rgb: Rgb,
}

fn resolve_power_tone(
    mode: PowerModeChipLevel,
    color_emphasis: bool,
    available: bool,
    pal: &design::Palette,
    is_dark: bool,
    system_colors: Option<(Rgb, Rgb)>,
) -> PowerTone {
    if let Some((ink, _)) = system_colors {
        return PowerTone {
            rgb: ink,
            soft_bg: color_rgba(ink.0, ink.1, ink.2, 0.14),
            fill_bg: color_rgba(ink.0, ink.1, ink.2, 0.22),
            border_tint: color_emphasis.then_some(ink),
            inactive_rgb: ink,
        };
    }
    let neutral = if is_dark {
        (255, 255, 255)
    } else {
        (15, 23, 42)
    };
    if !available {
        let muted = pal.text_secondary;
        return PowerTone {
            rgb: muted,
            soft_bg: color_rgba(muted.0, muted.1, muted.2, 0.10),
            fill_bg: color_rgba(muted.0, muted.1, muted.2, 0.12),
            border_tint: None,
            inactive_rgb: neutral,
        };
    }
    if color_emphasis {
        let rgb = match mode {
            PowerModeChipLevel::Efficiency => (0x2a, 0xb5, 0x8a),
            PowerModeChipLevel::Balanced => (0x16, 0x84, 0xf2),
            PowerModeChipLevel::Performance => (0xe5, 0x92, 0x3c),
        };
        let soft_a = if is_dark { 0.18 } else { 0.14 };
        let fill_a = if is_dark { 0.25 } else { 0.18 };
        PowerTone {
            rgb,
            soft_bg: color_rgba(rgb.0, rgb.1, rgb.2, soft_a),
            fill_bg: color_rgba(rgb.0, rgb.1, rgb.2, fill_a),
            border_tint: Some(rgb),
            inactive_rgb: neutral,
        }
    } else {
        let rgb = pal.text_primary;
        PowerTone {
            rgb,
            soft_bg: color_rgba(neutral.0, neutral.1, neutral.2, 0.08),
            fill_bg: color_rgba(neutral.0, neutral.1, neutral.2, 0.11),
            border_tint: None,
            inactive_rgb: neutral,
        }
    }
}

/// Draws the crisp profile glyph (leaf / gauge / lightning bolt) centered at `(cx, cy)`.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_profile_glyph(
    renderer: &DcompEngine,
    dc: &ID2D1RenderTarget,
    mode: PowerModeChipLevel,
    cx: f32,
    cy: f32,
    size: f32,
    tone: &PowerTone,
    is_dark: bool,
) -> Result<()> {
    let s = size.max(10.0);
    let round_style = &renderer.round_stroke;
    unsafe {
        let brush =
            dc.CreateSolidColorBrush(&color_rgba(tone.rgb.0, tone.rgb.1, tone.rgb.2, 0.98), None)?;
        match mode {
            PowerModeChipLevel::Efficiency => {
                // Leaf silhouette + center vein (20x20 coordinate system scaled to `s`).
                let pt = |x: f32, y: f32| Vector2 {
                    X: cx + (x - 10.0) * (s / 20.0),
                    Y: cy + (y - 10.0) * (s / 20.0),
                };
                let path = renderer.d2d_factory.CreatePathGeometry()?;
                let sink = path.Open()?;
                sink.BeginFigure(pt(4.5, 15.5), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                    point1: pt(5.5, 6.2),
                    point2: pt(15.5, 4.5),
                });
                sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                    point1: pt(15.2, 14.5),
                    point2: pt(6.6, 15.4),
                });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.Close()?;
                dc.DrawGeometry(&path, &brush, (s * 0.095).max(1.3), round_style);
                dc.DrawLine(
                    pt(4.5, 15.5),
                    pt(10.2, 9.8),
                    &brush,
                    (s * 0.095).max(1.3),
                    round_style,
                );
            }
            PowerModeChipLevel::Balanced => {
                let (r, g, b) = tone.inactive_rgb;
                let track_col = color_rgba(r, g, b, if is_dark { 0.30 } else { 0.25 });
                let _ = opentaskbar_ui::flyout::draw_power_gauge_d2d(
                    &renderer.d2d_factory,
                    dc,
                    cx,
                    cy,
                    s * 0.44,
                    mode.gauge_ratio(),
                    (s * 0.095).max(1.35),
                    track_col,
                    color_rgba(tone.rgb.0, tone.rgb.1, tone.rgb.2, 0.95),
                    color_rgba(tone.rgb.0, tone.rgb.1, tone.rgb.2, 1.0),
                );
            }
            PowerModeChipLevel::Performance => {
                // Crisp lightning bolt polyline.
                let pt = |x: f32, y: f32| Vector2 {
                    X: cx + (x - 10.0) * (s / 20.0),
                    Y: cy + (y - 10.0) * (s / 20.0),
                };
                let path = renderer.d2d_factory.CreatePathGeometry()?;
                let sink = path.Open()?;
                sink.BeginFigure(pt(11.3, 2.8), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddLine(pt(5.2, 11.0));
                sink.AddLine(pt(9.8, 11.0));
                sink.AddLine(pt(8.7, 17.2));
                sink.AddLine(pt(14.8, 9.0));
                sink.AddLine(pt(10.2, 9.0));
                sink.AddLine(pt(11.3, 2.8));
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.Close()?;
                dc.DrawGeometry(&path, &brush, (s * 0.095).max(1.3), round_style);
            }
        }
    }
    Ok(())
}

/// Inputs for painting an opt-in or color-emphasized Power Mode chip appearance.
pub(super) struct PowerModeStylePaint<'a> {
    pub mode: PowerModeChipLevel,
    pub appearance: PowerModeAppearance,
    pub color_emphasis: bool,
    pub label: &'a str,
    pub source_label: &'a str,
    pub available: bool,
    pub width_dips: f32,
    pub height_dips: f32,
    pub is_dark: bool,
    pub pal: &'a design::Palette,
    pub border_rgb: Option<Rgb>,
    pub system_colors: Option<(Rgb, Rgb)>,
}

/// Paints the Power Mode chip in the requested appearance and returns the border color
/// that should be passed to `draw_card` (honoring explicit user border over tint).
pub(super) fn power_mode_card_border(args: &PowerModeStylePaint<'_>) -> Option<Rgb> {
    if args.border_rgb.is_some() {
        return args.border_rgb;
    }
    resolve_power_tone(
        args.mode,
        args.color_emphasis,
        args.available,
        args.pal,
        args.is_dark,
        args.system_colors,
    )
    .border_tint
}

/// Paints all Power Mode appearances handled by this module (`IconOnly`, `StepBars`,
/// `SegmentedTier`, `DualStack`, `AccentCapsule`, plus color-emphasized `GaugeLabel`).
pub(super) unsafe fn paint_power_mode_style(
    renderer: &DcompEngine,
    dc: &ID2D1RenderTarget,
    p_brush: &ID2D1SolidColorBrush,
    s_brush: &ID2D1SolidColorBrush,
    args: &PowerModeStylePaint<'_>,
) -> Result<()> {
    let w = args.width_dips;
    let h = args.height_dips;
    let cy = h * 0.5;
    let resolved = args.appearance.resolved();
    let tone = resolve_power_tone(
        args.mode,
        args.color_emphasis,
        args.available,
        args.pal,
        args.is_dark,
        args.system_colors,
    );
    let tier = args.mode.tier();
    let label_brush = if args.available { p_brush } else { s_brush };

    let fmt_label_l = renderer.cached_text_format(design::fonts::scaled_size(12.0), true, 1)?;
    let fmt_sub_l = renderer.cached_text_format(design::fonts::scaled_size(10.0), false, 1)?;
    let fmt_sub_r = renderer.cached_text_format(design::fonts::scaled_size(10.0), false, 2)?;

    let draw_text =
        |text: &str, fmt: &IDWriteTextFormat, rc: D2D_RECT_F, brush: &ID2D1SolidColorBrush| {
            if text.is_empty() {
                return;
            }
            let max_w = (rc.right - rc.left).max(1.0);
            let max_h = (rc.bottom - rc.top).max(1.0);
            let wide: Vec<u16> = text.encode_utf16().collect();
            unsafe {
                if let Ok(layout) = renderer
                    .dwrite_factory
                    .CreateTextLayout(&wide, fmt, max_w, max_h)
                {
                    let trimming = DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    };
                    if let Ok(sign) = renderer.dwrite_factory.CreateEllipsisTrimmingSign(fmt) {
                        let _ = layout.SetTrimming(&trimming, Some(&sign));
                    }
                    let _ = layout.SetTypography(
                        &renderer.tnum_typo,
                        windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE {
                            startPosition: 0,
                            length: wide.len() as u32,
                        },
                    );
                    dc.DrawTextLayout(
                        Vector2 {
                            X: rc.left,
                            Y: rc.top,
                        },
                        &layout,
                        brush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }
            }
        };

    let measure_w =
        |text: &str, fmt: &IDWriteTextFormat| -> f32 { renderer.measure_chip_text(text, fmt, h) };

    let inactive_col = {
        let (r, g, b) = tone.inactive_rgb;
        // The system pair carries no accent hue, so its unlit marks need more weight.
        let alpha = if args.system_colors.is_some() {
            0.30
        } else {
            0.16
        };
        color_rgba(r, g, b, alpha)
    };

    unsafe {
        let tone_brush =
            dc.CreateSolidColorBrush(&color_rgba(tone.rgb.0, tone.rgb.1, tone.rgb.2, 0.98), None)?;
        let inactive_brush = dc.CreateSolidColorBrush(&inactive_col, None)?;

        match resolved {
            // 1. Gauge + Label (color-emphasized path)
            PowerModeAppearance::GaugeLabel | PowerModeAppearance::Unknown => {
                let text_w = measure_w(args.label, &fmt_label_l);
                let inner_w = POWER_MODE_CHIP_GAUGE + POWER_MODE_CHIP_GAP + text_w;
                let start_x = ((w - inner_w) * 0.5).max(POWER_MODE_CHIP_PAD - 2.0);
                let gauge_cx = start_x + POWER_MODE_CHIP_GAUGE * 0.5;
                let track_col = args
                    .system_colors
                    .map_or(args.pal.text_secondary, |(ink, _)| ink);
                let _ = opentaskbar_ui::flyout::draw_power_gauge_d2d(
                    &renderer.d2d_factory,
                    dc,
                    gauge_cx,
                    cy,
                    7.2,
                    args.mode.gauge_ratio(),
                    1.55,
                    color_rgba(
                        track_col.0,
                        track_col.1,
                        track_col.2,
                        if args.is_dark { 0.32 } else { 0.26 },
                    ),
                    color_rgba(tone.rgb.0, tone.rgb.1, tone.rgb.2, 0.95),
                    color_rgba(tone.rgb.0, tone.rgb.1, tone.rgb.2, 1.0),
                );
                let text_l = start_x + POWER_MODE_CHIP_GAUGE + POWER_MODE_CHIP_GAP;
                draw_text(
                    args.label,
                    &fmt_label_l,
                    rect(text_l, 0.0, (w - 6.0).max(text_l + 8.0), h),
                    label_brush,
                );
            }

            // 2. Icon Only (compact)
            PowerModeAppearance::IconOnly => {
                if args.color_emphasis {
                    let soft_brush = dc.CreateSolidColorBrush(&tone.soft_bg, None)?;
                    dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(1.0, 1.0, w - 1.0, h - 1.0),
                            radiusX: 8.5,
                            radiusY: 8.5,
                        },
                        &soft_brush,
                    );
                }
                draw_profile_glyph(
                    renderer,
                    dc,
                    args.mode,
                    w * 0.5,
                    cy,
                    16.5_f32.min(w.min(h) * 0.55),
                    &tone,
                    args.is_dark,
                )?;
            }

            // 3. Rising Step Bars (label, then 3 tall ascending bars)
            PowerModeAppearance::StepBars => {
                const BAR: f32 = 5.0;
                const STEP: f32 = 8.0;
                let text_w = measure_w(args.label, &fmt_label_l);
                let bars_w = STEP * 2.0 + BAR;
                let inner_w = text_w + POWER_MODE_STEP_BARS_GAP + bars_w;
                let text_l = ((w - inner_w) * 0.5).max(9.0);
                let bars_l = (text_l + inner_w).min(w - 9.0) - bars_w;
                draw_text(
                    args.label,
                    &fmt_label_l,
                    rect(text_l, 0.0, bars_l - 4.0, h),
                    label_brush,
                );
                let tallest = (h - 18.0).clamp(12.0, 20.0);
                let base_y = cy + tallest * 0.5;
                for (i, part) in [0.4_f32, 0.7, 1.0].into_iter().enumerate() {
                    let bh = tallest * part;
                    let bx = bars_l + i as f32 * STEP;
                    let brush = if (i as u8) < tier {
                        &tone_brush
                    } else {
                        &inactive_brush
                    };
                    dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(bx, base_y - bh, bx + BAR, base_y),
                            radiusX: 1.8,
                            radiusY: 1.8,
                        },
                        brush,
                    );
                }
            }

            // 4. Segmented 3-Tier Bar (label + "tier/3" over 3-segment track)
            PowerModeAppearance::SegmentedTier => {
                let pad = 10.0_f32;
                let top_t = (cy - 11.5).max(3.0);
                let top_b = top_t + 14.0;
                let tier_text = format!("{tier}/3");
                let tier_w = measure_w(&tier_text, &fmt_sub_r).max(18.0);
                let tier_l = (w - pad - tier_w - 2.0).max(pad + 20.0);
                draw_text(
                    args.label,
                    &fmt_label_l,
                    rect(pad, top_t, (tier_l - 4.0).max(pad + 16.0), top_b),
                    label_brush,
                );
                draw_text(
                    &tier_text,
                    &fmt_sub_r,
                    rect(tier_l, top_t + 1.0, w - pad, top_b),
                    s_brush,
                );

                let track_y = (top_b + 3.5).min(h - 6.0);
                let track_h = 3.0_f32;
                let gap = 3.0_f32;
                let seg_w = ((w - 2.0 * pad - 2.0 * gap) / 3.0).max(6.0);
                for i in 0..3_u8 {
                    let sx = pad + f32::from(i) * (seg_w + gap);
                    let brush = if i < tier {
                        &tone_brush
                    } else {
                        &inactive_brush
                    };
                    dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(sx, track_y, sx + seg_w, track_y + track_h),
                            radiusX: 1.5,
                            radiusY: 1.5,
                        },
                        brush,
                    );
                }
            }

            // 5. Dual Stack (rounded icon box + label over power source)
            PowerModeAppearance::DualStack => {
                let box_sz = 22.0_f32;
                let text_w = measure_w(args.label, &fmt_label_l)
                    .max(measure_w(args.source_label, &fmt_sub_l));
                let total = box_sz + 7.5 + text_w;
                let start_x = ((w - total) * 0.5).max(8.0);
                let box_t = cy - box_sz * 0.5;
                let soft_brush = dc.CreateSolidColorBrush(&tone.soft_bg, None)?;
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(start_x, box_t, start_x + box_sz, box_t + box_sz),
                        radiusX: 6.0,
                        radiusY: 6.0,
                    },
                    &soft_brush,
                );
                draw_profile_glyph(
                    renderer,
                    dc,
                    args.mode,
                    start_x + box_sz * 0.5,
                    cy,
                    13.0,
                    &tone,
                    args.is_dark,
                )?;

                let text_l = start_x + box_sz + 7.5;
                let text_r = (w - 6.0).max(text_l + 8.0);
                let mid = h * 0.52;
                draw_text(
                    args.label,
                    &fmt_label_l,
                    rect(text_l, (mid - 14.0).max(2.0), text_r, mid + 1.0),
                    label_brush,
                );
                if !args.source_label.is_empty() {
                    draw_text(
                        args.source_label,
                        &fmt_sub_l,
                        rect(text_l, mid - 0.5, text_r, (mid + 12.5).min(h - 2.0)),
                        s_brush,
                    );
                }
            }

            // 6. Accent Capsule (proportional background fill + icon + label + 3 tier dots)
            PowerModeAppearance::AccentCapsule => {
                let fill_w = (w * args.mode.fill_ratio()).clamp(0.0, w);
                let fill_brush = dc.CreateSolidColorBrush(&tone.fill_bg, None)?;
                let clip_rc = rect(1.0, 1.0, (fill_w).min(w - 1.0), h - 1.0);
                dc.PushAxisAlignedClip(&clip_rc, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(1.0, 1.0, w - 1.0, h - 1.0),
                        radiusX: 8.5,
                        radiusY: 8.5,
                    },
                    &fill_brush,
                );
                dc.PopAxisAlignedClip();

                let pad = 10.0_f32;
                let icon_sz = 14.0_f32;
                let dots_w = 5.0 * 3.0 + 3.0 * 2.0; // 21.0
                draw_profile_glyph(
                    renderer,
                    dc,
                    args.mode,
                    pad + icon_sz * 0.5,
                    cy,
                    icon_sz,
                    &tone,
                    args.is_dark,
                )?;
                let text_l = pad + icon_sz + 6.0;
                let dots_l = (w - pad - dots_w).max(text_l + 10.0);
                draw_text(
                    args.label,
                    &fmt_label_l,
                    rect(text_l, 0.0, (dots_l - 6.0).max(text_l + 6.0), h),
                    label_brush,
                );
                for i in 0..3_u8 {
                    let dot_cx = dots_l + 2.5 + f32::from(i) * 8.0;
                    let brush = if i < tier {
                        &tone_brush
                    } else {
                        &inactive_brush
                    };
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: dot_cx, Y: cy },
                            radiusX: 2.5,
                            radiusY: 2.5,
                        },
                        brush,
                    );
                }
            }
        }
    }
    Ok(())
}
