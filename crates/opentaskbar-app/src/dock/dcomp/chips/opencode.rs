//! Direct2D chip painter for the 6 OpenCode usage appearances (`Bars`, `Focus`,
//! `Rings`, `Columns`, `Capsules`, `Reset`).
//!
//! All layouts render onto static cached DComp surfaces with zero continuous animations
//! and zero extra telemetry queries.

#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]

use opentaskbar_core::settings::OpenCodeAppearance;
use windows::Win32::Graphics::Direct2D::{D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, ID2D1SolidColorBrush};
use windows::Win32::Graphics::DirectWrite::{DWRITE_TEXT_RANGE, IDWriteTypography};

use crate::dock::dcomp::*;

/// Column tuple shared with `WidgetChipSpec::AiOpenCode`.
pub(super) type OpenCodeChipColumn = (String, String, Option<f32>, Rgb, String);

/// Pure column width helper for N-column OpenCode bar/capsule/ring layouts.
#[must_use]
pub(crate) fn opencode_slot_width(
    width_dips: f32,
    start_x: f32,
    right_pad: f32,
    count: usize,
    gap: f32,
) -> f32 {
    let n = count.max(1) as f32;
    let total_gap = gap * (n - 1.0);
    ((width_dips - start_x - right_pad - total_gap) / n).max(1.0)
}

/// Number of non-primary periods that actually carry a reading (Focus `+N` badge).
#[must_use]
pub(crate) fn opencode_extra_period_count(columns: &[OpenCodeChipColumn]) -> usize {
    columns
        .iter()
        .skip(1)
        .filter(|(_, _, used, _, _)| used.is_some())
        .count()
}

/// Non-primary periods that carry a reading (up to 2) for the `Reset` summary rows.
#[must_use]
pub(crate) fn opencode_reset_extra_columns(
    columns: &[OpenCodeChipColumn],
) -> Vec<&OpenCodeChipColumn> {
    columns
        .iter()
        .skip(1)
        .filter(|(_, _, used, _, _)| used.is_some())
        .take(2)
        .collect()
}

/// Compact ring center text when a 4-character percentage like `"100%"` / `"%100"`
/// does not fit inside the ring stroke even at the smaller font size.
#[must_use]
pub(crate) fn opencode_ring_inner_text(text: &str, fits_full: bool) -> &str {
    if fits_full {
        text
    } else {
        let trimmed = text.trim_matches('%').trim();
        if trimmed.is_empty() { text } else { trimmed }
    }
}

