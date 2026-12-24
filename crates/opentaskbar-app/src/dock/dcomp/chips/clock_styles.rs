//! Opt-in dock chip appearances for the Date & Time (`clock`) widget.
//!
//! `ClockAppearance::Original` stays on the pre-existing painter in `paint.rs`
//! with zero behavioral change. This module handles the six opt-in appearances:
//! `StackedClassic`, `BesideSplit`, `CalendarLeaf`, `AnalogDial`, `DayProgress`,
//! and `TimezoneCapsule`. All rendering uses cached Direct2D/DirectWrite
//! primitives with zero extra OS queries or continuous animations.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]

use crate::dock::dcomp::*;
use opentaskbar_core::settings::ClockAppearance;
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, D2D1_ROUNDED_RECT, ID2D1SolidColorBrush};

fn stable_digits(time: &str) -> String {
    time.chars()
        .map(|ch| if ch.is_ascii_digit() { '0' } else { ch })
        .collect()
}

/// Day-phase accent color and night flag derived solely from `hour` (`0..=23`).
fn clock_day_phase(hour: u8, system_colors: Option<(Rgb, Rgb)>) -> (Rgb, bool) {
    let is_night = !(6..21).contains(&hour);
    if let Some((ink, _)) = system_colors {
        return (ink, is_night);
    }
    let rgb = match hour {
        6..=10 => (0x2a, 0xb5, 0x8a),  // Dawn emerald
        11..=17 => (0x16, 0x84, 0xf2), // Daytime blue
        18..=20 => (0xe5, 0xa9, 0x3c), // Dusk amber
        _ => (0x8b, 0x75, 0xf6),       // Night violet
    };
    (rgb, is_night)
}

/// Minimum content width for the six opt-in clock appearances; returns `None` for
/// `ClockAppearance::Original` so the existing painter's measurement runs unchanged.
pub(super) fn dock_clock_style_min_width(
    renderer: &DcompEngine,
    spec: &WidgetChipSpec,
) -> Option<f32> {
    let WidgetChipSpec::Clock {
        appearance,
        time,
        date,
        weekday,
        hour,
        minute,
        weekday_full,
        year,
        tz_label,
        numeric_date,
        font,
        ..
    } = spec
    else {
        return None;
    };
    let resolved = appearance.resolved();
    if resolved == ClockAppearance::Original {
        return None;
    }
    let family = font.as_deref();
    let measure = |text: &str, size: f32, bold: bool| -> Option<f32> {
        renderer.measure_cached_chip_text_for_family(
            text,
            design::fonts::scaled_size(size),
            bold,
            family,
            38.0,
        )
    };
    let steady = stable_digits(time);
    let time_w = measure(&steady, 13.5, true)?;
    let date_w = if date.is_empty() {
        0.0
    } else {
        measure(date, 10.5, false)?
    };
    let width = match resolved {
        ClockAppearance::Original | ClockAppearance::Unknown => return None,
        ClockAppearance::StackedClassic => (22.0 + time_w.max(date_w)).max(72.0),
        ClockAppearance::BesideSplit => {
            if date.is_empty() {
                (22.0 + time_w).max(68.0)
            } else {
                let sub = if *numeric_date { weekday.as_str() } else { "" };
                let year_buf;
                let sub_text = if !sub.is_empty() {
                    sub
                } else {
                    year_buf = year.to_string();
                    &year_buf
                };
                let sub_w = measure(sub_text, 9.5, false).unwrap_or(28.0);
                (22.0 + time_w + 17.0 + date_w.max(sub_w)).max(122.0)
            }
        }
        ClockAppearance::CalendarLeaf => {
            let sub_text = if date.is_empty() {
                ""
            } else if *numeric_date {
                date.as_str()
            } else {
                weekday_full.as_str()
            };
            let sub_w = if sub_text.is_empty() {
                0.0
            } else {
                measure(sub_text, 10.5, false).unwrap_or(date_w)
            };
            (22.0 + 22.0 + 8.0 + time_w.max(sub_w)).max(102.0)
        }
        ClockAppearance::AnalogDial => (22.0 + 22.0 + 8.0 + time_w.max(date_w)).max(102.0),
        ClockAppearance::DayProgress => {
            let pct = (((u32::from(*hour) * 60 + u32::from(*minute)) * 100 + 720) / 1440).min(100);
            let pct_label = crate::widgets::format_percent(pct);
            let max_pct_label = crate::widgets::format_percent(100);
            let pct_w = measure(&pct_label, 10.0, true)
                .unwrap_or(24.0)
                .max(measure(&max_pct_label, 10.0, true).unwrap_or(28.0))
                + 10.0;
            (22.0 + time_w.max(date_w) + 8.0 + pct_w).max(114.0)
        }
        ClockAppearance::TimezoneCapsule => {
            let tz_w = measure(tz_label, 10.0, true).unwrap_or(34.0) + 24.0;
            (22.0 + time_w.max(date_w) + 8.0 + tz_w).max(132.0)
        }
    };
    Some(width.ceil())
}

