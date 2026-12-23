//! Opt-in Direct2D chip painters for System Resources (`stats`) and Storage (`storage`).
//!
//! Each widget keeps its pre-redesign `Original` painter untouched in `paint.rs`.
//! This module renders the six approved opt-in appearances per widget using only
//! cached Direct2D resources and zero extra timers or animations.
#![allow(
    clippy::borrow_as_ptr,
    clippy::too_many_arguments,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use crate::dock::dcomp::*;
use opentaskbar_core::settings::{StorageAppearance, SystemStatsAppearance};
use opentaskbar_ui::chip_spec::{StorageChipEntry, SystemStatColumn};
use windows::Win32::Graphics::Direct2D::{D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, ID2D1SolidColorBrush};

/// Draws a circular progress ring centered at `(cx, cy)` with radius `r`.
unsafe fn draw_ring_gauge(
    factory: &ID2D1Factory1,
    dc: &ID2D1RenderTarget,
    round_stroke: &ID2D1StrokeStyle,
    cx: f32,
    cy: f32,
    radius: f32,
    stroke_w: f32,
    ratio: f32,
    color: Rgb,
    is_dark: bool,
    ink: super::ChipTone,
) -> Result<()> {
    let track_col = if is_dark {
        ink.rgba(0xff, 0xff, 0xff, 0.14)
    } else {
        ink.rgba(0x00, 0x00, 0x00, 0.12)
    };
    // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
    let track_b = unsafe { dc.CreateSolidColorBrush(&track_col, None)? };
    // SAFETY: `dc` and `track_b` are live Direct2D COM objects on the active render target.
    unsafe {
        dc.DrawEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: radius,
                radiusY: radius,
            },
            &track_b,
            stroke_w,
            None,
        );
    }

    let clamped = ratio.clamp(0.0, 1.0);
    if clamped <= 0.005 {
        return Ok(());
    }
    // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
    let fill_b =
        unsafe { dc.CreateSolidColorBrush(&ink.rgba(color.0, color.1, color.2, 0.98), None)? };
    if clamped >= 0.995 {
        // SAFETY: `dc` and `fill_b` are live Direct2D COM objects on the active render target.
        unsafe {
            dc.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy },
                    radiusX: radius,
                    radiusY: radius,
                },
                &fill_b,
                stroke_w,
                None,
            );
        }
        return Ok(());
    }

    let start_angle = -std::f32::consts::FRAC_PI_2;
    let sweep = clamped * std::f32::consts::TAU;
    let end_angle = start_angle + sweep;
    let p0 = Vector2 {
        X: cx + start_angle.cos() * radius,
        Y: cy + start_angle.sin() * radius,
    };
    let p1 = Vector2 {
        X: cx + end_angle.cos() * radius,
        Y: cy + end_angle.sin() * radius,
    };
    // SAFETY: `factory`, `dc`, `fill_b`, and `round_stroke` are valid Direct2D COM objects.
    unsafe {
        let path = factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: p1,
            size: D2D_SIZE_F {
                width: radius,
                height: radius,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if sweep > std::f32::consts::PI {
                D2D1_ARC_SIZE_LARGE
            } else {
                D2D1_ARC_SIZE_SMALL
            },
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        dc.DrawGeometry(&path, &fill_b, stroke_w, Some(round_stroke));
    }
    Ok(())
}

/// Draws a miniature sparkline polyline + translucent area fill inside `bounds`.
unsafe fn draw_mini_sparkline(
    factory: &ID2D1Factory1,
    dc: &ID2D1RenderTarget,
    round_stroke: &ID2D1StrokeStyle,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    samples: &[f32],
    fallback_ratio: f32,
    color: Rgb,
    ink: super::ChipTone,
) -> Result<()> {
    let pad = 1.5_f32;
    let inner_h = (h - pad * 2.0).max(2.0);
    let pts: Vec<Vector2> = if samples.len() >= 2 {
        let n = samples.len();
        samples
            .iter()
            .enumerate()
            .map(|(i, &v)| Vector2 {
                X: x + (i as f32 / (n - 1) as f32) * w,
                Y: (y + h - pad) - v.clamp(0.0, 1.0) * inner_h,
            })
            .collect()
    } else {
        let val = samples
            .first()
            .copied()
            .unwrap_or(fallback_ratio)
            .clamp(0.0, 1.0);
        let py = (y + h - pad) - val * inner_h;
        vec![Vector2 { X: x, Y: py }, Vector2 { X: x + w, Y: py }]
    };

    // SAFETY: `factory`, `dc`, and `round_stroke` are valid Direct2D COM objects inside an active draw session.
    unsafe {
        let area_path = factory.CreatePathGeometry()?;
        let area_sink = area_path.Open()?;
        area_sink.BeginFigure(
            pts[0],
            windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_FILLED,
        );
        for &p in &pts[1..] {
            area_sink.AddLine(p);
        }
        if let Some(&last) = pts.last() {
            area_sink.AddLine(Vector2 {
                X: last.X,
                Y: y + h,
            });
        }
        area_sink.AddLine(Vector2 {
            X: pts[0].X,
            Y: y + h,
        });
        area_sink.EndFigure(windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_CLOSED);
        area_sink.Close()?;
        let area_b = dc.CreateSolidColorBrush(&ink.rgba(color.0, color.1, color.2, 0.18), None)?;
        dc.FillGeometry(&area_path, &area_b, None);

        let line_path = factory.CreatePathGeometry()?;
        let line_sink = line_path.Open()?;
        line_sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
        for &p in &pts[1..] {
            line_sink.AddLine(p);
        }
        line_sink.EndFigure(D2D1_FIGURE_END_OPEN);
        line_sink.Close()?;
        let line_b = dc.CreateSolidColorBrush(&ink.rgba(color.0, color.1, color.2, 0.96), None)?;
        dc.DrawGeometry(&line_path, &line_b, 1.5, Some(round_stroke));
    }
    Ok(())
}

