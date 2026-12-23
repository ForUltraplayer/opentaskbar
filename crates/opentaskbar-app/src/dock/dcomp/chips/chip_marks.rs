//! Direct2D painter of the opt-in chip looks.
//!
//! Geometry comes from [`opentaskbar_ui::chip_marks`], which also sizes the chip. This
//! module only resolves inks and mirrors the marks for right-to-left languages.

use crate::dock::dcomp::*;
use opentaskbar_ui::chip_marks::{ChipLayout, ChipMark, MarkAlign, MarkInk, MarkTone};
use windows::Win32::Graphics::Direct2D::{D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, ID2D1SolidColorBrush};

/// Theme inks and card shape the surrounding chip painter already resolved.
pub(super) struct ChipMarkInks<'a> {
    pub primary: &'a ID2D1SolidColorBrush,
    pub secondary: &'a ID2D1SolidColorBrush,
    pub track: &'a ID2D1SolidColorBrush,
    pub divider: &'a ID2D1SolidColorBrush,
    pub palette: &'a design::Palette,
    /// Single ink of every mark while high contrast is on.
    pub system_ink: Option<Rgb>,
    pub is_dark: bool,
    pub card: &'a D2D1_ROUNDED_RECT,
}

impl ChipMarkInks<'_> {
    fn rgb(&self, ink: MarkInk, brand: Rgb) -> Rgb {
        if let Some(ink) = self.system_ink {
            return ink;
        }
        let pal = self.palette;
        match ink {
            MarkInk::Level(rgb) => rgb,
            MarkInk::Brand => brand,
            MarkInk::Primary => pal.text_primary,
            MarkInk::Secondary | MarkInk::Tone(MarkTone::Muted) => pal.text_secondary,
            MarkInk::Tone(MarkTone::Accent) => pal.widget_blue,
            MarkInk::Tone(MarkTone::Night) => pal.widget_blue,
            MarkInk::Tone(MarkTone::Good) => pal.success,
            MarkInk::Tone(MarkTone::Warn) => pal.warning,
            MarkInk::Tone(MarkTone::Alert) => pal.danger,
        }
    }
}

