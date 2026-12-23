//! Direct2D rendering for all 6 Screen Time dock chip layouts:
//! `AppStack` (default), `TimeOnly`, `GoalRing`, `SegmentedBar`, `Remaining`, and `FocusCapsule`.
#![allow(clippy::borrow_as_ptr)]

use opentaskbar_core::settings::ScreenTimeChipStyle;
use opentaskbar_ui::chip_spec::{
    SCREEN_TIME_PILL_EMPTY_ICON, SCREEN_TIME_PILL_GAP, SCREEN_TIME_PILL_ICON, SCREEN_TIME_PILL_PAD,
    SCREEN_TIME_PILL_STEP, SCREEN_TIME_RING_SIZE, SCREEN_TIME_SUB_GAP, ScreenTimeChipApp,
    screen_time_chip_width_for_style, screen_time_stack_width,
};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1,
    ID2D1Geometry, ID2D1SolidColorBrush,
};

use crate::dock::dcomp::*;

const CLOCK_GLYPH: &str = "\u{E823}";

/// Distinct accessible palette for the top-3 app share slices in `SegmentedBar`.
const SEGMENT_COLORS: [Rgb; 3] = [
    (0x3b, 0x8e, 0xf3), // primary app (blue)
    (0x2a, 0xb5, 0x8a), // second app (teal)
    (0x8b, 0x75, 0xf6), // third app (violet)
];

#[derive(Clone, Copy)]
struct GoalTone {
    color: Rgb,
    fill_alpha: f32,
    over_goal: bool,
    warning: bool,
}

fn goal_tone(goal_ratio_permille: u32, pal: &design::Palette, is_dark: bool) -> GoalTone {
    if goal_ratio_permille > 1000 {
        GoalTone {
            color: pal.danger,
            fill_alpha: if is_dark { 0.28 } else { 0.20 },
            over_goal: true,
            warning: false,
        }
    } else if goal_ratio_permille >= 850 {
        GoalTone {
            color: pal.warning,
            fill_alpha: if is_dark { 0.25 } else { 0.18 },
            over_goal: false,
            warning: true,
        }
    } else {
        GoalTone {
            color: pal.widget_accent,
            fill_alpha: if is_dark { 0.28 } else { 0.18 },
            over_goal: false,
            warning: false,
        }
    }
}

fn card_clip_rrect(width_dips: f32, height_dips: f32, chrome: ChipChrome) -> D2D1_ROUNDED_RECT {
    let radius = match chrome {
        ChipChrome::Glass | ChipChrome::Bare => opentaskbar_ui::chip_spec::GLASS_CHIP_RADIUS_DIPS,
        ChipChrome::Card | ChipChrome::FrostedPill => 10.0,
    };
    rrect(
        1.0,
        1.0,
        (width_dips - 1.0).max(2.0),
        (height_dips - 1.0).max(2.0),
        radius,
    )
}