/// Draws a subtle rounded temperature chip pill at `(x, cy)`.
unsafe fn draw_temp_chip(
    dc: &ID2D1RenderTarget,
    text: &str,
    fmt: &IDWriteTextFormat,
    x: f32,
    w: f32,
    cy: f32,
    temp_alert: u8,
    alert_colors: bool,
    pal: &design::Palette,
    is_dark: bool,
    ink: super::ChipTone,
    draw_text: &impl Fn(&str, &IDWriteTextFormat, D2D_RECT_F, &ID2D1SolidColorBrush),
) -> Result<()> {
    let chip_h = 17.0_f32;
    let top = cy - chip_h * 0.5;
    let bg_col = if is_dark {
        ink.rgba(0xff, 0xff, 0xff, 0.08)
    } else {
        ink.rgba(0x00, 0x00, 0x00, 0.06)
    };
    let border_col = if is_dark {
        ink.rim(0xff, 0xff, 0xff, 0.11)
    } else {
        ink.rim(0x00, 0x00, 0x00, 0.10)
    };
    let rr = rrect(x, top, x + w, top + chip_h, 4.5);
    // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
    unsafe {
        let bg_b = dc.CreateSolidColorBrush(&bg_col, None)?;
        let rim_b = dc.CreateSolidColorBrush(&border_col, None)?;
        dc.FillRoundedRectangle(&rr, &bg_b);
        dc.DrawRoundedRectangle(&rr, &rim_b, 0.8, None);
    }
    let fg_rgb = if alert_colors {
        match temp_alert {
            2 => pal.danger,
            1 => pal.warning,
            _ => pal.text_primary,
        }
    } else {
        pal.text_primary
    };
    // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
    let fg_b =
        unsafe { dc.CreateSolidColorBrush(&ink.rgba(fg_rgb.0, fg_rgb.1, fg_rgb.2, 0.94), None)? };
    draw_text(
        text,
        fmt,
        rect(x + 2.0, top, x + w - 2.0, top + chip_h),
        &fg_b,
    );
    Ok(())
}

/// Draws a small centered dot separator between inline items.
unsafe fn draw_inline_dot(
    dc: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    is_dark: bool,
    ink: super::ChipTone,
) -> Result<()> {
    let dot_col = if is_dark {
        ink.rim(0xff, 0xff, 0xff, 0.24)
    } else {
        ink.rim(0x00, 0x00, 0x00, 0.22)
    };
    // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
    unsafe {
        let dot_b = dc.CreateSolidColorBrush(&dot_col, None)?;
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: 1.5,
                radiusY: 1.5,
            },
            &dot_b,
        );
    }
    Ok(())
}