/// All inputs required to paint an opt-in clock appearance into the active D2D surface.
pub(super) struct ClockStylePaint<'a> {
    pub appearance: ClockAppearance,
    pub time: &'a str,
    pub date: &'a str,
    pub weekday: &'a str,
    pub hour: u8,
    pub minute: u8,
    pub second: Option<u8>,
    pub second_lag_degrees: f32,
    pub day: u8,
    pub month_short: &'a str,
    pub weekday_full: &'a str,
    pub year: i32,
    pub tz_label: &'a str,
    pub numeric_date: bool,
    pub font: Option<&'a str>,
    pub width_dips: f32,
    pub height_dips: f32,
    pub is_dark: bool,
    pub pal: &'a design::Palette,
    pub system_colors: Option<(Rgb, Rgb)>,
}

/// Clockwise angle in degrees for the analog second hand (`0.0` = 12 o'clock).
/// Positive `lag_degrees` pulls the hand back toward the previous second so
/// `59 -> 0` glides forward smoothly across 12 o'clock.
fn second_hand_degrees(second: u8, lag_degrees: f32) -> f32 {
    f32::from(second % 60) * 6.0 - lag_degrees
}

/// Paints one of the six opt-in Clock appearances into `dc`.
pub(super) unsafe fn paint_clock_style(
    renderer: &DcompEngine,
    dc: &ID2D1RenderTarget,
    p_brush: &ID2D1SolidColorBrush,
    s_brush: &ID2D1SolidColorBrush,
    args: &ClockStylePaint<'_>,
) -> Result<()> {
    let resolved = args.appearance.resolved();
    let w = args.width_dips;
    let h = args.height_dips;
    let cy = h * 0.5;
    let (phase_rgb, is_night) = clock_day_phase(args.hour, args.system_colors);
    let accent_rgb = args.system_colors.map_or(args.pal.accent, |(ink, _)| ink);

    let fmt_time_l = renderer.cached_text_format_for_family(
        design::fonts::scaled_size(13.5),
        true,
        1,
        args.font,
    )?;
    let fmt_time_c = renderer.cached_text_format_for_family(
        design::fonts::scaled_size(13.5),
        true,
        0,
        args.font,
    )?;
    let fmt_date_l = renderer.cached_text_format_for_family(
        design::fonts::scaled_size(10.5),
        false,
        1,
        args.font,
    )?;
    let fmt_date_c = renderer.cached_text_format_for_family(
        design::fonts::scaled_size(10.5),
        false,
        0,
        args.font,
    )?;
    let fmt_sub_l = renderer.cached_text_format_for_family(
        design::fonts::scaled_size(9.5),
        false,
        1,
        args.font,
    )?;
    let fmt_badge_c = renderer.cached_text_format_for_family(
        design::fonts::scaled_size(10.0),
        true,
        0,
        args.font,
    )?;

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
    let steady = stable_digits(args.time);
    let time_w = measure_w(&steady, &fmt_time_l);

    let draw_time_date_col = |left: f32, right: f32, sub_line: &str| {
        if sub_line.is_empty() {
            draw_text(args.time, &fmt_time_l, rect(left, 0.0, right, h), p_brush);
        } else {
            let mid = h * 0.52;
            draw_text(
                args.time,
                &fmt_time_l,
                rect(left, (mid - 15.0).max(2.0), right, mid + 1.0),
                p_brush,
            );
            draw_text(
                sub_line,
                &fmt_date_l,
                rect(left, mid - 0.5, right, (mid + 13.0).min(h - 2.0)),
                s_brush,
            );
        }
    };

    unsafe {
        match resolved {
            ClockAppearance::Original | ClockAppearance::Unknown => {}

            // 1. Stacked Classic — centered 2-line time over compact date
            ClockAppearance::StackedClassic => {
                if args.date.is_empty() {
                    draw_text(args.time, &fmt_time_c, rect(6.0, 0.0, w - 6.0, h), p_brush);
                } else {
                    let mid = h * 0.52;
                    draw_text(
                        args.time,
                        &fmt_time_c,
                        rect(6.0, (mid - 15.0).max(2.0), w - 6.0, mid + 1.0),
                        p_brush,
                    );
                    draw_text(
                        args.date,
                        &fmt_date_c,
                        rect(6.0, mid - 0.5, w - 6.0, (mid + 13.0).min(h - 2.0)),
                        s_brush,
                    );
                }
            }

            // 2. Beside Split — time | 1px divider | date + subline
            ClockAppearance::BesideSplit => {
                if args.date.is_empty() {
                    draw_text(args.time, &fmt_time_c, rect(6.0, 0.0, w - 6.0, h), p_brush);
                } else {
                    let year_buf = args.year.to_string();
                    let sub_text = if args.numeric_date && !args.weekday.is_empty() {
                        args.weekday
                    } else {
                        year_buf.as_str()
                    };
                    let date_w =
                        measure_w(args.date, &fmt_date_l).max(measure_w(sub_text, &fmt_sub_l));
                    let total = time_w + 17.0 + date_w;
                    let start_x = ((w - total) * 0.5).max(9.0);
                    let div_x = start_x + time_w + 8.0;
                    let right_l = div_x + 9.0;
                    let right_r = (w - 6.0).max(right_l + 8.0);

                    draw_text(
                        args.time,
                        &fmt_time_l,
                        rect(start_x, 0.0, div_x - 3.0, h),
                        p_brush,
                    );
                    let div_col = args.system_colors.map_or(
                        if args.is_dark {
                            color_rgba(255, 255, 255, 0.16)
                        } else {
                            color_rgba(15, 23, 42, 0.16)
                        },
                        |(ink, _)| color_rgba(ink.0, ink.1, ink.2, 0.45),
                    );
                    let div_brush = dc.CreateSolidColorBrush(&div_col, None)?;
                    dc.DrawLine(
                        Vector2 {
                            X: div_x,
                            Y: cy - 9.0,
                        },
                        Vector2 {
                            X: div_x,
                            Y: cy + 9.0,
                        },
                        &div_brush,
                        1.0,
                        None,
                    );
                    let mid = h * 0.52;
                    draw_text(
                        args.date,
                        &fmt_date_l,
                        rect(right_l, (mid - 13.5).max(2.0), right_r, mid + 1.0),
                        p_brush,
                    );
                    draw_text(
                        sub_text,
                        &fmt_sub_l,
                        rect(right_l, mid - 0.5, right_r, (mid + 12.0).min(h - 2.0)),
                        s_brush,
                    );
                }
            }

            // 3. Calendar Leaf — month/day badge + time + weekday/date
            ClockAppearance::CalendarLeaf => {
                let sub_text = if args.date.is_empty() {
                    ""
                } else if args.numeric_date {
                    args.date
                } else {
                    args.weekday_full
                };
                let text_w = time_w.max(if sub_text.is_empty() {
                    0.0
                } else {
                    measure_w(sub_text, &fmt_date_l)
                });
                let leaf_w = 22.0_f32;
                let leaf_h = 23.0_f32;
                let total = leaf_w + 8.0 + text_w;
                let start_x = ((w - total) * 0.5).max(9.0);
                let leaf_t = (cy - leaf_h * 0.5).round();
                let leaf_rc = rect(start_x, leaf_t, start_x + leaf_w, leaf_t + leaf_h);

                // Leaf body
                let body_col = args.system_colors.map_or(
                    if args.is_dark {
                        color_rgba(0x17, 0x19, 0x1d, 0.96)
                    } else {
                        color_rgba(0xf8, 0xfa, 0xfc, 0.96)
                    },
                    |(_, back)| color_rgba(back.0, back.1, back.2, 1.0),
                );
                let border_col = args.system_colors.map_or(
                    if args.is_dark {
                        color_rgba(255, 255, 255, 0.16)
                    } else {
                        color_rgba(15, 23, 42, 0.18)
                    },
                    |(ink, _)| color_rgba(ink.0, ink.1, ink.2, 1.0),
                );
                let body_brush = dc.CreateSolidColorBrush(&body_col, None)?;
                let border_brush = dc.CreateSolidColorBrush(&border_col, None)?;
                let rr = D2D1_ROUNDED_RECT {
                    rect: leaf_rc,
                    radiusX: 4.5,
                    radiusY: 4.5,
                };
                dc.FillRoundedRectangle(&rr, &body_brush);

                // Accent month header strip (clipped to leaf top)
                let head_h = 7.5_f32;
                let head_brush = dc.CreateSolidColorBrush(
                    &color_rgba(accent_rgb.0, accent_rgb.1, accent_rgb.2, 0.96),
                    None,
                )?;
                let head_rr = D2D1_ROUNDED_RECT {
                    rect: rect(start_x, leaf_t, start_x + leaf_w, leaf_t + head_h),
                    radiusX: 4.0,
                    radiusY: 4.0,
                };
                dc.FillRoundedRectangle(&head_rr, &head_brush);
                dc.FillRectangle(
                    &rect(
                        start_x,
                        leaf_t + head_h * 0.5,
                        start_x + leaf_w,
                        leaf_t + head_h,
                    ),
                    &head_brush,
                );
                dc.DrawRoundedRectangle(&rr, &border_brush, 1.0, None);

                // Month short text (uppercase): white on the accent header, or the system
                // background where the header itself is painted in system ink.
                let month_upper = args.month_short.to_uppercase();
                let fmt_mon = renderer.cached_text_format_for_family(6.2, true, 0, args.font)?;
                let month_col = args
                    .system_colors
                    .map_or(color_rgba(255, 255, 255, 0.98), |(_, back)| {
                        color_rgba(back.0, back.1, back.2, 1.0)
                    });
                let month_brush = dc.CreateSolidColorBrush(&month_col, None)?;
                draw_text(
                    &month_upper,
                    &fmt_mon,
                    rect(
                        start_x,
                        leaf_t - 0.5,
                        start_x + leaf_w,
                        leaf_t + head_h + 0.5,
                    ),
                    &month_brush,
                );

                // Day number centered in lower body
                let day_str = args.day.to_string();
                let fmt_day = renderer.cached_text_format_for_family(10.5, true, 0, args.font)?;
                draw_text(
                    &day_str,
                    &fmt_day,
                    rect(
                        start_x,
                        leaf_t + head_h - 0.5,
                        start_x + leaf_w,
                        leaf_t + leaf_h,
                    ),
                    p_brush,
                );

                let text_l = start_x + leaf_w + 8.0;
                draw_time_date_col(text_l, (w - 6.0).max(text_l + 8.0), sub_text);
            }

            // 4. Analog Dial — vector clock face with hour & minute hands + digital time/date
            ClockAppearance::AnalogDial => {
                let text_w = time_w.max(if args.date.is_empty() {
                    0.0
                } else {
                    measure_w(args.date, &fmt_date_l)
                });
                let dial_d = 22.0_f32;
                let total = dial_d + 8.0 + text_w;
                let start_x = ((w - total) * 0.5).max(9.0);
                let dcx = start_x + dial_d * 0.5;
                let dcy = cy;
                let r = dial_d * 0.5 - 1.0;

                let face_col = args.system_colors.map_or(
                    if args.is_dark {
                        color_rgba(0x15, 0x17, 0x1b, 0.94)
                    } else {
                        color_rgba(0xf4, 0xf6, 0xfa, 0.95)
                    },
                    |(_, back)| color_rgba(back.0, back.1, back.2, 1.0),
                );
                let rim_col = args.system_colors.map_or(
                    if args.is_dark {
                        color_rgba(255, 255, 255, 0.24)
                    } else {
                        color_rgba(15, 23, 42, 0.24)
                    },
                    |(ink, _)| color_rgba(ink.0, ink.1, ink.2, 0.8),
                );
                let tick_col = args.system_colors.map_or(
                    if args.is_dark {
                        color_rgba(255, 255, 255, 0.40)
                    } else {
                        color_rgba(15, 23, 42, 0.36)
                    },
                    |(ink, _)| color_rgba(ink.0, ink.1, ink.2, 0.7),
                );
                let face_brush = dc.CreateSolidColorBrush(&face_col, None)?;
                let rim_brush = dc.CreateSolidColorBrush(&rim_col, None)?;
                let tick_brush = dc.CreateSolidColorBrush(&tick_col, None)?;
                let min_brush = dc.CreateSolidColorBrush(
                    &color_rgba(phase_rgb.0, phase_rgb.1, phase_rgb.2, 0.98),
                    None,
                )?;

                let ell = D2D1_ELLIPSE {
                    point: Vector2 { X: dcx, Y: dcy },
                    radiusX: r,
                    radiusY: r,
                };
                dc.FillEllipse(&ell, &face_brush);
                dc.DrawEllipse(&ell, &rim_brush, 1.3, None);

                let round_cap = &renderer.round_stroke;

                // 4 cardinal ticks (12, 3, 6, 9)
                for (dx, dy) in [(0.0_f32, -1.0_f32), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)] {
                    dc.DrawLine(
                        Vector2 {
                            X: dcx + dx * (r - 2.6),
                            Y: dcy + dy * (r - 2.6),
                        },
                        Vector2 {
                            X: dcx + dx * (r - 1.2),
                            Y: dcy + dy * (r - 1.2),
                        },
                        &tick_brush,
                        1.1,
                        round_cap,
                    );
                }

                // Hour & minute hand angles (0 rad = 12 o'clock)
                let h_rad = ((f32::from(args.hour % 12) + f32::from(args.minute) / 60.0) * 30.0
                    - 90.0)
                    .to_radians();
                let m_rad = (f32::from(args.minute) * 6.0 - 90.0).to_radians();

                dc.DrawLine(
                    Vector2 { X: dcx, Y: dcy },
                    Vector2 {
                        X: dcx + h_rad.cos() * (r * 0.48),
                        Y: dcy + h_rad.sin() * (r * 0.48),
                    },
                    p_brush,
                    1.65,
                    round_cap,
                );
                dc.DrawLine(
                    Vector2 { X: dcx, Y: dcy },
                    Vector2 {
                        X: dcx + m_rad.cos() * (r * 0.70),
                        Y: dcy + m_rad.sin() * (r * 0.70),
                    },
                    &min_brush,
                    1.35,
                    round_cap,
                );
                if let Some(sec) = args.second {
                    let s_rad =
                        (second_hand_degrees(sec, args.second_lag_degrees) - 90.0).to_radians();
                    let sec_brush = dc.CreateSolidColorBrush(
                        &color_rgba(accent_rgb.0, accent_rgb.1, accent_rgb.2, 0.98),
                        None,
                    )?;
                    dc.DrawLine(
                        Vector2 { X: dcx, Y: dcy },
                        Vector2 {
                            X: dcx + s_rad.cos() * (r * 0.78),
                            Y: dcy + s_rad.sin() * (r * 0.78),
                        },
                        &sec_brush,
                        0.85,
                        round_cap,
                    );
                }
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: dcx, Y: dcy },
                        radiusX: 1.3,
                        radiusY: 1.3,
                    },
                    p_brush,
                );

                let text_l = start_x + dial_d + 8.0;
                draw_time_date_col(text_l, (w - 6.0).max(text_l + 8.0), args.date);
            }

            // 5. Day Progress — time/date + percentage badge + 2.5px bottom progress track
            ClockAppearance::DayProgress => {
                let mins = u32::from(args.hour) * 60 + u32::from(args.minute);
                let ratio = (mins as f32 / 1440.0).clamp(0.0, 1.0);
                let pct = ((mins * 100 + 720) / 1440).min(100);
                let pct_label = crate::widgets::format_percent(pct);
                let pct_w = measure_w(&pct_label, &fmt_badge_c) + 10.0;
                let text_w = time_w.max(if args.date.is_empty() {
                    0.0
                } else {
                    measure_w(args.date, &fmt_date_l)
                });
                let total = text_w + 8.0 + pct_w;
                let start_x = ((w - total) * 0.5).max(9.0);
                let badge_l = (start_x + text_w + 8.0).min(w - pct_w - 6.0);

                draw_time_date_col(start_x, (badge_l - 4.0).max(start_x + 8.0), args.date);

                // Percentage pill
                let pill_h = 17.0_f32;
                let pill_t = cy - pill_h * 0.5 - 1.0;
                let pill_bg = if args.is_dark {
                    color_rgba(255, 255, 255, 0.07)
                } else {
                    color_rgba(15, 23, 42, 0.07)
                };
                let pill_brush = dc.CreateSolidColorBrush(&pill_bg, None)?;
                let phase_brush = dc.CreateSolidColorBrush(
                    &color_rgba(phase_rgb.0, phase_rgb.1, phase_rgb.2, 0.98),
                    None,
                )?;
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(badge_l, pill_t, badge_l + pct_w, pill_t + pill_h),
                        radiusX: pill_h * 0.5,
                        radiusY: pill_h * 0.5,
                    },
                    &pill_brush,
                );
                draw_text(
                    &pct_label,
                    &fmt_badge_c,
                    rect(badge_l, pill_t, badge_l + pct_w, pill_t + pill_h),
                    &phase_brush,
                );

                // 2.5px bottom progress track
                let track_h = 2.5_f32;
                let track_l = 6.0_f32;
                let track_r = (w - 6.0).max(track_l + 8.0);
                let track_t = h - track_h - 1.5;
                let track_bg = if args.is_dark {
                    color_rgba(255, 255, 255, 0.09)
                } else {
                    color_rgba(15, 23, 42, 0.10)
                };
                let track_brush = dc.CreateSolidColorBrush(&track_bg, None)?;
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(track_l, track_t, track_r, track_t + track_h),
                        radiusX: 1.25,
                        radiusY: 1.25,
                    },
                    &track_brush,
                );
                let fill_w = ((track_r - track_l) * ratio).max(if ratio > 0.0 { 3.0 } else { 0.0 });
                if fill_w > 0.0 {
                    dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(track_l, track_t, track_l + fill_w, track_t + track_h),
                            radiusX: 1.25,
                            radiusY: 1.25,
                        },
                        &phase_brush,
                    );
                }
            }

            // 6. Timezone Capsule — time/date + sun/moon glyph & UTC offset badge
            ClockAppearance::TimezoneCapsule => {
                let tz_text_w = measure_w(args.tz_label, &fmt_badge_c);
                let badge_w = (10.0 + 4.0 + tz_text_w + 12.0).max(46.0);
                let text_w = time_w.max(if args.date.is_empty() {
                    0.0
                } else {
                    measure_w(args.date, &fmt_date_l)
                });
                let total = text_w + 8.0 + badge_w;
                let start_x = ((w - total) * 0.5).max(9.0);
                let badge_l = (start_x + text_w + 8.0).min(w - badge_w - 6.0);
                let badge_h = 20.0_f32;
                let badge_t = cy - badge_h * 0.5;

                draw_time_date_col(start_x, (badge_l - 4.0).max(start_x + 8.0), args.date);

                let badge_bg = if args.is_dark {
                    color_rgba(255, 255, 255, 0.07)
                } else {
                    color_rgba(15, 23, 42, 0.06)
                };
                let badge_border = if args.is_dark {
                    color_rgba(255, 255, 255, 0.10)
                } else {
                    color_rgba(15, 23, 42, 0.12)
                };
                let bg_brush = dc.CreateSolidColorBrush(&badge_bg, None)?;
                let border_brush = dc.CreateSolidColorBrush(&badge_border, None)?;
                let phase_brush = dc.CreateSolidColorBrush(
                    &color_rgba(phase_rgb.0, phase_rgb.1, phase_rgb.2, 0.96),
                    None,
                )?;
                let badge_rr = D2D1_ROUNDED_RECT {
                    rect: rect(badge_l, badge_t, badge_l + badge_w, badge_t + badge_h),
                    radiusX: 5.0,
                    radiusY: 5.0,
                };
                dc.FillRoundedRectangle(&badge_rr, &bg_brush);
                dc.DrawRoundedRectangle(&badge_rr, &border_brush, 1.0, None);

                // Sun or crescent moon glyph on left of badge
                let gcx = badge_l + 10.0;
                let gcy = cy;
                if is_night {
                    let _ = draw_chip_crescent(
                        &renderer.d2d_factory,
                        dc,
                        gcx,
                        gcy,
                        4.2,
                        phase_rgb,
                        0.96,
                    );
                } else {
                    dc.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: gcx, Y: gcy },
                            radiusX: 2.3,
                            radiusY: 2.3,
                        },
                        &phase_brush,
                        1.2,
                        None,
                    );
                    for deg in (0..360).step_by(45) {
                        let a = (deg as f32).to_radians();
                        dc.DrawLine(
                            Vector2 {
                                X: gcx + a.cos() * 3.4,
                                Y: gcy + a.sin() * 3.4,
                            },
                            Vector2 {
                                X: gcx + a.cos() * 4.7,
                                Y: gcy + a.sin() * 4.7,
                            },
                            &phase_brush,
                            1.0,
                            None,
                        );
                    }
                }

                let tz_l = badge_l + 16.5;
                let fmt_tz_l = renderer.cached_text_format_for_family(
                    design::fonts::scaled_size(9.8),
                    true,
                    1,
                    args.font,
                )?;
                draw_text(
                    args.tz_label,
                    &fmt_tz_l,
                    rect(tz_l, badge_t, badge_l + badge_w - 4.0, badge_t + badge_h),
                    s_brush,
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::second_hand_degrees;

    #[test]
    fn second_hand_angle_matches_exact_second_and_wraps_forward_at_zero() {
        for sec in [0_u8, 1, 15, 30, 45, 59] {
            let expected = f32::from(sec) * 6.0;
            assert_eq!(second_hand_degrees(sec, 0.0), expected);
        }
        // Normal second pulled back by lag.
        assert!((second_hand_degrees(15, 2.5) - 87.5).abs() < 1e-5);
        // Second 0 with lag sits just before 12 o'clock (negative degrees).
        assert!((second_hand_degrees(0, 3.5) - (-3.5)).abs() < 1e-5);
    }
}
