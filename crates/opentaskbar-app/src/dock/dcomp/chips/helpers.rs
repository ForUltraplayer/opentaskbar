#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
use crate::dock::dcomp::*;

/// Paints an official-style inline vector brand mark for Gmail or Outlook (or a calm mail mark for Generic).
pub(crate) unsafe fn draw_email_provider_mark(
    dc: &ID2D1DeviceContext,
    cx: f32,
    cy: f32,
    size: f32,
    provider: crate::widgets::telemetry::EmailProvider,
    fallback_rgb: Rgb,
) -> Result<()> {
    let s = size.max(10.0);
    let left = cx - s * 0.5;
    let top = cy - s * 0.42;
    let w = s;
    let h = s * 0.84;
    unsafe {
        match provider {
            crate::widgets::telemetry::EmailProvider::Gmail => {
                // Gmail 5-color M envelope mark (blue left, green right, red center V, amber/crimson shoulders).
                let blue = dc.CreateSolidColorBrush(&color_rgba(0x42, 0x85, 0xf4, 0.98), None)?;
                let green = dc.CreateSolidColorBrush(&color_rgba(0x34, 0xa8, 0x53, 0.98), None)?;
                let red = dc.CreateSolidColorBrush(&color_rgba(0xea, 0x43, 0x35, 0.98), None)?;
                let crimson =
                    dc.CreateSolidColorBrush(&color_rgba(0xc5, 0x22, 0x1f, 0.98), None)?;
                let amber = dc.CreateSolidColorBrush(&color_rgba(0xfb, 0xbc, 0x04, 0.98), None)?;
                let post_w = (w * 0.22).max(2.2);
                let r = (s * 0.11).min(2.0);
                // Left blue post
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left,
                            top: top + h * 0.22,
                            right: left + post_w,
                            bottom: top + h,
                        },
                        radiusX: r,
                        radiusY: r,
                    },
                    &blue,
                );
                // Right green post
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: left + w - post_w,
                            top: top + h * 0.22,
                            right: left + w,
                            bottom: top + h,
                        },
                        radiusX: r,
                        radiusY: r,
                    },
                    &green,
                );
                // Top-left crimson shoulder
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left,
                            top,
                            right: left + post_w,
                            bottom: top + h * 0.42,
                        },
                        radiusX: r,
                        radiusY: r,
                    },
                    &crimson,
                );
                // Top-right amber shoulder
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: left + w - post_w,
                            top,
                            right: left + w,
                            bottom: top + h * 0.42,
                        },
                        radiusX: r,
                        radiusY: r,
                    },
                    &amber,
                );
                // Center red V strokes
                let stroke_w = (s * 0.16).max(2.0);
                let mid_x = cx;
                let mid_y = top + h * 0.56;
                dc.DrawLine(
                    Vector2 {
                        X: left + post_w * 0.65,
                        Y: top + h * 0.16,
                    },
                    Vector2 { X: mid_x, Y: mid_y },
                    &red,
                    stroke_w,
                    None,
                );
                dc.DrawLine(
                    Vector2 {
                        X: left + w - post_w * 0.65,
                        Y: top + h * 0.16,
                    },
                    Vector2 { X: mid_x, Y: mid_y },
                    &red,
                    stroke_w,
                    None,
                );
            }
            crate::widgets::telemetry::EmailProvider::Outlook => {
                // Outlook layered envelope + left dark-blue O tile.
                let sky = dc.CreateSolidColorBrush(&color_rgba(0x28, 0xa8, 0xea, 0.98), None)?;
                let mid = dc.CreateSolidColorBrush(&color_rgba(0x00, 0x78, 0xd4, 0.98), None)?;
                let deep = dc.CreateSolidColorBrush(&color_rgba(0x0f, 0x5e, 0xa8, 0.98), None)?;
                let white = dc.CreateSolidColorBrush(&color_rgba(0xff, 0xff, 0xff, 0.98), None)?;
                let env_l = left + w * 0.28;
                let env_r = left + w;
                let env_t = cy - s * 0.46;
                let env_b = cy + s * 0.46;
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: env_l,
                            top: env_t,
                            right: env_r,
                            bottom: env_b,
                        },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    },
                    &sky,
                );
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: env_l,
                            top: cy - s * 0.02,
                            right: env_r,
                            bottom: env_b,
                        },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    },
                    &mid,
                );
                // Front O tile
                let tile_s = s * 0.54;
                let tile_t = cy - tile_s * 0.5;
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left,
                            top: tile_t,
                            right: left + tile_s,
                            bottom: tile_t + tile_s,
                        },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    },
                    &deep,
                );
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: left + tile_s * 0.5,
                            Y: cy,
                        },
                        radiusX: tile_s * 0.22,
                        radiusY: tile_s * 0.27,
                    },
                    &white,
                    (s * 0.085).max(1.2),
                    None,
                );
            }
            crate::widgets::telemetry::EmailProvider::Generic => {
                let brush = dc.CreateSolidColorBrush(
                    &color_rgba(fallback_rgb.0, fallback_rgb.1, fallback_rgb.2, 0.95),
                    None,
                )?;
                let r = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left,
                        top,
                        right: left + w,
                        bottom: top + h,
                    },
                    radiusX: 2.2,
                    radiusY: 2.2,
                };
                dc.DrawRoundedRectangle(&r, &brush, 1.4, None);
                dc.DrawLine(
                    Vector2 {
                        X: left + 1.5,
                        Y: top + 1.8,
                    },
                    Vector2 { X: cx, Y: cy + 0.5 },
                    &brush,
                    1.3,
                    None,
                );
                dc.DrawLine(
                    Vector2 {
                        X: left + w - 1.5,
                        Y: top + 1.8,
                    },
                    Vector2 { X: cx, Y: cy + 0.5 },
                    &brush,
                    1.3,
                    None,
                );
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_chip_icon(
    engine: &DcompEngine,
    factory: &ID2D1Factory1,
    dc: &ID2D1DeviceContext,
    icon: &WidgetIcon,
    cx: f32,
    cy: f32,
    size_dips: f32,
    color: Rgb,
) -> Result<()> {
    let half = size_dips * 0.6;
    let dest = D2D_RECT_F {
        left: cx - half,
        top: cy - half,
        right: cx + half,
        bottom: cy + half,
    };
    unsafe {
        match icon {
            WidgetIcon::Glyph(code) => {
                let glyph = char::from_u32(u32::from(*code)).unwrap_or('?').to_string();
                draw_fluent_str_d2d(engine, dc, &glyph, dest, size_dips, color, 0.96)
            }
            WidgetIcon::PathData(data) => {
                design::brand_paths::draw_path_data_logo(factory, dc, data, dest, color, 0.96)
            }
            WidgetIcon::Lucide { name, scale, style } => {
                let path =
                    design::icons::lucide(name).ok_or(windows::Win32::Foundation::E_INVALIDARG)?;
                match style {
                    LucideStyle::Outline => design::brand_paths::draw_path_data_stroke(
                        factory,
                        dc,
                        path,
                        dest,
                        color,
                        &engine.round_stroke,
                        scale.factor(),
                    ),
                    LucideStyle::Fill => design::brand_paths::draw_path_data_fill_scaled(
                        factory,
                        dc,
                        path,
                        dest,
                        color,
                        1.0,
                        scale.factor(),
                    ),
                }
            }
            WidgetIcon::Asset(path) => {
                if let Some(decoded) = crate::widgets::widget_icons::load_bgra(path) {
                    let (w, h, pixels) = &*decoded;
                    let props = D2D1_BITMAP_PROPERTIES1 {
                        pixelFormat: D2D1_PIXEL_FORMAT {
                            format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                        },
                        dpiX: 96.0,
                        dpiY: 96.0,
                        ..Default::default()
                    };
                    let Some(pitch) = bgra_upload_pitch(*w, *h, pixels.len()) else {
                        // Malformed dimensions could overflow the pitch or read
                        // past the buffer; fall back to the glyph instead.
                        return draw_fluent_str_d2d(
                            engine, dc, "\u{E81E}", dest, size_dips, color, 0.96,
                        );
                    };
                    let bitmap = dc.CreateBitmap(
                        D2D_SIZE_U {
                            width: *w,
                            height: *h,
                        },
                        Some(pixels.as_ptr().cast()),
                        pitch,
                        &props,
                    )?;
                    dc.DrawBitmap(
                        &bitmap,
                        Some(&dest),
                        1.0,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        None,
                        None,
                    );
                    Ok(())
                } else {
                    // A missing or malformed asset must never blank the chip.
                    draw_fluent_str_d2d(
                        engine,
                        dc,
                        icons::glyph_for_icon(AppIcon::Layers),
                        dest,
                        size_dips,
                        color,
                        0.96,
                    )
                }
            }
        }
    }
}