/// Draws a translucent fill-from-left capsule wash clipped to the card rounded rect.
unsafe fn draw_capsule_fill(
    dc: &ID2D1RenderTarget,
    width_dips: f32,
    height_dips: f32,
    radius: f32,
    ratio: f32,
    color: Rgb,
    is_dark: bool,
    ink: super::ChipTone,
) -> Result<()> {
    let fill_w = (width_dips * ratio.clamp(0.0, 1.0)).max(0.0);
    if fill_w <= 1.0 {
        return Ok(());
    }
    let clip_rc = rect(0.5, 0.5, fill_w.min(width_dips - 0.5), height_dips - 0.5);
    let alpha = if is_dark { 0.26 } else { 0.18 };
    // SAFETY: `dc` is a valid Direct2D render target; `PushAxisAlignedClip` is paired with `PopAxisAlignedClip`.
    let fill_b =
        unsafe { dc.CreateSolidColorBrush(&ink.rgba(color.0, color.1, color.2, alpha), None)? };
    // SAFETY: `dc` and `fill_b` are live COM objects; clip push and pop are balanced.
    unsafe {
        dc.PushAxisAlignedClip(&clip_rc, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        dc.FillRoundedRectangle(
            &rrect(0.5, 0.5, width_dips - 0.5, height_dips - 0.5, radius),
            &fill_b,
        );
        dc.PopAxisAlignedClip();
    }
    Ok(())
}

/// Renders one of the six opt-in System Resources appearances.
pub(super) unsafe fn paint_system_stats_style(
    engine: &DcompEngine,
    dc: &ID2D1RenderTarget,
    appearance: SystemStatsAppearance,
    columns: &[SystemStatColumn],
    alert_colors: bool,
    temp_text: Option<&str>,
    temp_alert: u8,
    histories: &[Vec<f32>],
    width_dips: f32,
    height_dips: f32,
    card_radius: f32,
    is_dark: bool,
    ink: super::ChipTone,
    pal: &design::Palette,
    p_brush: &ID2D1SolidColorBrush,
    s_brush: &ID2D1SolidColorBrush,
    tr_brush: &ID2D1SolidColorBrush,
    fmt_11_b_l: &IDWriteTextFormat,
    fmt_11_b_c: &IDWriteTextFormat,
    fmt_10_l: &IDWriteTextFormat,
    draw_glyph: &impl Fn(&str, D2D_RECT_F, f32, Rgb, f32) -> Result<()>,
    measure_text_w: &impl Fn(&str, &IDWriteTextFormat) -> f32,
    draw_text: &impl Fn(&str, &IDWriteTextFormat, D2D_RECT_F, &ID2D1SolidColorBrush),
) -> Result<()> {
    let cy = height_dips * 0.5;
    if columns.is_empty() {
        if let Some(temp) = temp_text {
            let icon_w = 14.0_f32;
            let text_w = measure_text_w(temp, fmt_11_b_l);
            let start_x = ((width_dips - icon_w - 6.0 - text_w) * 0.5).max(8.0);
            draw_glyph(
                "\u{E950}",
                rect(start_x, cy - 7.0, start_x + icon_w, cy + 7.0),
                12.5,
                pal.accent,
                0.95,
            )?;
            draw_text(
                temp,
                fmt_11_b_l,
                rect(start_x + icon_w + 5.0, 0.0, width_dips - 6.0, height_dips),
                p_brush,
            );
        } else {
            draw_text(
                "—",
                fmt_11_b_c,
                rect(8.0, 0.0, width_dips - 8.0, height_dips),
                s_brush,
            );
        }
        return Ok(());
    }

    let tag_fmt = engine.cached_text_format(8.5, true, 1)?;
    let val_l_fmt = engine.cached_text_format(10.5, true, 1)?;
    let temp_fmt = engine.cached_text_format(9.5, true, 0)?;
    let shown = columns.len().min(3);
    let pad_x = 8.0_f32;
    let temp_chip_w = temp_text
        .filter(|_| width_dips >= 135.0)
        .map(|t| (measure_text_w(t, &temp_fmt) + 10.0).clamp(30.0, 44.0));
    let content_right = match temp_chip_w {
        Some(tw) => (width_dips - pad_x - tw - 6.0).max(pad_x + 24.0),
        None => width_dips - pad_x,
    };

    match appearance.resolved() {
        // A tall meter in front of its reading, which comes before the name of the meter.
        SystemStatsAppearance::Columns => {
            let gap = 8.0_f32;
            let avail_w = (content_right - pad_x).max(24.0);
            let col_w =
                ((avail_w - gap * (shown.saturating_sub(1) as f32)) / shown as f32).max(28.0);
            let meter_w = 6.0_f32;
            let meter_h = (height_dips - 14.0).clamp(14.0, 26.0);
            let (top, bottom) = (cy - meter_h * 0.5, cy + meter_h * 0.5);
            for (i, col) in columns.iter().take(shown).enumerate() {
                let x = pad_x + i as f32 * (col_w + gap);
                // SAFETY: `dc` and the brushes are live Direct2D COM objects in an active draw session.
                let color = unsafe {
                    dc.FillRoundedRectangle(&rrect(x, top, x + meter_w, bottom, 2.0), tr_brush);
                    let color = dc.CreateSolidColorBrush(
                        &ink.rgba(col.bar_color.0, col.bar_color.1, col.bar_color.2, 0.98),
                        None,
                    )?;
                    let level = meter_h * col.ratio.clamp(0.0, 1.0);
                    if level >= 1.0 {
                        dc.FillRoundedRectangle(
                            &rrect(
                                x,
                                bottom - level,
                                x + meter_w,
                                bottom,
                                2.0_f32.min(level * 0.5),
                            ),
                            &color,
                        );
                    }
                    color
                };
                let tx = x + meter_w + 5.0;
                let tr = (x + col_w + 3.0).max(tx + 16.0);
                draw_text(
                    &col.value_text,
                    fmt_11_b_l,
                    rect(tx, cy - 13.5, tr, cy + 2.5),
                    if alert_colors && col.warm_text {
                        &color
                    } else {
                        p_brush
                    },
                );
                draw_text(
                    col.label,
                    &tag_fmt,
                    rect(tx, cy + 1.0, tr, cy + 12.5),
                    s_brush,
                );
            }
            if let (Some(temp), Some(tw)) = (temp_text, temp_chip_w) {
                // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
                unsafe {
                    draw_temp_chip(
                        dc,
                        temp,
                        &temp_fmt,
                        width_dips - pad_x - tw,
                        tw,
                        cy,
                        temp_alert,
                        alert_colors,
                        pal,
                        is_dark,
                        ink,
                        draw_text,
                    )?;
                }
            }
        }
        SystemStatsAppearance::Sparklines => {
            let max_items = if width_dips < 140.0 { 2 } else { 3 };
            let visible = columns.len().min(max_items);
            let gap = 7.0_f32;
            let avail_w = (content_right - pad_x).max(24.0);
            let slot_w =
                ((avail_w - gap * (visible.saturating_sub(1) as f32)) / visible as f32).max(40.0);
            let spark_w = (slot_w * 0.46).clamp(18.0, 32.0);
            let spark_h = (height_dips - 14.0).clamp(12.0, 18.0);
            let spark_y = cy - spark_h * 0.5;
            for (i, col) in columns.iter().take(visible).enumerate() {
                let x = pad_x + i as f32 * (slot_w + gap);
                let hist = histories.get(i).map_or(&[][..], Vec::as_slice);
                // SAFETY: `engine` Direct2D factory/stroke and `dc` are valid COM objects in an active draw session.
                unsafe {
                    draw_mini_sparkline(
                        &engine.d2d_factory,
                        dc,
                        &engine.round_stroke,
                        x,
                        spark_y,
                        spark_w,
                        spark_h,
                        hist,
                        col.ratio,
                        col.bar_color,
                        ink,
                    )?;
                }
                let tx = x + spark_w + 4.0;
                let tr = (x + slot_w).max(tx + 18.0);
                draw_text(col.label, &tag_fmt, rect(tx, cy - 10.5, tr, cy), s_brush);
                let val_b = if alert_colors && col.warm_text {
                    // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
                    Some(unsafe {
                        dc.CreateSolidColorBrush(
                            &ink.rgba(col.bar_color.0, col.bar_color.1, col.bar_color.2, 0.98),
                            None,
                        )?
                    })
                } else {
                    None
                };
                draw_text(
                    &col.value_text,
                    &val_l_fmt,
                    rect(tx, cy - 1.5, tr, cy + 11.5),
                    val_b.as_ref().unwrap_or(p_brush),
                );
            }
            if let (Some(temp), Some(tw)) = (temp_text, temp_chip_w) {
                // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
                unsafe {
                    draw_temp_chip(
                        dc,
                        temp,
                        &temp_fmt,
                        width_dips - pad_x - tw,
                        tw,
                        cy,
                        temp_alert,
                        alert_colors,
                        pal,
                        is_dark,
                        ink,
                        draw_text,
                    )?;
                }
            }
        }
        SystemStatsAppearance::Rings => {
            let gap = 7.0_f32;
            let avail_w = (content_right - pad_x).max(24.0);
            let slot_w =
                ((avail_w - gap * (shown.saturating_sub(1) as f32)) / shown as f32).max(36.0);
            let ring_r = ((height_dips - 14.0) * 0.5).clamp(6.5, 9.5);
            for (i, col) in columns.iter().take(shown).enumerate() {
                let x = pad_x + i as f32 * (slot_w + gap);
                let rcx = x + ring_r + 1.0;
                // SAFETY: `engine` Direct2D factory/stroke and `dc` are valid COM objects in an active draw session.
                unsafe {
                    draw_ring_gauge(
                        &engine.d2d_factory,
                        dc,
                        &engine.round_stroke,
                        rcx,
                        cy,
                        ring_r,
                        2.2,
                        col.ratio,
                        col.bar_color,
                        is_dark,
                        ink,
                    )?;
                }
                let tx = rcx + ring_r + 4.5;
                let tr = (x + slot_w).max(tx + 16.0);
                draw_text(col.label, &tag_fmt, rect(tx, cy - 10.5, tr, cy), s_brush);
                let val_b = if alert_colors && col.warm_text {
                    // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
                    Some(unsafe {
                        dc.CreateSolidColorBrush(
                            &ink.rgba(col.bar_color.0, col.bar_color.1, col.bar_color.2, 0.98),
                            None,
                        )?
                    })
                } else {
                    None
                };
                draw_text(
                    &col.value_text,
                    &val_l_fmt,
                    rect(tx, cy - 1.5, tr, cy + 11.5),
                    val_b.as_ref().unwrap_or(p_brush),
                );
            }
            if let (Some(temp), Some(tw)) = (temp_text, temp_chip_w) {
                // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
                unsafe {
                    draw_temp_chip(
                        dc,
                        temp,
                        &temp_fmt,
                        width_dips - pad_x - tw,
                        tw,
                        cy,
                        temp_alert,
                        alert_colors,
                        pal,
                        is_dark,
                        ink,
                        draw_text,
                    )?;
                }
            }
        }
        SystemStatsAppearance::InlineCompact => {
            let mut x = pad_x;
            draw_glyph(
                "\u{E950}",
                rect(x, cy - 7.0, x + 14.0, cy + 7.0),
                12.5,
                pal.accent,
                0.95,
            )?;
            x += 18.0;
            let max_x = width_dips - pad_x;
            for (i, col) in columns.iter().take(shown).enumerate() {
                if x >= max_x - 20.0 {
                    break;
                }
                if i > 0 {
                    // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
                    unsafe { draw_inline_dot(dc, x + 2.0, cy, is_dark, ink)? };
                    x += 8.0;
                }
                let lbl_w = measure_text_w(col.label, fmt_10_l) + 2.0;
                draw_text(
                    col.label,
                    fmt_10_l,
                    rect(x, 0.0, (x + lbl_w).min(max_x), height_dips),
                    s_brush,
                );
                x += lbl_w + 1.5;
                let val_w = measure_text_w(&col.value_text, fmt_11_b_l) + 2.0;
                let val_b = if alert_colors && col.warm_text {
                    // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
                    Some(unsafe {
                        dc.CreateSolidColorBrush(
                            &ink.rgba(col.bar_color.0, col.bar_color.1, col.bar_color.2, 0.98),
                            None,
                        )?
                    })
                } else {
                    None
                };
                draw_text(
                    &col.value_text,
                    fmt_11_b_l,
                    rect(x, 0.0, (x + val_w).min(max_x), height_dips),
                    val_b.as_ref().unwrap_or(p_brush),
                );
                x += val_w + 4.0;
            }
            if let Some(temp) = temp_text
                && x + 28.0 <= max_x
            {
                // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
                unsafe { draw_inline_dot(dc, x + 2.0, cy, is_dark, ink)? };
                x += 8.0;
                draw_text(temp, fmt_10_l, rect(x, 0.0, max_x, height_dips), s_brush);
            }
        }
        SystemStatsAppearance::StackedBars => {
            let rows = columns.len().min(3);
            let pad_y = 4.0_f32;
            let row_h = ((height_dips - pad_y * 2.0) / rows as f32).max(8.0);
            let lbl_w = 24.0_f32;
            let num_w = 28.0_f32;
            let bar_l = pad_x + lbl_w + 4.0;
            let bar_r = (width_dips - pad_x - num_w - 4.0).max(bar_l + 16.0);
            let row_lbl_fmt = engine.cached_text_format(8.0, true, 1)?;
            let row_num_fmt = engine.cached_text_format(8.5, true, 2)?;
            for (i, col) in columns.iter().take(rows).enumerate() {
                let ry = pad_y + i as f32 * row_h;
                let rcy = ry + row_h * 0.5;
                draw_text(
                    col.label,
                    &row_lbl_fmt,
                    rect(pad_x, ry, pad_x + lbl_w, ry + row_h),
                    s_brush,
                );
                // SAFETY: `dc` and `tr_brush` are live Direct2D COM objects on the active render target.
                unsafe {
                    draw_bar(
                        dc,
                        bar_l,
                        rcy - 1.75,
                        bar_r - bar_l,
                        3.5,
                        1.75,
                        col.ratio,
                        1.5,
                        tr_brush,
                        ink.rgb(col.bar_color),
                        0.96,
                    )?;
                }
                draw_text(
                    &col.value_text,
                    &row_num_fmt,
                    rect(bar_r + 4.0, ry, width_dips - pad_x, ry + row_h),
                    p_brush,
                );
            }
        }
        SystemStatsAppearance::DominantCapsule => {
            let (dom_idx, dom) = columns
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.ratio.total_cmp(&b.ratio))
                .unwrap_or((0, &columns[0]));
            // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
            unsafe {
                draw_capsule_fill(
                    dc,
                    width_dips,
                    height_dips,
                    card_radius,
                    dom.ratio,
                    dom.bar_color,
                    is_dark,
                    ink,
                )?;
            }
            let dom_lbl_w = measure_text_w(dom.label, &tag_fmt) + 3.0;
            draw_text(
                dom.label,
                &tag_fmt,
                rect(pad_x, 0.0, pad_x + dom_lbl_w, height_dips),
                p_brush,
            );
            let dom_val_x = pad_x + dom_lbl_w + 2.0;
            let dom_val_w = measure_text_w(&dom.value_text, fmt_11_b_l) + 3.0;
            draw_text(
                &dom.value_text,
                fmt_11_b_l,
                rect(
                    dom_val_x,
                    0.0,
                    (dom_val_x + dom_val_w).min(width_dips - pad_x),
                    height_dips,
                ),
                p_brush,
            );

            let mut right_parts = Vec::new();
            for (i, col) in columns.iter().enumerate() {
                if i != dom_idx {
                    right_parts.push(format!("{} {}", col.label, col.value_text));
                }
            }
            if let Some(temp) = temp_text
                && width_dips >= 150.0
            {
                right_parts.push(temp.to_owned());
            }
            if !right_parts.is_empty() {
                let right_text = right_parts.join("  ");
                let right_fmt = engine.cached_text_format(9.5, false, 2)?;
                let left_end = dom_val_x + dom_val_w + 6.0;
                if left_end + 16.0 < width_dips - pad_x {
                    draw_text(
                        &right_text,
                        &right_fmt,
                        rect(left_end, 0.0, width_dips - pad_x, height_dips),
                        s_brush,
                    );
                }
            }
        }
        SystemStatsAppearance::Original | SystemStatsAppearance::Unknown => {}
    }

    Ok(())
}

