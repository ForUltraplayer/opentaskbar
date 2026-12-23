//! Direct2D rendering for the six opt-in Weather widget appearances.
//!
//! [`WeatherAppearance::Original`] stays untouched in `paint.rs`. This module
//! renders only the six redesigned appearances (`Classic`, `Range`, `Pill`,
//! `Metrics`, `Hourly`, `Compact`) using cached DirectComposition surfaces with
//! zero per-frame animations and zero extra telemetry queries.
#![allow(
    clippy::borrow_as_ptr,
    clippy::too_many_arguments,
    clippy::undocumented_unsafe_blocks
)]

use opentaskbar_core::settings::WeatherAppearance;
use opentaskbar_ui::weather_style::{
    WeatherChipStyleData, classic_lines, compact_sub_label, metrics_sub_label, pill_parts,
    secondary_text,
};
use opentaskbar_widgets::telemetry::WeatherKind;
use windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush;

use crate::dock::dcomp::*;

fn weather_theme_rgb(kind: WeatherKind, is_dark: bool) -> Rgb {
    match (kind, is_dark) {
        (WeatherKind::Clear, true) => (0xf5, 0xb9, 0x42),
        (WeatherKind::Clear, false) => (0xd9, 0x8b, 0x06),
        (WeatherKind::Cloudy, true) => (0x9a, 0xb4, 0xd0),
        (WeatherKind::Cloudy, false) => (0x4d, 0x6f, 0x94),
        (WeatherKind::Rain, true) => (0x4e, 0xa3, 0xff),
        (WeatherKind::Rain, false) => (0x1a, 0x73, 0xe8),
        (WeatherKind::Snow, true) => (0x8b, 0xe0, 0xff),
        (WeatherKind::Snow, false) => (0x08, 0x86, 0xb8),
        (WeatherKind::Storm, true) => (0xb4, 0x8c, 0xff),
        (WeatherKind::Storm, false) => (0x6d, 0x44, 0xd9),
    }
}

/// Draws a tiny crisp droplet mark (used by `Metrics` humidity row).
unsafe fn draw_drop_icon(
    dc: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    size: f32,
    is_dark: bool,
    tone: super::ChipTone,
) -> Result<()> {
    let rgb = if is_dark {
        (0x4e, 0xa3, 0xff)
    } else {
        (0x1a, 0x73, 0xe8)
    };
    let brush = unsafe { dc.CreateSolidColorBrush(&tone.rgba(rgb.0, rgb.1, rgb.2, 0.95), None)? };
    let r = (size * 0.28).max(1.8);
    let top_y = cy - size * 0.38;
    let bot_y = cy + size * 0.14;
    unsafe {
        dc.DrawEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: bot_y },
                radiusX: r,
                radiusY: r,
            },
            &brush,
            1.15,
            None,
        );
        dc.DrawLine(
            Vector2 { X: cx, Y: top_y },
            Vector2 {
                X: cx - r * 0.78,
                Y: bot_y - r * 0.25,
            },
            &brush,
            1.15,
            None,
        );
        dc.DrawLine(
            Vector2 { X: cx, Y: top_y },
            Vector2 {
                X: cx + r * 0.78,
                Y: bot_y - r * 0.25,
            },
            &brush,
            1.15,
            None,
        );
    }
    Ok(())
}

