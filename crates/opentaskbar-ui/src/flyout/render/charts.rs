//! Direct2D chart primitives shared by the System Indicators, Network Traffic
//! and Storage flyout blocks: gradient area fills, dashed hover crosshairs,
//! tooltip pills and segmented capacity bars.
use crate::flyout::*;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_CAP_STYLE_FLAT, D2D1_DASH_STYLE_CUSTOM, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LAYER_PARAMETERS, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES1, ID2D1StrokeStyle,
};
use windows_numerics::{Matrix3x2, Vector2};

/// Draws a normalized (`0.0..=1.0`) area-filled curve inside `plot`
/// `(left, top, right, bottom)`: a vertical accent gradient fill under the
/// curve plus a crisp accent stroke. Empty or degenerate input draws nothing.
pub(crate) fn draw_area_curve(
    d2d: &DcD2d,
    samples: &[f32],
    plot: (f32, f32, f32, f32),
    accent: Rgb,
    fill_top: f32,
    fill_bottom: f32,
    stroke_w: f32,
) {
    let (left, top, right, bottom) = plot;
    let count = samples.len();
    if count == 0 || right <= left || bottom <= top {
        return;
    }
    let x_for = |index: usize| -> f32 {
        if count == 1 {
            left
        } else {
            left + index as f32 / (count - 1) as f32 * (right - left)
        }
    };
    let y_for = |value: f32| -> f32 { bottom - value.clamp(0.0, 1.0) * (bottom - top) };
    let factory = d2d.factory();
    let target = d2d.target();
    // SAFETY: geometries and brushes are created from, and drawn on, the live
    // render target of this paint pass; every failure path returns early.
    unsafe {
        let Ok(area) = factory.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = area.Open() else {
            return;
        };
        sink.BeginFigure(
            Vector2 {
                X: x_for(0),
                Y: bottom,
            },
            D2D1_FIGURE_BEGIN_FILLED,
        );
        sink.AddLine(Vector2 {
            X: x_for(0),
            Y: y_for(samples[0]),
        });
        for (index, &sample) in samples.iter().enumerate().skip(1) {
            sink.AddLine(Vector2 {
                X: x_for(index),
                Y: y_for(sample),
            });
        }
        sink.AddLine(Vector2 {
            X: x_for(count - 1),
            Y: bottom,
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        let _ = sink.Close();

        let Ok(stops) = target.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: d2d_rgba(accent, fill_top),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: d2d_rgba(accent, fill_bottom),
                },
            ],
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        ) else {
            return;
        };
        let Ok(fill) = target.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: 0.0, Y: top },
                endPoint: Vector2 { X: 0.0, Y: bottom },
            },
            None,
            &stops,
        ) else {
            return;
        };
        target.FillGeometry(&area, &fill, None);

        let Ok(curve) = factory.CreatePathGeometry() else {
            return;
        };
        let Ok(curve_sink) = curve.Open() else {
            return;
        };
        curve_sink.BeginFigure(
            Vector2 {
                X: x_for(0),
                Y: y_for(samples[0]),
            },
            D2D1_FIGURE_BEGIN_HOLLOW,
        );
        for (index, &sample) in samples.iter().enumerate().skip(1) {
            curve_sink.AddLine(Vector2 {
                X: x_for(index),
                Y: y_for(sample),
            });
        }
        curve_sink.EndFigure(D2D1_FIGURE_END_OPEN);
        let _ = curve_sink.Close();
        let Ok(brush) = target.CreateSolidColorBrush(&d2d_rgba(accent, 1.0), None) else {
            return;
        };
        target.DrawGeometry(&curve, &brush, stroke_w, None);
    }
}

/// Draws a dashed vertical inspection guide from `top` to `bottom` at `x`.
pub(crate) fn draw_dashed_vline(
    d2d: &DcD2d,
    x: f32,
    top: f32,
    bottom: f32,
    accent: Rgb,
    alpha: f32,
) {
    if bottom <= top {
        return;
    }
    let factory = d2d.factory();
    let target = d2d.target();
    // SAFETY: the stroke style and brush are created from, and used on, the
    // live render target of this paint pass.
    unsafe {
        let Ok(style) = factory.CreateStrokeStyle(
            &D2D1_STROKE_STYLE_PROPERTIES1 {
                dashStyle: D2D1_DASH_STYLE_CUSTOM,
                dashCap: D2D1_CAP_STYLE_FLAT,
                startCap: D2D1_CAP_STYLE_FLAT,
                endCap: D2D1_CAP_STYLE_FLAT,
                ..Default::default()
            },
            Some(&[3.0, 3.0]),
        ) else {
            return;
        };
        let style: ID2D1StrokeStyle = style.into();
        let Ok(brush) = target.CreateSolidColorBrush(&d2d_rgba(accent, alpha), None) else {
            return;
        };
        target.DrawLine(
            Vector2 { X: x, Y: top },
            Vector2 { X: x, Y: bottom },
            &brush,
            1.0,
            Some(&style),
        );
    }
}