/// Renders one of the six opt-in Storage appearances.
pub(super) unsafe fn paint_storage_style(
    engine: &DcompEngine,
    dc: &ID2D1RenderTarget,
    appearance: StorageAppearance,
    entries: &[StorageChipEntry],
    all_entries: &[StorageChipEntry],
    alert_colors: bool,
    show_all_drives: bool,
    width_dips: f32,
    height_dips: f32,
    card_radius: f32,
    is_dark: bool,
    ink: super::ChipTone,
    pal: &design::Palette,
    p_brush: &ID2D1SolidColorBrush,
    s_brush: &ID2D1SolidColorBrush,
    tr_brush: &ID2D1SolidColorBrush,
    fmt_11_b_l: &IDWriteTextFormat,
    fmt_11_b_c: &IDWriteTextFormat,
    fmt_10_l: &IDWriteTextFormat,
    draw_glyph: &impl Fn(&str, D2D_RECT_F, f32, Rgb, f32) -> Result<()>,
    measure_text_w: &impl Fn(&str, &IDWriteTextFormat) -> f32,
    draw_text: &impl Fn(&str, &IDWriteTextFormat, D2D_RECT_F, &ID2D1SolidColorBrush),
) -> Result<()> {
    let cy = height_dips * 0.5;
    let source = if entries.is_empty() {
        all_entries
    } else {
        entries
    };
    if source.is_empty() {
        draw_text(
            "—",
            fmt_11_b_c,
            rect(8.0, 0.0, width_dips - 8.0, height_dips),
            s_brush,
        );
        return Ok(());
    }

    let pad_x = 8.0_f32;
    let badge_fmt = engine.cached_text_format(9.0, true, 0)?;
    let tag_fmt = engine.cached_text_format(8.5, true, 1)?;
    let val_r_fmt = engine.cached_text_format(10.5, true, 2)?;
    let val_l_fmt = engine.cached_text_format(10.5, true, 1)?;
    let tone_for = |ratio: f32| crate::widgets::storage_opt_in_tone(pal, ratio, alert_colors);
    let mini = width_dips < 126.0;

    match appearance.resolved() {
        StorageAppearance::DriveBar => {
            let max_items = if mini { 2 } else { 3 };
            let shown = source.len().min(max_items);
            let gap = 8.0_f32;
            let avail_w = (width_dips - pad_x * 2.0).max(24.0);
            let col_w =
                ((avail_w - gap * (shown.saturating_sub(1) as f32)) / shown as f32).max(46.0);
            let top_y = (cy - 9.5).max(3.0);
            let bar_y = (cy + 6.0).min(height_dips - 5.5);
            // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
            let badge_bg = unsafe {
                dc.CreateSolidColorBrush(
                    &if is_dark {
                        ink.rgba(0xff, 0xff, 0xff, 0.10)
                    } else {
                        ink.rgba(0x00, 0x00, 0x00, 0.08)
                    },
                    None,
                )?
            };
            for (i, entry) in source.iter().take(shown).enumerate() {
                let x = pad_x + i as f32 * (col_w + gap);
                let badge_w = 18.0_f32;
                let badge_h = 13.0_f32;
                // SAFETY: `dc` and `badge_bg` are live Direct2D COM objects on the active render target.
                unsafe {
                    dc.FillRoundedRectangle(
                        &rrect(x, top_y, x + badge_w, top_y + badge_h, 3.5),
                        &badge_bg,
                    );
                }
                draw_text(
                    &entry.letter,
                    &badge_fmt,
                    rect(x, top_y, x + badge_w, top_y + badge_h),
                    p_brush,
                );
                let text = if mini || shown > 1 {
                    &entry.compact_text
                } else {
                    &entry.metric_text
                };
                draw_text(
                    text,
                    &val_r_fmt,
                    rect(x + badge_w + 3.0, top_y - 0.5, x + col_w, top_y + 13.5),
                    p_brush,
                );
                // SAFETY: `dc` and `tr_brush` are live Direct2D COM objects on the active render target.
                unsafe {
                    draw_bar(
                        dc,
                        x,
                        bar_y,
                        col_w,
                        2.5,
                        1.25,
                        entry.used_ratio,
                        1.5,
                        tr_brush,
                        ink.rgb(tone_for(entry.used_ratio)),
                        0.96,
                    )?;
                }
            }
        }
        StorageAppearance::RingGauge => {
            let shown = if mini { 1 } else { source.len().min(2) };
            let gap = 8.0_f32;
            let avail_w = (width_dips - pad_x * 2.0).max(24.0);
            let slot_w =
                ((avail_w - gap * (shown.saturating_sub(1) as f32)) / shown as f32).max(52.0);
            let ring_r = ((height_dips - 14.0) * 0.5).clamp(6.5, 9.5);
            for (i, entry) in source.iter().take(shown).enumerate() {
                let x = pad_x + i as f32 * (slot_w + gap);
                let rcx = x + ring_r + 1.0;
                // SAFETY: `engine` Direct2D factory/stroke and `dc` are valid COM objects in an active draw session.
                unsafe {
                    draw_ring_gauge(
                        &engine.d2d_factory,
                        dc,
                        &engine.round_stroke,
                        rcx,
                        cy,
                        ring_r,
                        2.2,
                        entry.used_ratio,
                        tone_for(entry.used_ratio),
                        is_dark,
                        ink,
                    )?;
                }
                let tx = rcx + ring_r + 5.0;
                let tr = (x + slot_w).max(tx + 20.0);
                draw_text(
                    &entry.letter,
                    &tag_fmt,
                    rect(tx, cy - 10.5, tr, cy),
                    s_brush,
                );
                let text = if mini || shown > 1 {
                    &entry.compact_text
                } else {
                    &entry.metric_text
                };
                draw_text(text, &val_l_fmt, rect(tx, cy - 1.5, tr, cy + 11.5), p_brush);
            }
        }
        StorageAppearance::CompactBadge => {
            let primary = &source[0];
            let primary_tone = tone_for(primary.used_ratio);
            let mut x = pad_x;
            draw_glyph(
                "\u{EDA2}",
                rect(x, cy - 7.0, x + 14.0, cy + 7.0),
                12.5,
                primary_tone,
                0.96,
            )?;
            x += 18.0;
            let max_x = width_dips - pad_x;
            let shown = if mini { 1 } else { source.len().min(3) };
            for (i, entry) in source.iter().take(shown).enumerate() {
                if x >= max_x - 24.0 {
                    break;
                }
                if i > 0 {
                    // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
                    unsafe { draw_inline_dot(dc, x + 2.0, cy, is_dark, ink)? };
                    x += 8.0;
                }
                let lbl_w = measure_text_w(&entry.letter, fmt_10_l) + 2.0;
                draw_text(
                    &entry.letter,
                    fmt_10_l,
                    rect(x, 0.0, (x + lbl_w).min(max_x), height_dips),
                    s_brush,
                );
                x += lbl_w + 1.5;
                let text = if mini || shown > 1 {
                    &entry.compact_text
                } else {
                    &entry.metric_text
                };
                let val_w = measure_text_w(text, fmt_11_b_l) + 2.0;
                draw_text(
                    text,
                    fmt_11_b_l,
                    rect(x, 0.0, (x + val_w).min(max_x), height_dips),
                    p_brush,
                );
                x += val_w + 4.0;
            }
        }
        StorageAppearance::SplitRatio => {
            let shown = if mini { 1 } else { source.len().min(2) };
            let gap = 8.0_f32;
            let avail_w = (width_dips - pad_x * 2.0).max(24.0);
            let slot_w =
                ((avail_w - gap * (shown.saturating_sub(1) as f32)) / shown as f32).max(58.0);
            let bar_h = (height_dips - 14.0).clamp(14.0, 20.0);
            let sub_fmt = engine.cached_text_format(9.5, false, 1)?;
            for (i, entry) in source.iter().take(shown).enumerate() {
                let x = pad_x + i as f32 * (slot_w + gap);
                let tone = tone_for(entry.used_ratio);
                // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
                let tone_b = unsafe {
                    dc.CreateSolidColorBrush(&ink.rgba(tone.0, tone.1, tone.2, 0.98), None)?
                };
                // SAFETY: `dc` and `tone_b` are live Direct2D COM objects on the active render target.
                unsafe {
                    dc.FillRoundedRectangle(
                        &rrect(x, cy - bar_h * 0.5, x + 3.0, cy + bar_h * 0.5, 1.5),
                        &tone_b,
                    );
                }
                let tx = x + 7.5;
                let tr = (x + slot_w).max(tx + 24.0);
                let letter_w = measure_text_w(&entry.letter, &val_l_fmt) + 3.0;
                draw_text(
                    &entry.letter,
                    &val_l_fmt,
                    rect(tx, cy - 11.0, (tx + letter_w).min(tr), cy + 1.0),
                    p_brush,
                );
                let pct = crate::widgets::format_percent((entry.used_ratio * 100.0).round() as u32);
                let pct_text = opentaskbar_core::i18n::t_fmt("StorageUsedValue", &[&pct]);
                draw_text(
                    &pct_text,
                    &sub_fmt,
                    rect((tx + letter_w + 2.0).min(tr), cy - 10.5, tr, cy + 1.0),
                    &tone_b,
                );
                draw_text(
                    &entry.pair_text,
                    &sub_fmt,
                    rect(tx, cy - 0.5, tr, cy + 11.5),
                    s_brush,
                );
            }
        }
        StorageAppearance::MultiStrip => {
            let list = if all_entries.is_empty() {
                source
            } else {
                all_entries
            };
            let shown = list.len().min(3);
            let gap = 7.0_f32;
            let avail_w = (width_dips - pad_x * 2.0).max(24.0);
            let slot_w =
                ((avail_w - gap * (shown.saturating_sub(1) as f32)) / shown as f32).max(28.0);
            let track_w = 4.5_f32;
            let track_h = (height_dips - 14.0).clamp(14.0, 20.0);
            let track_top = cy - track_h * 0.5;
            for (i, entry) in list.iter().take(shown).enumerate() {
                let x = pad_x + i as f32 * (slot_w + gap);
                // SAFETY: `dc` and `tr_brush` are live Direct2D COM objects on the active render target.
                unsafe {
                    dc.FillRoundedRectangle(
                        &rrect(x, track_top, x + track_w, track_top + track_h, 2.2),
                        tr_brush,
                    );
                }
                let fill_h = (track_h * entry.used_ratio.clamp(0.0, 1.0)).max(2.0);
                let tone = tone_for(entry.used_ratio);
                let alpha = if entry.focused { 0.98 } else { 0.55 };
                // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
                unsafe {
                    let fill_b =
                        dc.CreateSolidColorBrush(&ink.rgba(tone.0, tone.1, tone.2, alpha), None)?;
                    dc.FillRoundedRectangle(
                        &rrect(
                            x,
                            track_top + track_h - fill_h,
                            x + track_w,
                            track_top + track_h,
                            2.2,
                        ),
                        &fill_b,
                    );
                }
                let tx = x + track_w + 4.5;
                let tr = (x + slot_w).max(tx + 16.0);
                draw_text(
                    &entry.letter,
                    &tag_fmt,
                    rect(tx, cy - 10.5, tr, cy),
                    if entry.focused { p_brush } else { s_brush },
                );
                let text = if mini {
                    crate::widgets::format_percent((entry.used_ratio * 100.0).round() as u32)
                } else {
                    entry.compact_text.clone()
                };
                draw_text(
                    &text,
                    &val_l_fmt,
                    rect(tx, cy - 1.5, tr, cy + 11.5),
                    if entry.focused { p_brush } else { s_brush },
                );
            }
        }
        StorageAppearance::FillCapsule => {
            let primary = &source[0];
            let tone = tone_for(primary.used_ratio);
            // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
            unsafe {
                draw_capsule_fill(
                    dc,
                    width_dips,
                    height_dips,
                    card_radius,
                    primary.used_ratio,
                    tone,
                    is_dark,
                    ink,
                )?;
            }
            let mut x = pad_x;
            draw_glyph(
                "\u{EDA2}",
                rect(x, cy - 7.0, x + 14.0, cy + 7.0),
                12.5,
                tone,
                0.96,
            )?;
            x += 17.0;
            let lbl_w = measure_text_w(&primary.letter, fmt_10_l) + 2.0;
            draw_text(
                &primary.letter,
                fmt_10_l,
                rect(x, 0.0, x + lbl_w, height_dips),
                s_brush,
            );
            x += lbl_w + 2.0;

            let right_note = if show_all_drives && !mini {
                opentaskbar_core::i18n::t_fmt("StorageDriveCount", &[&source.len().to_string()])
            } else {
                crate::widgets::format_percent((primary.used_ratio * 100.0).round() as u32)
            };
            let right_fmt = engine.cached_text_format(9.5, true, 2)?;
            let right_w = measure_text_w(&right_note, &right_fmt) + 4.0;
            let right_l = (width_dips - pad_x - right_w).max(x + 20.0);
            let main_text = if mini {
                &primary.compact_text
            } else {
                &primary.metric_text
            };
            draw_text(
                main_text,
                fmt_11_b_l,
                rect(x, 0.0, right_l - 4.0, height_dips),
                p_brush,
            );
            // SAFETY: `dc` is a valid Direct2D render target inside an active draw session.
            let tone_b =
                unsafe { dc.CreateSolidColorBrush(&ink.rgba(tone.0, tone.1, tone.2, 0.96), None)? };
            draw_text(
                &right_note,
                &right_fmt,
                rect(right_l, 0.0, width_dips - pad_x, height_dips),
                if show_all_drives && !mini {
                    s_brush
                } else {
                    &tone_b
                },
            );
        }
        StorageAppearance::Original | StorageAppearance::Unknown => {}
    }

    Ok(())
}