impl DcompEngine {
    /// Paints any of the 6 OpenCode usage appearances inside the chip body.
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn paint_opencode_chip(
        &self,
        dc: &ID2D1RenderTarget,
        columns: &[OpenCodeChipColumn],
        appearance: OpenCodeAppearance,
        show_reset: bool,
        compact: bool,
        width_dips: f32,
        height_dips: f32,
        is_dark: bool,
        tone: super::ChipTone,
        p_brush: &ID2D1SolidColorBrush,
        s_brush: &ID2D1SolidColorBrush,
        tr_brush: &ID2D1SolidColorBrush,
        div_brush: &ID2D1SolidColorBrush,
        tnum_typo: &IDWriteTypography,
    ) -> Result<()> {
        let cy = height_dips * 0.5;
        // The original look follows the reading direction like every other card.
        let dir = match appearance.resolved() {
            OpenCodeAppearance::Bars | OpenCodeAppearance::Unknown => {
                opentaskbar_ui::direction::direction()
            }
            _ => opentaskbar_ui::direction::Direction::Ltr,
        };
        let mspan =
            |l: f32, r: f32| opentaskbar_ui::direction::mirror_span(dir, 0.0, width_dips, l, r);
        let mrect = |l: f32, t: f32, r: f32, b: f32| {
            let (l, r) = mspan(l, r);
            rect(l, t, r, b)
        };
        let brand_col = tone.rgb(crate::widgets::ai_provider_color_for_theme(
            "aiusage_opencode",
            is_dark,
        ));
        // `unsafe_op_in_unsafe_fn` is denied workspace-wide: unsafe calls need a block.
        unsafe {
            design::brand_paths::draw_brand_logo(
                &self.d2d_factory,
                dc,
                "aiusage_opencode",
                mrect(10.0, cy - 8.0, 26.0, cy + 8.0),
                brand_col,
                0.98,
            )?;
        }
        let div_top = cy - 9.0;
        unsafe {
            dc.FillRectangle(&mrect(32.0, div_top, 33.0, div_top + 18.0), div_brush);
        }

        let fmt_12_b_l = self.cached_text_format(design::fonts::scaled_size(12.0), true, 1)?;
        let fmt_12_b_r = self.cached_text_format(design::fonts::scaled_size(12.0), true, 2)?;
        let fmt_11_b_r = self.cached_text_format(design::fonts::scaled_size(11.0), true, 2)?;
        let fmt_10_b_l = self.cached_text_format(design::fonts::scaled_size(10.0), true, 1)?;
        let fmt_10_b_r = self.cached_text_format(design::fonts::scaled_size(10.0), true, 2)?;
        let fmt_10_l = self.cached_text_format(design::fonts::scaled_size(10.0), false, 1)?;
        let fmt_9_b_c = self.cached_text_format(design::fonts::scaled_size(9.0), true, 0)?;
        let fmt_9_l = self.cached_text_format(design::fonts::scaled_size(9.0), false, 1)?;
        let fmt_8_b_c = self.cached_text_format(design::fonts::scaled_size(8.0), true, 0)?;
        let fmt_7_b_c = self.cached_text_format(design::fonts::scaled_size(7.0), true, 0)?;

        let draw_text = |text: &str,
                         fmt: &IDWriteTextFormat,
                         bounds: D2D_RECT_F,
                         brush: &ID2D1SolidColorBrush,
                         center_ink: bool| {
            if text.is_empty() {
                return;
            }
            let wtxt: Vec<u16> = text.encode_utf16().collect();
            let max_w = (bounds.right - bounds.left).max(1.0);
            let max_h = (bounds.bottom - bounds.top).max(1.0);
            unsafe {
                if let Ok(layout) = self
                    .dwrite_factory
                    .CreateTextLayout(&wtxt, fmt, max_w, max_h)
                {
                    let trimming = DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    };
                    if let Ok(sign) = self.dwrite_factory.CreateEllipsisTrimmingSign(fmt) {
                        let _ = layout.SetTrimming(&trimming, Some(&sign));
                    }
                    let _ = layout.SetTypography(
                        tnum_typo,
                        DWRITE_TEXT_RANGE {
                            startPosition: 0,
                            length: wtxt.len() as u32,
                        },
                    );
                    let y = if center_ink {
                        bounds.top + crate::dock::dcomp::text::text_ink_center_offset(&layout)
                    } else {
                        bounds.top
                    };
                    dc.DrawTextLayout(
                        Vector2 {
                            X: bounds.left,
                            Y: y,
                        },
                        &layout,
                        brush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }
            }
        };

        let visible_limit = if compact { 1 } else { 3 };
        let visible = &columns[..columns.len().min(visible_limit)];
        let start_x = 39.0_f32;
        let right_pad = 8.0_f32;

        match appearance.resolved() {
            OpenCodeAppearance::Bars | OpenCodeAppearance::Unknown => {
                let col_gap = 7.0_f32;
                let col_w = if visible.len() == 3 {
                    ai_opencode_column_width(width_dips)
                } else {
                    opencode_slot_width(width_dips, start_x, right_pad, visible.len(), col_gap)
                };
                let block_h = if show_reset { 28.0_f32 } else { 18.0_f32 };
                let top_y = cy - block_h.min(height_dips - 6.0) * 0.5;
                for (ci, (lbl, pct_txt, used, bar_col, reset_txt)) in visible.iter().enumerate() {
                    let cx_l = start_x + ci as f32 * (col_w + col_gap);
                    let pct_w = self.measure_chip_text(pct_txt, &fmt_11_b_r, height_dips) + 2.0;
                    let pct_l = (cx_l + col_w - pct_w).max(cx_l + 12.0).min(cx_l + col_w);
                    let lbl_r = (pct_l - 1.0).max(cx_l);
                    draw_text(
                        lbl,
                        &fmt_10_l,
                        mrect(cx_l, top_y, lbl_r, top_y + 12.0),
                        s_brush,
                        false,
                    );
                    draw_text(
                        pct_txt,
                        &fmt_11_b_r,
                        mrect(pct_l, top_y, cx_l + col_w, top_y + 12.0),
                        p_brush,
                        false,
                    );
                    let by = top_y + 13.5;
                    if let Some(used) = used {
                        let (bar_l, bar_r) = mspan(cx_l, cx_l + col_w);
                        unsafe {
                            draw_bar(
                                dc,
                                bar_l,
                                by,
                                bar_r - bar_l,
                                3.0,
                                1.5,
                                design::remaining_quota_ratio(*used),
                                1.0,
                                tr_brush,
                                tone.rgb(*bar_col),
                                0.98,
                            )?;
                        }
                    }
                    if show_reset {
                        draw_text(
                            reset_txt,
                            &fmt_9_l,
                            mrect(
                                cx_l,
                                by + 4.0,
                                cx_l + col_w,
                                (by + 15.0).min(height_dips - 2.0),
                            ),
                            s_brush,
                            false,
                        );
                    }
                }
            }

            OpenCodeAppearance::Focus => {
                let Some((lbl, pct_txt, used, bar_col, reset_txt)) = columns.first() else {
                    return Ok(());
                };
                // Only periods with a reading count toward the `+N` badge.
                let extra_count = opencode_extra_period_count(columns);
                let show_badge = !compact && extra_count > 0;
                let badge_w = if show_badge { 26.0_f32 } else { 0.0 };
                let badge_gap = if show_badge { 7.0_f32 } else { 0.0 };
                let main_r = (width_dips - right_pad - badge_w - badge_gap).max(start_x + 48.0);
                let main_w = main_r - start_x;
                let block_h = if show_reset { 29.0_f32 } else { 19.0_f32 };
                let top_y = cy - block_h.min(height_dips - 6.0) * 0.5;

                let pct_w = self.measure_chip_text(pct_txt, &fmt_12_b_r, height_dips) + 2.0;
                let pct_l = (main_r - pct_w).max(start_x + 18.0).min(main_r);
                draw_text(
                    lbl,
                    &fmt_10_b_l,
                    rect(start_x, top_y, (pct_l - 2.0).max(start_x), top_y + 13.0),
                    s_brush,
                    false,
                );
                let tone_brush = unsafe {
                    dc.CreateSolidColorBrush(
                        &tone.rgba(bar_col.0, bar_col.1, bar_col.2, 0.98),
                        None,
                    )?
                };
                draw_text(
                    pct_txt,
                    &fmt_12_b_r,
                    rect(pct_l, top_y - 0.5, main_r, top_y + 13.0),
                    &tone_brush,
                    false,
                );
                let by = top_y + 14.5;
                if let Some(u) = used {
                    unsafe {
                        draw_bar(
                            dc,
                            start_x,
                            by,
                            main_w,
                            3.5,
                            1.75,
                            u.clamp(0.0, 1.0),
                            1.0,
                            tr_brush,
                            tone.rgb(*bar_col),
                            0.98,
                        )?;
                    }
                }
                if show_reset {
                    draw_text(
                        reset_txt,
                        &fmt_9_l,
                        rect(
                            start_x,
                            by + 4.5,
                            main_r,
                            (by + 15.5).min(height_dips - 2.0),
                        ),
                        s_brush,
                        false,
                    );
                }
                if show_badge {
                    let bl = main_r + badge_gap;
                    let bh = 18.0_f32;
                    let bt = cy - bh * 0.5;
                    let pill_bg = unsafe {
                        dc.CreateSolidColorBrush(
                            &if is_dark {
                                tone.rgba(0xff, 0xff, 0xff, 0.09)
                            } else {
                                tone.rgba(0x18, 0x18, 0x1b, 0.08)
                            },
                            None,
                        )?
                    };
                    unsafe {
                        dc.FillRoundedRectangle(
                            &rrect(bl, bt, bl + badge_w, bt + bh, bh * 0.5),
                            &pill_bg,
                        );
                    }
                    let badge_txt = format!("+{extra_count}");
                    draw_text(
                        &badge_txt,
                        &fmt_9_b_c,
                        rect(bl, bt, bl + badge_w, bt + bh),
                        s_brush,
                        true,
                    );
                }
            }

            OpenCodeAppearance::Rings => {
                let col_gap = 6.0_f32;
                let slot_w =
                    opencode_slot_width(width_dips, start_x, right_pad, visible.len(), col_gap);
                let ring_d = (height_dips - 12.0).clamp(20.0, 26.0);
                let radius = ring_d * 0.5 - 1.4;
                let stroke_w = 2.3_f32;

                for (ci, (lbl, pct_txt, used, bar_col, reset_txt)) in visible.iter().enumerate() {
                    let sx = start_x + ci as f32 * (slot_w + col_gap);
                    let rcx = sx + ring_d * 0.5;
                    let rcy = cy;
                    unsafe {
                        dc.DrawEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { X: rcx, Y: rcy },
                                radiusX: radius,
                                radiusY: radius,
                            },
                            tr_brush,
                            stroke_w,
                            None,
                        );
                    }
                    if let Some(u) = used {
                        let frac = u.clamp(0.0, 1.0);
                        if frac > 0.005 {
                            let arc_brush = unsafe {
                                dc.CreateSolidColorBrush(
                                    &tone.rgba(bar_col.0, bar_col.1, bar_col.2, 0.98),
                                    None,
                                )?
                            };
                            if frac >= 0.999 {
                                unsafe {
                                    dc.DrawEllipse(
                                        &D2D1_ELLIPSE {
                                            point: Vector2 { X: rcx, Y: rcy },
                                            radiusX: radius,
                                            radiusY: radius,
                                        },
                                        &arc_brush,
                                        stroke_w,
                                        None,
                                    );
                                }
                            } else {
                                let start_ang = -std::f32::consts::FRAC_PI_2;
                                let sweep = frac * std::f32::consts::TAU;
                                let end_ang = start_ang + sweep;
                                unsafe {
                                    let path = self.d2d_factory.CreatePathGeometry()?;
                                    let sink = path.Open()?;
                                    sink.BeginFigure(
                                        Vector2 {
                                            X: rcx + start_ang.cos() * radius,
                                            Y: rcy + start_ang.sin() * radius,
                                        },
                                        D2D1_FIGURE_BEGIN_HOLLOW,
                                    );
                                    sink.AddArc(&D2D1_ARC_SEGMENT {
                                        point: Vector2 {
                                            X: rcx + end_ang.cos() * radius,
                                            Y: rcy + end_ang.sin() * radius,
                                        },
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
                                    dc.DrawGeometry(
                                        &path,
                                        &arc_brush,
                                        stroke_w,
                                        Some(&self.round_stroke),
                                    );
                                }
                            }
                        }
                    }
                    let raw_inner: &str = if slot_w < ring_d + 16.0 { lbl } else { pct_txt };
                    let inner_d = (ring_d - stroke_w * 2.0 - 1.0).max(10.0);
                    let (inner_txt, inner_fmt) =
                        if self.measure_chip_text(raw_inner, &fmt_8_b_c, height_dips) <= inner_d {
                            (raw_inner, &fmt_8_b_c)
                        } else if self.measure_chip_text(raw_inner, &fmt_7_b_c, height_dips)
                            <= inner_d
                        {
                            (raw_inner, &fmt_7_b_c)
                        } else {
                            (opencode_ring_inner_text(raw_inner, false), &fmt_7_b_c)
                        };
                    let inner_half = (ring_d - stroke_w).max(10.0) * 0.5;
                    draw_text(
                        inner_txt,
                        inner_fmt,
                        rect(
                            rcx - inner_half,
                            rcy - inner_half,
                            rcx + inner_half,
                            rcy + inner_half,
                        ),
                        p_brush,
                        true,
                    );
                    let meta_l = sx + ring_d + 4.0;
                    let meta_r = sx + slot_w;
                    if meta_r - meta_l >= 14.0 {
                        if show_reset {
                            draw_text(
                                lbl,
                                &fmt_10_b_l,
                                rect(meta_l, cy - 11.0, meta_r, cy),
                                s_brush,
                                false,
                            );
                            // Hours or days alone are still right; cut off minutes are not.
                            let fits = self.measure_chip_text(reset_txt, &fmt_9_l, height_dips)
                                <= meta_r - meta_l;
                            let reset_txt = match reset_txt.split_once(' ') {
                                Some((longest, _)) if !fits => longest,
                                _ => reset_txt,
                            };
                            draw_text(
                                reset_txt,
                                &fmt_9_l,
                                rect(meta_l, cy, meta_r, cy + 11.0),
                                s_brush,
                                false,
                            );
                        } else {
                            draw_text(
                                lbl,
                                &fmt_10_b_l,
                                rect(meta_l, cy - 6.0, meta_r, cy + 6.0),
                                s_brush,
                                true,
                            );
                        }
                    }
                }
            }

            OpenCodeAppearance::Columns => {
                let bar_w = 5.0_f32;
                let bar_gap = 5.0_f32;
                let bar_h = (height_dips - 16.0).clamp(16.0, 22.0);
                let bar_top = cy - bar_h * 0.5;
                let bar_bot = bar_top + bar_h;
                let n = visible.len().max(1);
                for (ci, (_, _, used, bar_col, _)) in visible.iter().enumerate() {
                    let bx = start_x + ci as f32 * (bar_w + bar_gap);
                    unsafe {
                        dc.FillRoundedRectangle(
                            &rrect(bx, bar_top, bx + bar_w, bar_bot, bar_w * 0.5),
                            tr_brush,
                        );
                    }
                    if let Some(u) = used {
                        let frac = u.clamp(0.0, 1.0);
                        if frac > 0.005 {
                            let fill_h = (bar_h * frac).clamp(3.0, bar_h);
                            let fill_brush = unsafe {
                                dc.CreateSolidColorBrush(
                                    &tone.rgba(bar_col.0, bar_col.1, bar_col.2, 0.98),
                                    None,
                                )?
                            };
                            unsafe {
                                dc.FillRoundedRectangle(
                                    &rrect(bx, bar_bot - fill_h, bx + bar_w, bar_bot, bar_w * 0.5),
                                    &fill_brush,
                                );
                            }
                        }
                    }
                }
                if let Some((lbl, pct_txt, _, bar_col, reset_txt)) = columns.first() {
                    let text_l =
                        start_x + n as f32 * bar_w + (n.saturating_sub(1)) as f32 * bar_gap + 9.0;
                    let text_r = (width_dips - right_pad).max(text_l + 24.0);
                    let tone_brush = unsafe {
                        dc.CreateSolidColorBrush(
                            &tone.rgba(bar_col.0, bar_col.1, bar_col.2, 0.98),
                            None,
                        )?
                    };
                    draw_text(
                        pct_txt,
                        &fmt_12_b_l,
                        rect(text_l, cy - 12.0, text_r, cy + 1.0),
                        &tone_brush,
                        false,
                    );
                    let sub = if show_reset {
                        format!("{lbl} · {reset_txt}")
                    } else {
                        lbl.clone()
                    };
                    draw_text(
                        &sub,
                        &fmt_9_l,
                        rect(text_l, cy + 1.0, text_r, cy + 12.5),
                        s_brush,
                        false,
                    );
                }
            }

            OpenCodeAppearance::Capsules => {
                let cap_gap = 5.0_f32;
                let cap_w =
                    opencode_slot_width(width_dips, start_x, right_pad, visible.len(), cap_gap);
                let cap_h = (height_dips - 14.0).clamp(20.0, 24.0);
                let cap_t = cy - cap_h * 0.5;
                let cap_b = cap_t + cap_h;
                let radius = 6.0_f32;
                let base_bg = unsafe {
                    dc.CreateSolidColorBrush(
                        &if is_dark {
                            tone.rgba(0xff, 0xff, 0xff, 0.06)
                        } else {
                            tone.rgba(0x18, 0x18, 0x1b, 0.06)
                        },
                        None,
                    )?
                };
                for (ci, (lbl, pct_txt, used, bar_col, reset_txt)) in visible.iter().enumerate() {
                    let cl = start_x + ci as f32 * (cap_w + cap_gap);
                    let cr = cl + cap_w;
                    let rr = rrect(cl, cap_t, cr, cap_b, radius);
                    unsafe {
                        dc.FillRoundedRectangle(&rr, &base_bg);
                    }
                    if let Some(u) = used {
                        let frac = u.clamp(0.0, 1.0);
                        if frac > 0.005 {
                            let fill_alpha = if is_dark { 0.28 } else { 0.22 };
                            let fill_brush = unsafe {
                                dc.CreateSolidColorBrush(
                                    &tone.rgba(bar_col.0, bar_col.1, bar_col.2, fill_alpha),
                                    None,
                                )?
                            };
                            let clip = rect(cl, cap_t, cl + cap_w * frac, cap_b);
                            unsafe {
                                dc.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                                dc.FillRoundedRectangle(&rr, &fill_brush);
                                dc.PopAxisAlignedClip();
                            }
                        }
                    }
                    let stroke_brush = unsafe {
                        dc.CreateSolidColorBrush(
                            &tone.rim(
                                bar_col.0,
                                bar_col.1,
                                bar_col.2,
                                if is_dark { 0.34 } else { 0.30 },
                            ),
                            None,
                        )?
                    };
                    unsafe {
                        dc.DrawRoundedRectangle(&rr, &stroke_brush, 1.0, None);
                    }
                    let right_text = if compact && show_reset {
                        format!("{pct_txt} · {reset_txt}")
                    } else {
                        pct_txt.clone()
                    };
                    let pct_w = self.measure_chip_text(&right_text, &fmt_10_b_r, height_dips) + 2.0;
                    let inner_l = cl + 4.5;
                    let inner_r = cr - 4.5;
                    let pct_l = (inner_r - pct_w).max(inner_l + 12.0).min(inner_r);
                    draw_text(
                        lbl,
                        &fmt_10_l,
                        rect(inner_l, cap_t, (pct_l - 2.0).max(inner_l), cap_b),
                        s_brush,
                        true,
                    );
                    draw_text(
                        &right_text,
                        &fmt_10_b_r,
                        rect(pct_l, cap_t, inner_r, cap_b),
                        p_brush,
                        true,
                    );
                }
            }

            OpenCodeAppearance::Reset => {
                let Some((lbl, pct_txt, _, bar_col, reset_txt)) = columns.first() else {
                    return Ok(());
                };
                let pct_w = self
                    .measure_chip_text(pct_txt, &fmt_12_b_l, height_dips)
                    .max(28.0);
                let tone_brush = unsafe {
                    dc.CreateSolidColorBrush(
                        &tone.rgba(bar_col.0, bar_col.1, bar_col.2, 0.98),
                        None,
                    )?
                };
                draw_text(
                    pct_txt,
                    &fmt_12_b_l,
                    rect(start_x, cy - 12.0, start_x + pct_w + 4.0, cy + 1.0),
                    &tone_brush,
                    false,
                );
                draw_text(
                    lbl,
                    &fmt_9_l,
                    rect(start_x, cy + 1.0, start_x + pct_w + 4.0, cy + 12.0),
                    s_brush,
                    false,
                );

                let pill_l = start_x + pct_w + 8.0;
                let others = if compact {
                    Vec::new()
                } else {
                    opencode_reset_extra_columns(columns)
                };
                let has_others = !others.is_empty();
                let others_text_w = others
                    .iter()
                    .map(|(o_lbl, o_pct, _, _, _)| {
                        self.measure_chip_text(&format!("{o_lbl} {o_pct}"), &fmt_9_l, height_dips)
                    })
                    .fold(0.0_f32, f32::max);
                let others_w = if has_others {
                    (others_text_w + 18.0).clamp(54.0, 74.0)
                } else {
                    0.0
                };
                let pill_r = (width_dips - right_pad - others_w).max(pill_l + 44.0);
                let pill_h = 20.0_f32;
                let pill_t = cy - pill_h * 0.5;
                let pill_bg = unsafe {
                    dc.CreateSolidColorBrush(
                        &if is_dark {
                            tone.rgba(0xff, 0xff, 0xff, 0.07)
                        } else {
                            tone.rgba(0x18, 0x18, 0x1b, 0.07)
                        },
                        None,
                    )?
                };
                let pill_border = unsafe {
                    dc.CreateSolidColorBrush(
                        &if is_dark {
                            tone.rim(0xff, 0xff, 0xff, 0.12)
                        } else {
                            tone.rim(0x18, 0x18, 0x1b, 0.14)
                        },
                        None,
                    )?
                };
                let pill_rr = rrect(pill_l, pill_t, pill_r, pill_t + pill_h, pill_h * 0.5);
                unsafe {
                    dc.FillRoundedRectangle(&pill_rr, &pill_bg);
                    dc.DrawRoundedRectangle(&pill_rr, &pill_border, 1.0, None);
                }

                // Miniature crisp vector clock inside the reset pill.
                let clock_cx = pill_l + 10.5;
                let clock_r = 4.2_f32;
                unsafe {
                    dc.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: clock_cx, Y: cy },
                            radiusX: clock_r,
                            radiusY: clock_r,
                        },
                        p_brush,
                        1.15,
                        None,
                    );
                    dc.DrawLine(
                        Vector2 {
                            X: clock_cx,
                            Y: cy - 2.4,
                        },
                        Vector2 {
                            X: clock_cx,
                            Y: cy + 0.2,
                        },
                        p_brush,
                        1.15,
                        Some(&self.round_stroke),
                    );
                    dc.DrawLine(
                        Vector2 {
                            X: clock_cx,
                            Y: cy + 0.2,
                        },
                        Vector2 {
                            X: clock_cx + 1.9,
                            Y: cy + 1.3,
                        },
                        p_brush,
                        1.15,
                        Some(&self.round_stroke),
                    );
                }
                let timer_txt = if show_reset { reset_txt } else { lbl };
                draw_text(
                    timer_txt,
                    &fmt_10_b_l,
                    rect(clock_cx + 6.5, pill_t, pill_r - 6.0, pill_t + pill_h),
                    p_brush,
                    true,
                );