/// Draws a floating tooltip pill centered on `center_x` (clamped inside
/// `[clamp_left, clamp_right]`) with its top at `top`. Returns the pill height.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_tooltip_pill(
    d2d: &mut DcD2d,
    text: &str,
    center_x: f32,
    top: f32,
    clamp_left: f32,
    clamp_right: f32,
    is_dark: bool,
    dpi: f32,
    border: D2D1_COLOR_F,
) -> f32 {
    let sf = |value: f32| value * dpi;
    let font = sf(11.0);
    let pad_x = sf(8.0);
    let height = sf(20.0);
    let text_w = d2d.measure_text_width(text, font, DWRITE_FONT_WEIGHT_MEDIUM, true);
    let width = (text_w + pad_x * 2.0).max(sf(28.0));
    let half = width * 0.5;
    let lo = clamp_left + half;
    let hi = clamp_right - half;
    let cx = if lo > hi {
        (clamp_left + clamp_right) * 0.5
    } else {
        center_x.clamp(lo, hi)
    };
    let left = cx - half;
    let radius = sf(6.0);
    let fill = if is_dark {
        d2d_rgba((0x10, 0x13, 0x17), 1.0)
    } else {
        d2d_rgba((0xff, 0xff, 0xff), 1.0)
    };
    d2d.fill_rrect_bordered(
        left,
        top,
        left + width,
        top + height,
        radius,
        fill,
        border,
        1.0,
    );
    d2d.draw_text(
        text,
        d2d_rect(left + pad_x, top, left + width - pad_x, top + height),
        font,
        DWRITE_FONT_WEIGHT_MEDIUM,
        TextAlign::Center,
        d2d_rgba(
            if is_dark {
                (0xf2, 0xf4, 0xf8)
            } else {
                (0x18, 0x1b, 0x22)
            },
            1.0,
        ),
        true,
    );
    height
}

/// Draws a rounded track with two proportional segments: used capacity then
/// reclaimable capacity, each clamped so their sum never exceeds the track.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_segmented_bar(
    d2d: &DcD2d,
    rect: (f32, f32, f32, f32),
    radius: f32,
    used_ratio: f32,
    reclaimable_ratio: f32,
    used_tone: Rgb,
    reclaimable_tone: Rgb,
    track: D2D1_COLOR_F,
) {
    let (left, top, right, bottom) = rect;
    if right <= left || bottom <= top {
        return;
    }
    d2d.fill_rrect(left, top, right, bottom, radius, track);
    let width = right - left;
    let used = used_ratio.clamp(0.0, 1.0);
    let reclaimable = reclaimable_ratio.clamp(0.0, 1.0 - used);
    let used_w = width * used;
    let reclaim_w = width * reclaimable;
    if used_w <= 0.0 && reclaim_w <= 0.0 {
        return;
    }
    let bounds = d2d_rect(left, top, right, bottom);
    let rr = D2D1_ROUNDED_RECT {
        rect: bounds,
        radiusX: radius,
        radiusY: radius,
    };
    let factory = d2d.factory();
    let target = d2d.target();
    // SAFETY: geometry mask and layer belong to the live DC render target of this
    // paint pass, and `PopLayer` + `ManuallyDrop::drop` always execute before return.
    let clipped = unsafe {
        if let (Ok(mask), Ok(layer)) = (
            factory.CreateRoundedRectangleGeometry(&rr),
            target.CreateLayer(None),
        ) {
            let mut params = D2D1_LAYER_PARAMETERS {
                contentBounds: bounds,
                geometricMask: std::mem::ManuallyDrop::new(Some(mask.into())),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                ..Default::default()
            };
            target.PushLayer(&params, &layer);
            if used_w > 0.0 {
                d2d.fill_rect(left, top, left + used_w, bottom, d2d_rgba(used_tone, 1.0));
            }
            if reclaim_w > 0.0 {
                let start = left + used_w;
                let end = (start + reclaim_w).min(right);
                d2d.fill_rect(start, top, end, bottom, d2d_rgba(reclaimable_tone, 1.0));
            }
            target.PopLayer();
            std::mem::ManuallyDrop::drop(&mut params.geometricMask);
            true
        } else {
            false
        }
    };
    if !clipped {
        if used_w > 0.0 {
            d2d.fill_rrect(
                left,
                top,
                left + used_w,
                bottom,
                radius.min(used_w * 0.5),
                d2d_rgba(used_tone, 1.0),
            );
        }
        if reclaim_w > 0.0 {
            let start = left + used_w;
            let end = (start + reclaim_w).min(right);
            d2d.fill_rrect(
                start,
                top,
                end,
                bottom,
                radius.min(reclaim_w * 0.5),
                d2d_rgba(reclaimable_tone, 1.0),
            );
        }
    }
}