/// Draws a tiny crisp 3-line wind mark (used by `Metrics` wind row).
unsafe fn draw_wind_icon(
    dc: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    size: f32,
    is_dark: bool,
    tone: super::ChipTone,
) -> Result<()> {
    let rgb = if is_dark {
        (0x9a, 0xb4, 0xd0)
    } else {
        (0x4d, 0x6f, 0x94)
    };
    let brush = unsafe { dc.CreateSolidColorBrush(&tone.rgba(rgb.0, rgb.1, rgb.2, 0.95), None)? };
    let left = cx - size * 0.42;
    let y1 = cy - size * 0.24;
    let y2 = cy;
    let y3 = cy + size * 0.24;
    unsafe {
        dc.DrawLine(
            Vector2 { X: left, Y: y1 },
            Vector2 {
                X: left + size * 0.62,
                Y: y1,
            },
            &brush,
            1.15,
            None,
        );
        dc.DrawLine(
            Vector2 { X: left, Y: y2 },
            Vector2 {
                X: left + size * 0.84,
                Y: y2,
            },
            &brush,
            1.15,
            None,
        );
        dc.DrawLine(
            Vector2 { X: left, Y: y3 },
            Vector2 {
                X: left + size * 0.48,
                Y: y3,
            },
            &brush,
            1.15,
            None,
        );
    }
    Ok(())
}