/// Antialiased crescent moon built from two combined ellipse geometries, used as the
/// leading Prayer chip glyph and inside the trailing micro-celestial motif.
pub unsafe fn draw_chip_crescent(
    factory: &ID2D1Factory1,
    dc: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    radius: f32,
    color: Rgb,
    alpha: f32,
) -> Result<()> {
    unsafe {
        let outer = factory.CreateEllipseGeometry(&D2D1_ELLIPSE {
            point: Vector2 { X: cx, Y: cy },
            radiusX: radius,
            radiusY: radius,
        })?;
        let cutout = factory.CreateEllipseGeometry(&D2D1_ELLIPSE {
            point: Vector2 {
                X: cx + radius * 0.44,
                Y: cy - radius * 0.24,
            },
            radiusX: radius * 0.86,
            radiusY: radius * 0.86,
        })?;
        let crescent: ID2D1PathGeometry = factory.CreatePathGeometry()?.into();
        let sink = crescent.Open()?;
        outer.CombineWithGeometry(&cutout, D2D1_COMBINE_MODE_EXCLUDE, None, 0.25, &sink)?;
        sink.Close()?;
        let brush =
            dc.CreateSolidColorBrush(&color_rgba(color.0, color.1, color.2, alpha), None)?;
        dc.FillGeometry(&crescent, &brush, None);
        Ok(())
    }
}