impl DcompEngine {
    /// Paints the marks of a chip body inside `width` x `height` DIPs. `logo` is the
    /// brand mark and colour of a provider chip.
    ///
    /// # Safety
    /// `dc` must be a live render target inside an active draw session.
    pub(super) unsafe fn paint_chip_marks(
        &self,
        dc: &ID2D1RenderTarget,
        chip: &ChipLayout,
        logo: Option<(&'static str, Rgb)>,
        (width, height): (f32, f32),
        inks: &ChipMarkInks<'_>,
        draw_text: &dyn Fn(&str, &IDWriteTextFormat, D2D_RECT_F, &ID2D1SolidColorBrush),
    ) -> Result<()> {
        let is_dark = inks.is_dark;
        // Without a provider logo, the brand is the one of the icon on the chip.
        let brand = logo.map(|(_, brand)| brand).or_else(|| {
            chip.marks.iter().find_map(|mark| match mark {
                ChipMark::Icon { icon, .. } => {
                    Some(super::paint::island_dev_brand_color(*icon, inks.palette))
                }
                _ => None,
            })
        });
        let brand = brand.unwrap_or(inks.palette.text_secondary);
        let level = |ink: MarkInk| inks.rgb(ink, brand);
        let cy = height * 0.5;
        let dir = if chip.mirrored {
            opentaskbar_ui::direction::direction()
        } else {
            opentaskbar_core::i18n::Direction::Ltr
        };
        let mirror = |l: f32, r: f32| opentaskbar_ui::direction::mirror_span(dir, 0.0, width, l, r);
        let mirror_x = |x: f32| mirror(x, x).0;
        let brush = |rgb: Rgb, alpha: f32| {
            // SAFETY: `dc` is a live render target (function contract).
            unsafe { dc.CreateSolidColorBrush(&color_rgba(rgb.0, rgb.1, rgb.2, alpha), None) }
        };

        for mark in &chip.marks {
            match *mark {
                ChipMark::Logo { cx, size } => {
                    let Some((logo, _)) = logo else {
                        continue;
                    };
                    let (cx, half) = (mirror_x(cx), size * 0.5);
                    // SAFETY: `dc` and the factory are live COM objects.
                    unsafe {
                        design::brand_paths::draw_brand_logo(
                            &self.d2d_factory,
                            dc,
                            logo,
                            rect(cx - half, cy - half, cx + half, cy + half),
                            level(MarkInk::Brand),
                            0.98,
                        )?;
                    }
                }
                ChipMark::Glyph {
                    glyph,
                    cx,
                    size,
                    ink,
                } => {
                    // The glyph box is wider than its ink, so its side bearings never wrap.
                    let (cx, half) = (mirror_x(cx), size * 0.7);
                    // High contrast has one ink, so a switched-off icon is fainter instead.
                    let off = ink == MarkInk::Tone(MarkTone::Muted);
                    let alpha = if off && inks.system_ink.is_some() {
                        0.60
                    } else {
                        0.98
                    };
                    // SAFETY: `dc` is a live render target (function contract).
                    unsafe {
                        draw_fluent_str_d2d(
                            self,
                            dc,
                            glyph.encode_utf8(&mut [0; 4]),
                            rect(cx - half, cy - half, cx + half, cy + half),
                            size * chip.scale,
                            level(ink),
                            alpha,
                        )?;
                    }
                }
                ChipMark::Icon {
                    icon,
                    cx,
                    dy,
                    size,
                    ink,
                } => {
                    let (cx, cy, half) = (mirror_x(cx), cy + dy, size * chip.scale * 0.5);
                    let color = if ink == MarkInk::Brand && inks.system_ink.is_none() {
                        super::paint::island_dev_brand_color(icon, inks.palette)
                    } else {
                        level(ink)
                    };
                    // SAFETY: `dc` and the factory are live COM objects.
                    unsafe {
                        design::brand_paths::draw_path_data_logo(
                            &self.d2d_factory,
                            dc,
                            super::paint::island_dev_icon_path(icon),
                            rect(cx - half, cy - half, cx + half, cy + half),
                            color,
                            0.98,
                        )?;
                    }
                }
                ChipMark::Picture {
                    ref icon,
                    cx,
                    size,
                    ink,
                } => {
                    // SAFETY: `dc` and the factory are live COM objects.
                    unsafe {
                        draw_chip_icon(
                            self,
                            &self.d2d_factory,
                            dc,
                            icon,
                            mirror_x(cx),
                            cy,
                            size * chip.scale,
                            level(ink),
                        )?;
                    }
                }
                ChipMark::Dot { cx, radius, ink } => {
                    let fill = brush(level(ink), 0.98)?;
                    let dot = D2D1_ELLIPSE {
                        point: Vector2 {
                            X: mirror_x(cx),
                            Y: cy,
                        },
                        radiusX: radius,
                        radiusY: radius,
                    };
                    // SAFETY: `dc` and the brush are live COM objects.
                    unsafe { dc.FillEllipse(&raw const dot, &fill) };
                }
                ChipMark::Body { ratio, ink } => {
                    let Some(ratio) = ratio.filter(|ratio| *ratio > 0.0) else {
                        continue;
                    };
                    let card = inks.card.rect;
                    let edge = card.left + (card.right - card.left) * ratio;
                    let (l, r) = mirror(card.left, edge);
                    let fill = brush(level(ink), if is_dark { 0.28 } else { 0.22 })?;
                    // SAFETY: `dc` and the brush are live COM objects.
                    unsafe {
                        dc.PushAxisAlignedClip(
                            &rect(l, card.top, r, card.bottom),
                            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        );
                        dc.FillRoundedRectangle(&raw const *inks.card, &fill);
                        dc.PopAxisAlignedClip();
                    }
                }
                ChipMark::Divider { x, height } => {
                    let (l, r) = mirror(x, x + 1.0);
                    // SAFETY: `dc` and the brush are live COM objects.
                    unsafe {
                        dc.FillRectangle(
                            &rect(l, cy - height * 0.5, r, cy + height * 0.5),
                            inks.divider,
                        );
                    }
                }
                ChipMark::Text {
                    ref text,
                    size,
                    bold,
                    align,
                    left,
                    right,
                    dy,
                    ink,
                } => {
                    let size = design::fonts::scaled_size(size) * chip.scale;
                    let align = match align {
                        MarkAlign::Leading => 1,
                        MarkAlign::Trailing => 2,
                        MarkAlign::Center => 0,
                    };
                    let format = self.cached_text_format(size, bold, align)?;
                    let (l, r) = mirror(left, right);
                    let half = size * 0.8;
                    let bounds = rect(l, cy + dy - half, r, cy + dy + half);
                    let toned;
                    let ink = match ink {
                        MarkInk::Primary => inks.primary,
                        MarkInk::Tone(_) => {
                            toned = brush(level(ink), 0.98)?;
                            &toned
                        }
                        _ => inks.secondary,
                    };
                    draw_text(text, &format, bounds, ink);
                }
                ChipMark::Bar {
                    left,
                    right,
                    dy,
                    thickness,
                    ratio,
                    ink,
                } => {
                    let (l, r) = mirror(left, right);
                    // SAFETY: `dc` and the track brush are live COM objects.
                    unsafe {
                        draw_bar(
                            dc,
                            l,
                            cy + dy - thickness * 0.5,
                            r - l,
                            thickness,
                            (thickness * 0.5).min((r - l) * 0.5),
                            ratio.unwrap_or(0.0),
                            0.0,
                            inks.track,
                            level(ink),
                            0.98,
                        )?;
                    }
                }
                ChipMark::Column {
                    left,
                    width: column,
                    height,
                    ratio,
                    ink,
                } => {
                    let (l, r) = mirror(left, left + column);
                    let (top, bottom) = (cy - height * 0.5, cy + height * 0.5);
                    let fill = brush(level(ink), 0.98)?;
                    // SAFETY: `dc` and both brushes are live COM objects.
                    unsafe {
                        let shape = rrect(l, top, r, bottom, column * 0.5);
                        dc.FillRoundedRectangle(&raw const shape, inks.track);
                        if let Some(ratio) = ratio.filter(|ratio| *ratio > 0.0) {
                            let fill_top = bottom - height * ratio;
                            dc.PushAxisAlignedClip(
                                &rect(l, fill_top, r, bottom),
                                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            );
                            dc.FillRoundedRectangle(&raw const shape, &fill);
                            dc.PopAxisAlignedClip();
                        }
                    }
                }
                ChipMark::Pill {
                    left,
                    right,
                    height,
                    ratio,
                    ink,
                } => {
                    let (l, r) = mirror(left, right);
                    let (top, bottom) = (cy - height * 0.5, cy + height * 0.5);
                    // In high contrast the text shares the fill's ink: one faint layer
                    // keeps it readable.
                    let system = inks.system_ink.is_some();
                    let fill = brush(level(ink), if is_dark && !system { 0.38 } else { 0.30 })?;
                    // SAFETY: `dc` and both brushes are live COM objects.
                    unsafe {
                        let shape = rrect(l, top, r, bottom, (height * 0.5).min(8.0));
                        if !system {
                            dc.FillRoundedRectangle(&raw const shape, inks.track);
                        }
                        if let Some(ratio) = ratio.filter(|ratio| *ratio > 0.0) {
                            let (fill_l, fill_r) = mirror(left, left + (right - left) * ratio);
                            dc.PushAxisAlignedClip(
                                &rect(fill_l, top, fill_r, bottom),
                                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            );
                            dc.FillRoundedRectangle(&raw const shape, &fill);
                            dc.PopAxisAlignedClip();
                        }
                    }
                }
                ChipMark::Arc {
                    cx,
                    dy,
                    radius,
                    stroke,
                    half,
                    ratio,
                    ink,
                } => {
                    let center = Vector2 {
                        X: mirror_x(cx),
                        Y: cy + dy,
                    };
                    let (start, extent) = if half {
                        (-std::f32::consts::PI, std::f32::consts::PI)
                    } else {
                        (-std::f32::consts::FRAC_PI_2, std::f32::consts::TAU)
                    };
                    let fill = brush(level(ink), 0.98)?;
                    let arc = |sweep: f32, brush: &ID2D1SolidColorBrush| {
                        // SAFETY: `dc`, the factory and the brush are live COM objects.
                        unsafe {
                            self.stroke_arc(dc, center, radius, stroke, (start, sweep), brush)
                        }
                    };
                    arc(extent, inks.track)?;
                    if let Some(ratio) = ratio.filter(|ratio| *ratio > 0.005) {
                        arc(extent * ratio, &fill)?;
                    }
                }
                ChipMark::Trend {
                    left,
                    right,
                    height,
                    ref points,
                    ink,
                } => {
                    let Some((&first, rest)) =
                        points.split_first().filter(|(_, rest)| !rest.is_empty())
                    else {
                        continue;
                    };
                    // Time runs left to right in every language, like the other charts.
                    let (l, r) = mirror(left, right);
                    let step = (r - l) / rest.len() as f32;
                    let at = |index: usize, value: u16| Vector2 {
                        X: l + step * index as f32,
                        Y: cy + height * (0.5 - f32::from(value) / 1000.0),
                    };
                    let line = brush(level(ink), 0.98)?;
                    // SAFETY: the factory, `dc`, the brush and the stroke style are live.
                    unsafe {
                        let path = self.d2d_factory.CreatePathGeometry()?;
                        let sink = path.Open()?;
                        sink.BeginFigure(at(0, first), D2D1_FIGURE_BEGIN_HOLLOW);
                        for (index, &value) in rest.iter().enumerate() {
                            sink.AddLine(at(index + 1, value));
                        }
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        sink.Close()?;
                        dc.DrawGeometry(&path, &line, 1.6, Some(&self.round_stroke));
                    }
                }
                ChipMark::Days {
                    left,
                    right,
                    height,
                    levels,
                    ink,
                } => {
                    const GAP: f32 = 1.5;
                    // Days run left to right in every language, like the other charts.
                    let (l, r) = mirror(left, right);
                    let count = levels.len() as f32;
                    let column = (r - l - GAP * (count - 1.0)) / count;
                    let bottom = cy + height * 0.5;
                    let fill = brush(level(ink), 0.98)?;
                    for (index, day) in levels.into_iter().enumerate() {
                        let x = l + index as f32 * (column + GAP);
                        let share = f32::from(day.min(4)) / 4.0;
                        // A day without activity keeps a faint stub on the base line.
                        let rise = (height * share).max(2.0);
                        let shape = rrect(x, bottom - rise, x + column, bottom, 1.0);
                        let fill = if day == 0 { inks.track } else { &fill };
                        // SAFETY: `dc` and both brushes are live COM objects.
                        unsafe { dc.FillRoundedRectangle(&raw const shape, fill) };
                    }
                }
                ChipMark::Dial {
                    cx,
                    radius,
                    minute,
                    ink,
                } => {
                    let brush = brush(level(ink), 0.95)?;
                    let center = Vector2 {
                        X: mirror_x(cx),
                        Y: cy,
                    };
                    let turn = f32::from(minute) * std::f32::consts::TAU;
                    let hands = [
                        (turn / 720.0, radius * 0.5, 1.8),
                        (turn / 60.0, radius * 0.76, 1.3),
                    ];
                    // SAFETY: `dc`, the brush and the stroke style are live COM objects.
                    unsafe {
                        dc.DrawEllipse(
                            &D2D1_ELLIPSE {
                                point: center,
                                radiusX: radius,
                                radiusY: radius,
                            },
                            &brush,
                            1.4,
                            None,
                        );
                        for (angle, length, stroke) in hands {
                            let tip = Vector2 {
                                X: center.X + angle.sin() * length,
                                Y: center.Y - angle.cos() * length,
                            };
                            dc.DrawLine(center, tip, &brush, stroke, Some(&self.round_stroke));
                        }
                    }
                }
                ChipMark::Clock { cx, radius } => {
                    let center = Vector2 {
                        X: mirror_x(cx),
                        Y: cy,
                    };
                    let hands = [(0.0, -radius * 0.6), (radius * 0.5, 0.0)];
                    // SAFETY: `dc`, the brush and the stroke style are live COM objects.
                    unsafe {
                        dc.DrawEllipse(
                            &D2D1_ELLIPSE {
                                point: center,
                                radiusX: radius,
                                radiusY: radius,
                            },
                            inks.secondary,
                            1.2,
                            None,
                        );
                        for (x, y) in hands {
                            let tip = Vector2 {
                                X: center.X + x,
                                Y: center.Y + y,
                            };
                            dc.DrawLine(center, tip, inks.secondary, 1.2, Some(&self.round_stroke));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Strokes `sweep` radians clockwise from `start`; a full turn draws an ellipse.
    ///
    /// # Safety
    /// `dc` must be a live render target inside an active draw session.
    unsafe fn stroke_arc(
        &self,
        dc: &ID2D1RenderTarget,
        center: Vector2,
        radius: f32,
        stroke: f32,
        (start, sweep): (f32, f32),
        brush: &ID2D1SolidColorBrush,
    ) -> Result<()> {
        let at = |angle: f32| Vector2 {
            X: center.X + angle.cos() * radius,
            Y: center.Y + angle.sin() * radius,
        };
        // SAFETY: every COM object is owned by this engine or live per the contract.
        unsafe {
            if sweep >= std::f32::consts::TAU * 0.995 {
                let ring = D2D1_ELLIPSE {
                    point: center,
                    radiusX: radius,
                    radiusY: radius,
                };
                dc.DrawEllipse(&raw const ring, brush, stroke, None);
                return Ok(());
            }
            let path = self.d2d_factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(at(start), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: at(start + sweep),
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
            dc.DrawGeometry(&path, brush, stroke, Some(&self.round_stroke));
        }
        Ok(())
    }
}