impl DcompEngine {
    /// Paints the interior of [`WidgetChipSpec::ScreenTime`] after the card chrome has been drawn.
    #[allow(clippy::too_many_arguments, clippy::undocumented_unsafe_blocks)]
    pub(crate) unsafe fn paint_screen_time_chip(
        &self,
        dc: &ID2D1RenderTarget,
        style: ScreenTimeChipStyle,
        total: &str,
        secondary: &str,
        goal_ratio_permille: u32,
        paused: bool,
        top_apps: &[ScreenTimeChipApp],
        width_dips: f32,
        height_dips: f32,
        is_dark: bool,
        pal: &design::Palette,
        chrome: ChipChrome,
        p_brush: &ID2D1SolidColorBrush,
        s_brush: &ID2D1SolidColorBrush,
        system_colors: Option<(Rgb, Rgb)>,
    ) -> Result<()> {
        let cy = height_dips * 0.5;
        let clamped_ratio = (goal_ratio_permille.min(1000) as f32) / 1000.0;
        let tone = goal_tone(goal_ratio_permille, pal, is_dark);

        let fmt_12_b_l = self.cached_text_format(design::fonts::scaled_size(12.0), true, 1)?;
        let fmt_11_b_l = self.cached_text_format(design::fonts::scaled_size(11.0), true, 1)?;
        let fmt_10_l = self.cached_text_format(design::fonts::scaled_size(10.0), false, 1)?;
        let fmt_10_r = self.cached_text_format(design::fonts::scaled_size(10.0), false, 2)?;
        let fmt_9_l = self.cached_text_format(design::fonts::scaled_size(9.0), false, 1)?;

        let draw_text =
            |text: &str, fmt: &IDWriteTextFormat, rc: D2D_RECT_F, brush: &ID2D1SolidColorBrush| {
                if text.is_empty() {
                    return;
                }
                let wtxt: Vec<u16> = text.encode_utf16().collect();
                let max_w = (rc.right - rc.left).max(1.0);
                let max_h = (rc.bottom - rc.top).max(1.0);
                // SAFETY: `dc`, `dwrite_factory`, `tnum_typo`, `fmt`, and `brush` are live COM objects.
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
                            &self.tnum_typo,
                            windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE {
                                startPosition: 0,
                                length: wtxt.len() as u32,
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

        let draw_glyph = |glyph: &str, rc: D2D_RECT_F, sz: f32, col: Rgb, a: f32| -> Result<()> {
            let (col, alpha) = system_colors.map_or((col, a), |(ink, _)| (ink, 1.0));
            // SAFETY: caller ensures `dc` is in an active draw session.
            unsafe { draw_fluent_str_d2d(self, dc, glyph, rc, sz, col, alpha) }
        };

        let measure_w =
            |text: &str, fmt: &IDWriteTextFormat| self.measure_chip_text(text, fmt, height_dips);

        let track_color: D2D1_COLOR_F = if is_dark {
            color_rgba(0xff, 0xff, 0xff, 0.14)
        } else {
            color_rgba(0x18, 0x18, 0x1b, 0.13)
        };
        let tone_col = system_colors.map_or(tone.color, |(ink, _)| ink);
        let tone_brush = unsafe {
            dc.CreateSolidColorBrush(&color_rgba(tone_col.0, tone_col.1, tone_col.2, 0.98), None)?
        };
        let track_brush = unsafe { dc.CreateSolidColorBrush(&track_color, None)? };

        match style {
            ScreenTimeChipStyle::AppStack => {
                let shown = top_apps.len().min(3);
                let text_w = measure_w(total, &fmt_12_b_l);
                let natural_w = screen_time_chip_width_for_style(style, shown, text_w, 0.0);
                let compact = width_dips < natural_w - 0.5;
                let pad = if compact { 7.0 } else { SCREEN_TIME_PILL_PAD };
                let stack_w = screen_time_stack_width(shown);
                if shown == 0 {
                    let sz = SCREEN_TIME_PILL_EMPTY_ICON;
                    draw_glyph(
                        opentaskbar_widgets_ui::screen_time::SCREEN_TIME_GLYPH_STR,
                        rect(pad, cy - sz * 0.5, pad + sz, cy + sz * 0.5),
                        sz - 1.0,
                        pal.widget_accent,
                        0.96,
                    )?;
                } else {
                    let icon = SCREEN_TIME_PILL_ICON;
                    let step = SCREEN_TIME_PILL_STEP;
                    let halo = color_rgba(pal.dock_pill.0, pal.dock_pill.1, pal.dock_pill.2, 0.96);
                    let halo_brush = unsafe { dc.CreateSolidColorBrush(&halo, None)? };
                    let fallback_brush = unsafe {
                        dc.CreateSolidColorBrush(
                            &color_rgba(
                                pal.text_secondary.0,
                                pal.text_secondary.1,
                                pal.text_secondary.2,
                                0.30,
                            ),
                            None,
                        )?
                    };
                    // Back-to-front so the top app overlaps the others.
                    for (idx, app) in top_apps.iter().take(3).enumerate().rev() {
                        let left = pad + idx as f32 * step;
                        let cx = left + icon * 0.5;
                        let r = icon * 0.5;
                        unsafe {
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 { X: cx, Y: cy },
                                    radiusX: r + 1.3,
                                    radiusY: r + 1.3,
                                },
                                &halo_brush,
                            );
                        }
                        let dest = rect(left, cy - r, left + icon, cy + r);
                        let mut drew = false;
                        if let Some((bw, bh, straight)) = app.icon.as_ref()
                            && let Some(pitch) = bgra_upload_pitch(*bw, *bh, straight.len())
                        {
                            // Cached icons are straight-alpha BGRA; D2D wants premultiplied.
                            let mut pixels = straight.to_vec();
                            for px in pixels.as_chunks_mut::<4>().0 {
                                let a = u32::from(px[3]);
                                px[0] = ((u32::from(px[0]) * a + 127) / 255) as u8;
                                px[1] = ((u32::from(px[1]) * a + 127) / 255) as u8;
                                px[2] = ((u32::from(px[2]) * a + 127) / 255) as u8;
                            }
                            let props =
                                windows::Win32::Graphics::Direct2D::D2D1_BITMAP_PROPERTIES {
                                    pixelFormat: D2D1_PIXEL_FORMAT {
                                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                                    },
                                    dpiX: 96.0,
                                    dpiY: 96.0,
                                };
                            if let Ok(bitmap) = unsafe {
                                dc.CreateBitmap(
                                    D2D_SIZE_U {
                                        width: *bw,
                                        height: *bh,
                                    },
                                    Some(pixels.as_ptr().cast()),
                                    pitch,
                                    &props,
                                )
                            } {
                                unsafe {
                                    dc.DrawBitmap(
                                        &bitmap,
                                        Some(&dest),
                                        1.0,
                                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                                        None,
                                    );
                                }
                                drew = true;
                            }
                        }
                        if !drew {
                            unsafe {
                                dc.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: Vector2 { X: cx, Y: cy },
                                        radiusX: r,
                                        radiusY: r,
                                    },
                                    &fallback_brush,
                                );
                            }
                            let initial = app
                                .display_name
                                .chars()
                                .find(|c| c.is_alphanumeric())
                                .and_then(|c| c.to_uppercase().next())
                                .unwrap_or('A');
                            let mut buf = [0u8; 4];
                            draw_text(initial.encode_utf8(&mut buf), &fmt_9_l, dest, p_brush);
                        }
                    }
                }
                let text_l = pad + stack_w + SCREEN_TIME_PILL_GAP;
                let text_r = (width_dips - pad).max(text_l + 1.0);
                draw_text(
                    total,
                    if compact { &fmt_11_b_l } else { &fmt_12_b_l },
                    rect(text_l, 0.0, text_r, height_dips - 3.0),
                    p_brush,
                );
            }
            ScreenTimeChipStyle::TimeOnly => {
                let text_w = measure_w(total, &fmt_12_b_l);
                let natural_w = screen_time_chip_width_for_style(style, 0, text_w, 0.0);
                let compact = width_dips < natural_w - 0.5;
                let pad = if compact { 7.0 } else { SCREEN_TIME_PILL_PAD };
                let sz = SCREEN_TIME_PILL_EMPTY_ICON;
                draw_glyph(
                    CLOCK_GLYPH,
                    rect(pad, cy - sz * 0.5, pad + sz, cy + sz * 0.5),
                    14.5,
                    pal.widget_accent,
                    0.96,
                )?;
                let text_l = pad + sz + SCREEN_TIME_PILL_GAP;
                let text_r = (width_dips - pad).max(text_l + 1.0);
                draw_text(
                    total,
                    if compact { &fmt_11_b_l } else { &fmt_12_b_l },
                    rect(text_l, 0.0, text_r, height_dips - 3.0),
                    p_brush,
                );
            }
            ScreenTimeChipStyle::GoalRing => {
                let text_w = measure_w(total, &fmt_12_b_l);
                let sub_w = measure_w(secondary, &fmt_10_l);
                let natural_w = screen_time_chip_width_for_style(style, 0, text_w, sub_w);
                let compact = width_dips < natural_w - 0.5;
                let pad = if compact { 7.0 } else { SCREEN_TIME_PILL_PAD };
                let ring_cx = pad + SCREEN_TIME_RING_SIZE * 0.5;
                let ring_r = 7.5_f32;
                let ring_stroke = 2.2_f32;
                let ring_ellipse = D2D1_ELLIPSE {
                    point: Vector2 { X: ring_cx, Y: cy },
                    radiusX: ring_r,
                    radiusY: ring_r,
                };
                unsafe {
                    dc.DrawEllipse(&ring_ellipse, &track_brush, ring_stroke, None);
                    if clamped_ratio >= 0.999 {
                        dc.DrawEllipse(&ring_ellipse, &tone_brush, ring_stroke, None);
                    } else if clamped_ratio > 0.005 {
                        let start_angle = -std::f32::consts::FRAC_PI_2;
                        let sweep = clamped_ratio * std::f32::consts::TAU;
                        let end_angle = start_angle + sweep;
                        let path = self.d2d_factory.CreatePathGeometry()?;
                        let sink = path.Open()?;
                        sink.BeginFigure(
                            Vector2 {
                                X: ring_cx + start_angle.cos() * ring_r,
                                Y: cy + start_angle.sin() * ring_r,
                            },
                            D2D1_FIGURE_BEGIN_HOLLOW,
                        );
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: Vector2 {
                                X: ring_cx + end_angle.cos() * ring_r,
                                Y: cy + end_angle.sin() * ring_r,
                            },
                            size: D2D_SIZE_F {
                                width: ring_r,
                                height: ring_r,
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
                        dc.DrawGeometry(&path, &tone_brush, ring_stroke, Some(&self.round_stroke));
                    }
                }
                let text_l = pad + SCREEN_TIME_RING_SIZE + SCREEN_TIME_PILL_GAP;
                let pri_fmt = if compact { &fmt_11_b_l } else { &fmt_12_b_l };
                let pri_w = measure_w(total, pri_fmt);
                let sub_l = text_l + pri_w + SCREEN_TIME_SUB_GAP;
                let right = (width_dips - pad).max(text_l + 1.0);
                draw_text(
                    total,
                    pri_fmt,
                    rect(text_l, 0.0, (sub_l - 2.0).min(right), height_dips - 3.0),
                    p_brush,
                );
                if sub_l + 12.0 <= right && !secondary.is_empty() {
                    draw_text(
                        secondary,
                        &fmt_10_l,
                        rect(sub_l, 0.5, right, height_dips - 2.5),
                        &tone_brush,
                    );
                }
            }
            ScreenTimeChipStyle::SegmentedBar => {
                let pad = SCREEN_TIME_PILL_PAD;
                let right = (width_dips - pad).max(pad + 16.0);
                let track_h = 3.0_f32;
                let track_y = (height_dips - 8.0).max(height_dips * 0.65);
                let top_bottom = (track_y - 3.0).max(14.0);
                let pri_w = measure_w(total, &fmt_11_b_l);
                let pri_r = (pad + pri_w + 4.0).min(right);
                draw_text(
                    total,
                    &fmt_11_b_l,
                    rect(pad, 3.0, pri_r, top_bottom),
                    p_brush,
                );
                if !secondary.is_empty() && pri_r + 18.0 < right {
                    draw_text(
                        secondary,
                        &fmt_10_r,
                        rect(pri_r + 4.0, 3.5, right, top_bottom),
                        s_brush,
                    );
                }
                let track_w = (right - pad).max(8.0);
                unsafe {
                    dc.FillRoundedRectangle(
                        &rrect(pad, track_y, pad + track_w, track_y + track_h, 1.5),
                        &track_brush,
                    );
                }
                let shown: Vec<&ScreenTimeChipApp> =
                    top_apps.iter().take(3).filter(|a| a.seconds > 0).collect();
                let sum: u64 = shown.iter().map(|a| a.seconds).sum();
                if sum > 0 {
                    let gap = 2.0_f32;
                    let total_gaps = gap * shown.len().saturating_sub(1) as f32;
                    let avail = (track_w - total_gaps).max(6.0);
                    let mut x = pad;
                    for (idx, app) in shown.iter().enumerate() {
                        let frac = (app.seconds as f32 / sum as f32).max(0.08);
                        let seg_w = if idx + 1 == shown.len() {
                            (pad + track_w - x).max(2.0)
                        } else {
                            (avail * frac).min((pad + track_w - x).max(2.0))
                        };
                        let col = system_colors.map_or(SEGMENT_COLORS[idx % 3], |(ink, _)| ink);
                        let seg_brush = unsafe {
                            dc.CreateSolidColorBrush(&color_rgba(col.0, col.1, col.2, 0.96), None)?
                        };
                        unsafe {
                            dc.FillRoundedRectangle(
                                &rrect(x, track_y, x + seg_w, track_y + track_h, 1.5),
                                &seg_brush,
                            );
                        }
                        x += seg_w + gap;
                    }
                }
            }
            ScreenTimeChipStyle::Remaining => {
                let text = if secondary.is_empty() {
                    total
                } else {
                    secondary
                };
                let text_w = measure_w(text, &fmt_12_b_l);
                let natural_w = screen_time_chip_width_for_style(style, 0, 0.0, text_w);
                let compact = width_dips < natural_w - 0.5;
                let pad = if compact { 7.0 } else { SCREEN_TIME_PILL_PAD };
                let icon_cx = pad + SCREEN_TIME_PILL_EMPTY_ICON * 0.5;
                let icon_cy = cy - 1.0;
                unsafe {
                    dc.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 {
                                X: icon_cx,
                                Y: icon_cy,
                            },
                            radiusX: 6.2,
                            radiusY: 6.2,
                        },
                        &tone_brush,
                        1.55,
                        None,
                    );
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 {
                                X: icon_cx,
                                Y: icon_cy,
                            },
                            radiusX: 2.3,
                            radiusY: 2.3,
                        },
                        &tone_brush,
                    );
                }
                let text_l = pad + SCREEN_TIME_PILL_EMPTY_ICON + SCREEN_TIME_PILL_GAP;
                let text_r = (width_dips - pad).max(text_l + 1.0);
                let val_brush = if tone.over_goal || tone.warning {
                    &tone_brush
                } else {
                    p_brush
                };
                draw_text(
                    text,
                    if compact { &fmt_11_b_l } else { &fmt_12_b_l },
                    rect(text_l, 0.0, text_r, height_dips - 4.0),
                    val_brush,
                );
                // Bottom progress bar clipped cleanly to the card's rounded silhouette.
                let clip_rr = card_clip_rrect(width_dips, height_dips, chrome);
                if let Ok(mask_geom) =
                    unsafe { self.d2d_factory.CreateRoundedRectangleGeometry(&clip_rr) }
                {
                    let mask: ID2D1Geometry = mask_geom.into();
                    let params = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: clip_rr.rect,
                        geometricMask: std::mem::ManuallyDrop::new(Some(mask)),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2::identity(),
                        opacity: 1.0,
                        opacityBrush: std::mem::ManuallyDrop::new(None),
                        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                    };
                    let _layer = unsafe { DrawingLayer::push(dc, params) };
                    let bar_top = (height_dips - 3.5).max(1.0);
                    let bar_bot = (height_dips - 1.0).max(bar_top + 1.0);
                    unsafe {
                        dc.FillRectangle(
                            &rect(1.0, bar_top, width_dips - 1.0, bar_bot),
                            &track_brush,
                        );
                        let fill_w = (width_dips - 2.0).max(0.0) * clamped_ratio;
                        if fill_w > 0.5 {
                            dc.FillRectangle(
                                &rect(1.0, bar_top, 1.0 + fill_w, bar_bot),
                                &tone_brush,
                            );
                        }
                    }
                }
            }
            ScreenTimeChipStyle::FocusCapsule => {
                // Fill-to-level translucent backdrop clipped to the card's rounded silhouette.
                let clip_rr = card_clip_rrect(width_dips, height_dips, chrome);
                if clamped_ratio > 0.005
                    && let Ok(mask_geom) =
                        unsafe { self.d2d_factory.CreateRoundedRectangleGeometry(&clip_rr) }
                {
                    let mask: ID2D1Geometry = mask_geom.into();
                    let params = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: clip_rr.rect,
                        geometricMask: std::mem::ManuallyDrop::new(Some(mask)),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2::identity(),
                        opacity: 1.0,
                        opacityBrush: std::mem::ManuallyDrop::new(None),
                        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                    };
                    let _layer = unsafe { DrawingLayer::push(dc, params) };
                    let fill_brush = unsafe {
                        dc.CreateSolidColorBrush(
                            &color_rgba(tone_col.0, tone_col.1, tone_col.2, tone.fill_alpha),
                            None,
                        )?
                    };
                    let fill_r = 1.0 + (width_dips - 2.0).max(0.0) * clamped_ratio;
                    unsafe {
                        dc.FillRectangle(&rect(1.0, 1.0, fill_r, height_dips - 1.0), &fill_brush);
                    }
                }
                let pad = SCREEN_TIME_PILL_PAD;
                let right = (width_dips - pad).max(pad + 16.0);
                let sz = SCREEN_TIME_PILL_EMPTY_ICON;
                draw_glyph(
                    CLOCK_GLYPH,
                    rect(pad, cy - sz * 0.5, pad + sz, cy + sz * 0.5),
                    14.0,
                    tone_col,
                    0.96,
                )?;
                let text_l = pad + sz + 6.0;
                let sub_w = if secondary.is_empty() {
                    0.0
                } else {
                    measure_w(secondary, &fmt_10_r) + 6.0
                };
                let text_r = (right - sub_w).max(text_l + 16.0);
                draw_text(
                    total,
                    &fmt_12_b_l,
                    rect(text_l, 0.0, text_r, height_dips - 3.0),
                    p_brush,
                );
                if !secondary.is_empty() && text_r + 12.0 <= right {
                    draw_text(
                        secondary,
                        &fmt_10_r,
                        rect(text_r, 0.5, right, height_dips - 2.5),
                        &tone_brush,
                    );
                }
            }
        }

        if paused {
            let warn = system_colors.map_or(pal.warning, |(ink, _)| ink);
            let dot_brush = unsafe {
                dc.CreateSolidColorBrush(&color_rgba(warn.0, warn.1, warn.2, 0.95), None)?
            };
            unsafe {
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: (width_dips - 6.0).max(4.0),
                            Y: 6.0,
                        },
                        radiusX: 2.3,
                        radiusY: 2.3,
                    },
                    &dot_brush,
                );
            }
        }

        Ok(())
    }
}