/// Paints one of the six opt-in Weather appearances onto `dc`.
pub(crate) unsafe fn paint_weather_styled_chip(
    dc: &ID2D1RenderTarget,
    style: &WeatherChipStyleData,
    kind: WeatherKind,
    glyph: &str,
    temp: &str,
    place: &str,
    condition: &str,
    width_dips: f32,
    height_dips: f32,
    is_dark: bool,
    tone: super::ChipTone,
    p_brush: &ID2D1SolidColorBrush,
    s_brush: &ID2D1SolidColorBrush,
    tr_brush: &ID2D1SolidColorBrush,
    fmt_15_b_l: &IDWriteTextFormat,
    fmt_13_b_l: &IDWriteTextFormat,
    fmt_11_b_l: &IDWriteTextFormat,
    fmt_11_l: &IDWriteTextFormat,
    fmt_10_b_l: &IDWriteTextFormat,
    fmt_10_l: &IDWriteTextFormat,
    fmt_10_b_c: &IDWriteTextFormat,
    fmt_10_c: &IDWriteTextFormat,
    fmt_9_l: &IDWriteTextFormat,
    draw_glyph: &impl Fn(&str, D2D_RECT_F, f32, Rgb, f32) -> Result<()>,
    draw_vdiv: &impl Fn(f32, f32),
    measure_text_w: &impl Fn(&str, &IDWriteTextFormat) -> f32,
    draw_text: &impl Fn(&str, &IDWriteTextFormat, D2D_RECT_F, &ID2D1SolidColorBrush),
) -> Result<()> {
    let cy = height_dips * 0.5;
    let mini = style.mini;
    let pad_x = if mini { 7.0 } else { 10.0 };
    let gap = if mini { 5.0 } else { 8.0 };
    let icon_sz = if mini { 14.0 } else { 18.0 };
    let accent = tone.rgb(weather_theme_rgb(kind, is_dark));
    let soft_alpha = if is_dark { 0.16 } else { 0.13 };
    let border_alpha = if is_dark { 0.36 } else { 0.32 };

    match style.appearance.resolved() {
        WeatherAppearance::Classic => {
            let temp_fmt = if mini { fmt_11_b_l } else { fmt_15_b_l };
            let temp_w = measure_text_w(temp, temp_fmt).max(if mini { 24.0 } else { 30.0 });
            let (l1, l2) = classic_lines(place, condition, style);
            let has_stack = !l1.is_empty() || !l2.is_empty();
            let icon_l = if has_stack {
                pad_x
            } else {
                ((width_dips - icon_sz - gap - temp_w) * 0.5).max(pad_x)
            };
            draw_glyph(
                glyph,
                rect(
                    icon_l,
                    cy - icon_sz * 0.5,
                    icon_l + icon_sz,
                    cy + icon_sz * 0.5,
                ),
                icon_sz,
                accent,
                0.98,
            )?;
            let temp_l = icon_l + icon_sz + gap;
            let temp_r = if has_stack {
                (temp_l + temp_w + 2.0).min(width_dips - pad_x)
            } else {
                width_dips - pad_x
            };
            draw_text(
                temp,
                temp_fmt,
                rect(temp_l, 0.0, temp_r, height_dips),
                p_brush,
            );
            if has_stack {
                let sx = temp_r + gap * 0.75;
                let sr = (width_dips - pad_x).max(sx + 10.0);
                if l2.is_empty() {
                    let line_fmt = if mini { fmt_9_l } else { fmt_11_b_l };
                    draw_text(&l1, line_fmt, rect(sx, 0.0, sr, height_dips), p_brush);
                } else {
                    draw_text(
                        &l1,
                        fmt_11_b_l,
                        rect(sx, (cy - 13.0).max(2.0), sr, cy + 1.0),
                        p_brush,
                    );
                    draw_text(
                        &l2,
                        fmt_10_l,
                        rect(sx, cy - 0.5, sr, (cy + 13.0).min(height_dips - 2.0)),
                        s_brush,
                    );
                }
            }
        }
        WeatherAppearance::Range => {
            let temp_fmt = if mini { fmt_11_b_l } else { fmt_13_b_l };
            let temp_txt = &style.temp_short;
            let temp_w = measure_text_w(temp_txt, temp_fmt).max(if mini { 18.0 } else { 24.0 });
            draw_glyph(
                glyph,
                rect(
                    pad_x,
                    cy - icon_sz * 0.5,
                    pad_x + icon_sz,
                    cy + icon_sz * 0.5,
                ),
                icon_sz,
                accent,
                0.98,
            )?;
            let temp_l = pad_x + icon_sz + gap * 0.8;
            let temp_r = (temp_l + temp_w + 2.0).min(width_dips - 56.0);
            draw_text(
                temp_txt,
                temp_fmt,
                rect(temp_l, 0.0, temp_r, height_dips),
                p_brush,
            );

            let box_l = temp_r + gap * 0.8;
            let box_r = (width_dips - pad_x).max(box_l + 44.0);
            let box_w = (box_r - box_l).max(24.0);
            let meta = if mini {
                String::new()
            } else {
                secondary_text(place, condition, style, false)
            };
            let has_meta = !meta.is_empty();
            let labels_top = if mini {
                (cy - 11.0).max(2.0)
            } else if has_meta {
                (cy - 15.5).max(2.0)
            } else {
                (cy - 12.0).max(2.0)
            };
            let labels_h = if mini { 10.0 } else { 12.0 };
            let lo_txt = style.lo_label.as_deref().unwrap_or("—");
            let hi_txt = style.hi_label.as_deref().unwrap_or("—");
            let lo_fmt = if mini { fmt_9_l } else { fmt_10_l };
            let hi_w = measure_text_w(hi_txt, fmt_10_b_l).min(box_w * 0.5);
            draw_text(
                lo_txt,
                lo_fmt,
                rect(box_l, labels_top, box_r - hi_w - 4.0, labels_top + labels_h),
                s_brush,
            );
            draw_text(
                hi_txt,
                fmt_10_b_l,
                rect(
                    (box_r - hi_w - 2.0).max(box_l),
                    labels_top,
                    box_r,
                    labels_top + labels_h,
                ),
                p_brush,
            );

            let track_h = if mini { 3.0 } else { 4.0 };
            let track_y = labels_top + labels_h + if mini { 3.0 } else { 3.5 };
            let track_r = track_h * 0.5;
            unsafe {
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(box_l, track_y, box_r, track_y + track_h),
                        radiusX: track_r,
                        radiusY: track_r,
                    },
                    tr_brush,
                );
                if let Some(ratio) = style.range_ratio() {
                    let fill_w = (box_w * ratio).clamp(track_h, box_w);
                    let fill_b = dc.CreateSolidColorBrush(
                        &tone.rgba(accent.0, accent.1, accent.2, 0.94),
                        None,
                    )?;
                    dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(box_l, track_y, box_l + fill_w, track_y + track_h),
                            radiusX: track_r,
                            radiusY: track_r,
                        },
                        &fill_b,
                    );
                    let dot_x = (box_l + box_w * ratio).clamp(box_l + 3.0, box_r - 3.0);
                    let dot_y = track_y + track_h * 0.5;
                    let dot_r = if mini { 2.5 } else { 3.5 };
                    let dot_fill = dc.CreateSolidColorBrush(
                        &if is_dark {
                            tone.rgba(0xff, 0xff, 0xff, 1.0)
                        } else {
                            tone.rgba(0x18, 0x18, 0x1c, 1.0)
                        },
                        None,
                    )?;
                    let (r, g, b) = tone.on_ink(if is_dark {
                        (0x14, 0x14, 0x17)
                    } else {
                        (0xff, 0xff, 0xff)
                    });
                    let dot_stroke = dc.CreateSolidColorBrush(&color_rgba(r, g, b, 1.0), None)?;
                    let ellipse = D2D1_ELLIPSE {
                        point: Vector2 { X: dot_x, Y: dot_y },
                        radiusX: dot_r,
                        radiusY: dot_r,
                    };
                    dc.FillEllipse(&ellipse, &dot_fill);
                    dc.DrawEllipse(&ellipse, &dot_stroke, if mini { 1.0 } else { 1.3 }, None);
                }
            }

            if has_meta {
                let meta_t = track_y + track_h + 2.0;
                draw_text(
                    &meta,
                    fmt_9_l,
                    rect(box_l, meta_t, box_r, (meta_t + 11.5).min(height_dips - 1.0)),
                    s_brush,
                );
            }
        }
        WeatherAppearance::Pill => {
            let pill_h = (if mini { 22.0_f32 } else { 28.0_f32 })
                .min(height_dips - 4.0)
                .max(18.0);
            let pill_t = cy - pill_h * 0.5;
            let pill_l = if mini { 4.0 } else { 6.0 };
            let pill_r = (width_dips - pill_l).max(pill_l + 32.0);
            let pill_rad = pill_h * 0.5;
            let inner_gap = if mini { 4.0 } else { 7.0 };

            unsafe {
                let bg_b = dc.CreateSolidColorBrush(
                    &tone.rgba(accent.0, accent.1, accent.2, soft_alpha),
                    None,
                )?;
                let bd_b = dc.CreateSolidColorBrush(
                    &tone.rim(accent.0, accent.1, accent.2, border_alpha),
                    None,
                )?;
                let rr = D2D1_ROUNDED_RECT {
                    rect: rect(pill_l, pill_t, pill_r, pill_t + pill_h),
                    radiusX: pill_rad,
                    radiusY: pill_rad,
                };
                dc.FillRoundedRectangle(&rr, &bg_b);
                dc.DrawRoundedRectangle(&rr, &bd_b, 1.0, None);
            }

            let mut x = pill_l + if mini { 6.0 } else { 9.0 };
            let g_sz = if mini { 12.5 } else { 16.0 };
            draw_glyph(
                glyph,
                rect(x, cy - g_sz * 0.5, x + g_sz, cy + g_sz * 0.5),
                g_sz,
                accent,
                0.98,
            )?;
            x += g_sz + inner_gap;

            let temp_fmt = if mini { fmt_10_b_l } else { fmt_13_b_l };
            let temp_w = measure_text_w(temp, temp_fmt).max(if mini { 22.0 } else { 28.0 });
            draw_text(
                temp,
                temp_fmt,
                rect(
                    x,
                    pill_t,
                    (x + temp_w + 2.0).min(pill_r - 6.0),
                    pill_t + pill_h,
                ),
                p_brush,
            );
            x += temp_w + inner_gap;

            let (cond, tag) = pill_parts(place, condition, style);
            let tag_pad_x = 6.0;
            let max_tag_w = (if mini { 54.0 } else { 84.0 }) + tag_pad_x * 2.0;
            let tag_w = if tag.is_empty() {
                0.0
            } else {
                let avail_for_tag = if cond.is_empty() {
                    (pill_r - x - 8.0).max(0.0)
                } else {
                    (pill_r - x - inner_gap - 30.0).max(0.0)
                };
                (measure_text_w(&tag, fmt_10_b_c) + tag_pad_x * 2.0)
                    .min(max_tag_w)
                    .min(avail_for_tag)
            };
            let cond_r = if tag_w > 12.0 {
                (pill_r - tag_w - inner_gap - 6.0).max(x)
            } else {
                (pill_r - 8.0).max(x)
            };
            if !cond.is_empty() && cond_r > x + 8.0 {
                let cond_fmt = if mini { fmt_9_l } else { fmt_11_l };
                draw_text(
                    &cond,
                    cond_fmt,
                    rect(x, pill_t, cond_r, pill_t + pill_h),
                    p_brush,
                );
            }
            if tag_w > 12.0 {
                let tag_h = (pill_h - 8.0).max(14.0);
                let tag_t = cy - tag_h * 0.5;
                let tag_r = pill_r - 6.0;
                let tag_l = (tag_r - tag_w).max(x + 2.0);
                unsafe {
                    let tag_bg = dc.CreateSolidColorBrush(
                        &if is_dark {
                            tone.rgba(0x00, 0x00, 0x00, 0.28)
                        } else {
                            tone.rgba(0x00, 0x00, 0x00, 0.08)
                        },
                        None,
                    )?;
                    dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(tag_l, tag_t, tag_r, tag_t + tag_h),
                            radiusX: tag_h * 0.5,
                            radiusY: tag_h * 0.5,
                        },
                        &tag_bg,
                    );
                }
                let text_inset = tag_pad_x * 0.5;
                draw_text(
                    &tag,
                    fmt_10_b_c,
                    rect(
                        tag_l + text_inset,
                        tag_t,
                        (tag_r - text_inset).max(tag_l + text_inset + 4.0),
                        tag_t + tag_h,
                    ),
                    p_brush,
                );
            }
        }
        WeatherAppearance::Metrics => {
            let temp_fmt = if mini { fmt_11_b_l } else { fmt_13_b_l };
            let sub = metrics_sub_label(place, style);
            let temp_w = measure_text_w(temp, temp_fmt).max(if mini { 22.0 } else { 28.0 });
            let sub_w = if sub.is_empty() {
                0.0
            } else {
                measure_text_w(&sub, fmt_9_l).min(if mini { 52.0 } else { 80.0 })
            };
            let left_col_w = temp_w.max(sub_w);
            draw_glyph(
                glyph,
                rect(
                    pad_x,
                    cy - icon_sz * 0.5,
                    pad_x + icon_sz,
                    cy + icon_sz * 0.5,
                ),
                icon_sz,
                accent,
                0.98,
            )?;
            let col_l = pad_x + icon_sz + gap * 0.7;
            let col_r = (col_l + left_col_w + 2.0).min(width_dips * 0.58);
            if sub.is_empty() {
                draw_text(
                    temp,
                    temp_fmt,
                    rect(col_l, 0.0, col_r, height_dips),
                    p_brush,
                );
            } else {
                draw_text(
                    temp,
                    temp_fmt,
                    rect(col_l, (cy - 13.0).max(2.0), col_r, cy + 1.5),
                    p_brush,
                );
                draw_text(
                    &sub,
                    fmt_9_l,
                    rect(col_l, cy, col_r, (cy + 12.5).min(height_dips - 2.0)),
                    s_brush,
                );
            }

            let div_x = col_r + if mini { 4.0 } else { 6.0 };
            draw_vdiv(div_x, if mini { 13.0 } else { 19.0 });

            let m_l = div_x + if mini { 5.0 } else { 7.0 };
            let m_r = (width_dips - pad_x).max(m_l + 20.0);
            let m_icon_sz = if mini { 8.5 } else { 10.5 };
            let row1_cy = cy - if mini { 5.5 } else { 6.5 };
            let row2_cy = cy + if mini { 5.5 } else { 6.5 };
            unsafe {
                draw_drop_icon(dc, m_l + m_icon_sz * 0.5, row1_cy, m_icon_sz, is_dark, tone)?;
                draw_wind_icon(dc, m_l + m_icon_sz * 0.5, row2_cy, m_icon_sz, is_dark, tone)?;
            }
            let text_l = m_l + m_icon_sz + 3.5;
            let m_fmt = if mini { fmt_9_l } else { fmt_10_b_l };
            let hum_txt = style.humidity.as_deref().unwrap_or("—");
            let wind_txt = style.wind.as_deref().unwrap_or("—");
            draw_text(
                hum_txt,
                m_fmt,
                rect(text_l, (row1_cy - 6.5).max(1.0), m_r, row1_cy + 6.5),
                p_brush,
            );
            draw_text(
                wind_txt,
                m_fmt,
                rect(
                    text_l,
                    row2_cy - 6.5,
                    m_r,
                    (row2_cy + 6.5).min(height_dips - 1.0),
                ),
                p_brush,
            );
        }
        WeatherAppearance::Hourly => {
            let temp_fmt = if mini { fmt_11_b_l } else { fmt_13_b_l };
            let temp_txt = &style.temp_short;
            let extra = if mini {
                String::new()
            } else {
                secondary_text(place, condition, style, true)
            };
            let temp_w = measure_text_w(temp_txt, temp_fmt).max(if mini { 18.0 } else { 24.0 });
            let extra_w = if extra.is_empty() {
                0.0
            } else {
                measure_text_w(&extra, fmt_10_l).min(74.0)
            };
            let now_col_w = temp_w.max(extra_w);

            draw_glyph(
                glyph,
                rect(
                    pad_x,
                    cy - icon_sz * 0.5,
                    pad_x + icon_sz,
                    cy + icon_sz * 0.5,
                ),
                icon_sz,
                accent,
                0.98,
            )?;
            let now_l = pad_x + icon_sz + gap * 0.65;
            let max_slots = if mini { 2 } else { 3 };
            let slot_count = style.hourly.len().min(max_slots).max(1);
            let slot_w = if mini { 26.0 } else { 31.0 };
            let slot_gap = if mini { 3.0 } else { 5.0 };
            let strip_w = slot_count as f32 * slot_w + (slot_count - 1) as f32 * slot_gap;
            let strip_l = (width_dips - pad_x - strip_w).max(now_l + 22.0);
            let now_r = (now_l + now_col_w + 2.0).min(strip_l - 4.0);

            if extra.is_empty() {
                draw_text(
                    temp_txt,
                    temp_fmt,
                    rect(now_l, 0.0, now_r, height_dips),
                    p_brush,
                );
            } else {
                draw_text(
                    temp_txt,
                    temp_fmt,
                    rect(now_l, (cy - 13.0).max(2.0), now_r, cy + 1.5),
                    p_brush,
                );
                draw_text(
                    &extra,
                    fmt_10_l,
                    rect(now_l, cy, now_r, (cy + 12.5).min(height_dips - 2.0)),
                    s_brush,
                );
            }

            let slot_h = (height_dips - if mini { 6.0 } else { 8.0 }).clamp(20.0, 29.0);
            let slot_t = cy - slot_h * 0.5;
            let slot_rad = if mini { 4.0 } else { 5.0 };
            unsafe {
                let slot_bg = dc.CreateSolidColorBrush(
                    &if is_dark {
                        tone.rgba(0xff, 0xff, 0xff, 0.05)
                    } else {
                        tone.rgba(0x00, 0x00, 0x00, 0.04)
                    },
                    None,
                )?;
                let slot_bd = dc.CreateSolidColorBrush(
                    &if is_dark {
                        tone.rim(0xff, 0xff, 0xff, 0.08)
                    } else {
                        tone.rim(0x00, 0x00, 0x00, 0.08)
                    },
                    None,
                )?;
                if style.hourly.is_empty() {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: rect(strip_l, slot_t, strip_l + slot_w, slot_t + slot_h),
                        radiusX: slot_rad,
                        radiusY: slot_rad,
                    };
                    dc.FillRoundedRectangle(&rr, &slot_bg);
                    dc.DrawRoundedRectangle(&rr, &slot_bd, 1.0, None);
                    draw_text("—", fmt_10_c, rr.rect, s_brush);
                } else {
                    for (idx, pt) in style.hourly.iter().take(max_slots).enumerate() {
                        let sl = strip_l + idx as f32 * (slot_w + slot_gap);
                        let sr = sl + slot_w;
                        let rr = D2D1_ROUNDED_RECT {
                            rect: rect(sl, slot_t, sr, slot_t + slot_h),
                            radiusX: slot_rad,
                            radiusY: slot_rad,
                        };
                        dc.FillRoundedRectangle(&rr, &slot_bg);
                        dc.DrawRoundedRectangle(&rr, &slot_bd, 1.0, None);
                        let mid = slot_t + slot_h * 0.48;
                        draw_text(&pt.hour, fmt_10_c, rect(sl, slot_t + 1.0, sr, mid), s_brush);
                        draw_text(
                            &pt.temp,
                            fmt_10_b_c,
                            rect(sl, mid - 1.0, sr, slot_t + slot_h - 1.0),
                            p_brush,
                        );
                    }
                }
            }
        }
        WeatherAppearance::Compact => {
            let orb_sz = (if mini { 20.0_f32 } else { 26.0_f32 })
                .min(height_dips - 4.0)
                .max(16.0);
            let orb_r = orb_sz * 0.5;
            let orb_cx = pad_x + orb_r;
            let ellipse = D2D1_ELLIPSE {
                point: Vector2 { X: orb_cx, Y: cy },
                radiusX: orb_r,
                radiusY: orb_r,
            };
            unsafe {
                let bg_b = dc.CreateSolidColorBrush(
                    &tone.rgba(accent.0, accent.1, accent.2, soft_alpha),
                    None,
                )?;
                let bd_b = dc.CreateSolidColorBrush(
                    &tone.rim(accent.0, accent.1, accent.2, border_alpha),
                    None,
                )?;
                dc.FillEllipse(&ellipse, &bg_b);
                dc.DrawEllipse(&ellipse, &bd_b, 1.0, None);
            }
            let g_sz = if mini { 11.5 } else { 14.5 };
            draw_glyph(
                glyph,
                rect(
                    orb_cx - g_sz * 0.5,
                    cy - g_sz * 0.5,
                    orb_cx + g_sz * 0.5,
                    cy + g_sz * 0.5,
                ),
                g_sz,
                accent,
                0.98,
            )?;

            let text_l = pad_x + orb_sz + gap * 0.85;
            let text_r = (width_dips - pad_x).max(text_l + 18.0);
            let temp_fmt = if mini { fmt_11_b_l } else { fmt_13_b_l };
            let sub = compact_sub_label(place, style);
            if sub.is_empty() {
                draw_text(
                    temp,
                    temp_fmt,
                    rect(text_l, 0.0, text_r, height_dips),
                    p_brush,
                );
            } else {
                draw_text(
                    temp,
                    temp_fmt,
                    rect(text_l, (cy - 13.0).max(2.0), text_r, cy + 1.5),
                    p_brush,
                );
                draw_text(
                    &sub,
                    fmt_9_l,
                    rect(text_l, cy, text_r, (cy + 12.5).min(height_dips - 2.0)),
                    s_brush,
                );
            }
        }
        WeatherAppearance::Original | WeatherAppearance::Unknown => {}
    }

    Ok(())
}