                if has_others {
                    let sep_x = pill_r + 4.5;
                    unsafe {
                        dc.FillRectangle(&rect(sep_x, cy - 9.0, sep_x + 1.0, cy + 9.0), div_brush);
                    }
                    let dots_l = sep_x + 4.5;
                    let dots_r = (width_dips - right_pad).max(dots_l + 20.0);
                    let single_other = others.len() == 1;
                    for (idx, (o_lbl, o_pct, _, o_col, _)) in others.into_iter().enumerate() {
                        let row_cy = if single_other {
                            cy
                        } else if idx == 0 {
                            cy - 5.5
                        } else {
                            cy + 5.5
                        };
                        let dot_brush = unsafe {
                            dc.CreateSolidColorBrush(
                                &tone.rgba(o_col.0, o_col.1, o_col.2, 0.98),
                                None,
                            )?
                        };
                        unsafe {
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 {
                                        X: dots_l + 2.5,
                                        Y: row_cy,
                                    },
                                    radiusX: 2.5,
                                    radiusY: 2.5,
                                },
                                &dot_brush,
                            );
                        }
                        let row_txt = format!("{o_lbl} {o_pct}");
                        draw_text(
                            &row_txt,
                            &fmt_9_l,
                            rect(dots_l + 7.5, row_cy - 5.5, dots_r, row_cy + 5.5),
                            s_brush,
                            true,
                        );
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opencode_slot_width_matches_three_column_formula() {
        let width = 216.0;
        let expected = ai_opencode_column_width(width);
        let actual = opencode_slot_width(width, 39.0, 8.0, 3, 7.0);
        assert!((actual - expected).abs() < 0.001);
    }

    #[test]
    fn opencode_badge_counts_only_periods_with_readings() {
        let col = |used: Option<f32>| -> OpenCodeChipColumn {
            ("5h".into(), "%1".into(), used, (0, 0, 0), "1h".into())
        };
        assert_eq!(opencode_extra_period_count(&[]), 0);
        assert_eq!(
            opencode_extra_period_count(&[col(Some(0.8)), col(Some(0.5)), col(Some(0.1))]),
            2
        );
        assert_eq!(
            opencode_extra_period_count(&[col(Some(0.8)), col(Some(0.5)), col(None)]),
            1
        );
        assert_eq!(
            opencode_extra_period_count(&[col(None), col(None), col(None)]),
            0
        );
    }

    #[test]
    fn opencode_bars_fill_the_remaining_quota_without_separators() {
        let engine = DcompEngine::for_previews().expect("headless preview");
        let pal = design::active_palette(true);
        let col = |label: &str, used: f32, color: Rgb| -> OpenCodeChipColumn {
            (label.into(), "18%".into(), Some(used), color, "1h".into())
        };
        let (width, height, scale) = (216.0_f32, 40.0_f32, 2.0_f32);
        let spec = WidgetChipSpec::AiOpenCode {
            columns: vec![
                col("5h", 0.82, pal.danger),
                col("7d", 0.54, pal.warning),
                col("30d", 0.31, pal.success),
            ],
            appearance: OpenCodeAppearance::Bars,
            warning_threshold: 75,
            show_reset: true,
            compact: false,
        };
        let image = engine
            .paint_widget_chip_surface(
                &spec,
                width,
                height,
                scale,
                true,
                WidgetInteraction::Idle,
                None,
                1.0,
                ChipChrome::FrostedPill,
                &ChipPaintData::Live,
                |engine, width, height, paint| {
                    engine.preview_pixels(width, height, &mut |dc| paint(dc))
                },
            )
            .expect("render OpenCode bars");
        // Preview pixels are BGRA.
        let at = |x: f32, y: f32| {
            let [b, g, r, _] = image.get_pixel((x * scale) as u32, (y * scale) as u32).0;
            (i32::from(r), i32::from(g), i32::from(b))
        };
        let col_w = ai_opencode_column_width(width);
        let bar_y = height * 0.5 - 14.0 + 13.5 + 1.5;
        for (index, (left, color)) in [(0.18, pal.danger), (0.46, pal.warning), (0.69, pal.success)]
            .into_iter()
            .enumerate()
        {
            let start = 39.0 + index as f32 * (col_w + 7.0);
            let filled = (0..(col_w * scale) as u32)
                .filter(|step| {
                    let (r, g, b) = at(start + *step as f32 / scale, bar_y);
                    (r - i32::from(color.0)).abs() < 24
                        && (g - i32::from(color.1)).abs() < 24
                        && (b - i32::from(color.2)).abs() < 24
                })
                .count() as f32
                / (col_w * scale);
            assert!((filled - left).abs() < 0.06, "bar {index} fills {filled}");
            if index > 0 {
                for y in [bar_y - 9.0, bar_y - 4.0, bar_y, bar_y + 5.0] {
                    let (gap, card) = (at(start - 3.25, y), at(start - 1.25, y));
                    let shift = (gap.0 - card.0).abs().max((gap.2 - card.2).abs());
                    assert!(
                        shift <= 3,
                        "separator before column {index}: {gap:?} {card:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn opencode_reset_skips_missing_periods_and_ring_trims_100_percent() {
        let col = |lbl: &str, used: Option<f32>| -> OpenCodeChipColumn {
            (lbl.into(), "100%".into(), used, (0, 0, 0), "1h".into())
        };
        let cols = [
            col("5h", Some(1.0)),
            col("7d", None),
            col("30d", Some(0.31)),
        ];
        let extras = opencode_reset_extra_columns(&cols);
        assert_eq!(extras.len(), 1);
        assert_eq!(extras[0].0, "30d");

        let all_missing = [col("5h", Some(0.5)), col("7d", None), col("30d", None)];
        assert_eq!(opencode_reset_extra_columns(&all_missing).len(), 0);

        assert_eq!(opencode_ring_inner_text("100%", true), "100%");
        assert_eq!(opencode_ring_inner_text("100%", false), "100");
        assert_eq!(opencode_ring_inner_text("%100", false), "100");
    }
}
