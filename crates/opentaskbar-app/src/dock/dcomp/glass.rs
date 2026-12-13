#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
use crate::dock::dcomp::*;
use windows::Win32::Graphics::DirectComposition::{
    DCOMPOSITION_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, DCOMPOSITION_BORDER_MODE_HARD,
};

/// Contrast halo drawn behind a single-colour glyph icon, as its own surface
/// on a visual behind the glyph visual. Sized and positioned exactly like the
/// glyph surface, so it inherits the glyph node's transform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlyphHalo {
    /// Slate silhouette behind a light glyph that sits on a light pill.
    Dark,
    /// White silhouette behind a dark glyph that sits on a dark pill.
    Light,
}

/// Picks the halo a glyph tone needs against the current pill tone. A glyph
/// that already contrasts with the pill gets none, so dark pills show white
/// logos bare and light pills show black glyphs bare.
#[must_use]
pub fn glyph_halo(
    tone: opentaskbar_platform::icon_cache::GlyphTone,
    pill_is_dark: bool,
) -> Option<GlyphHalo> {
    use opentaskbar_platform::icon_cache::GlyphTone;
    match (tone, pill_is_dark) {
        (GlyphTone::Light, false) => Some(GlyphHalo::Dark),
        (GlyphTone::Dark, true) => Some(GlyphHalo::Light),
        _ => None,
    }
}

impl DcompEngine {
    pub(crate) fn draw_surface(
        &self,
        width: u32,
        height: u32,
        draw_fn: impl FnOnce(&ID2D1DeviceContext, f32, f32) -> Result<()>,
    ) -> Result<IDCompositionSurface> {
        let w = width.max(1);
        let h = height.max(1);
        let surface = unsafe {
            self.dcomp_device.CreateSurface(
                w,
                h,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_ALPHA_MODE_PREMULTIPLIED,
            )?
        };
        let mut offset = POINT::default();
        let dc: ID2D1DeviceContext = unsafe { surface.BeginDraw(None, &mut offset)? };
        unsafe {
            dc.SetDpi(96.0, 96.0);
            dc.SetTextAntialiasMode(
                windows::Win32::Graphics::Direct2D::D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
            );
            dc.SetTransform(&Matrix3x2::translation(offset.x as f32, offset.y as f32));
            dc.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }
        let draw_res = draw_fn(&dc, w as f32, h as f32);
        let end_res = unsafe { surface.EndDraw() };
        if let Err(ref err) = end_res {
            opentaskbar_core::log::error(format!(
                "DirectComposition EndDraw failed ({w}x{h}): {err}"
            ));
        }
        draw_res?;
        end_res?;
        Ok(surface)
    }

    /// Creates a 3-piece horizontal pill (left cap, 1px stretchable center, right cap) so
    /// widening/narrowing the dock pill during fisheye never redraws any GPU texture.
    /// Includes a subtle vertical depth gradient and a top-edge specular inner highlight.
    /// A flat fill omits the gradient and specular highlight. The explicit border is independent.
    #[allow(clippy::too_many_arguments)]
    pub fn create_pill_nodes(
        &self,
        radius_px: f32,
        pill_h_px: f32,
        bg: (u8, u8, u8, f32),
        border: (u8, u8, u8, f32),
        dpi: f32,
        border_width_dips: f32,
        flat: bool,
    ) -> Result<PillNodes> {
        let h = pill_h_px.ceil().max(4.0) as u32;
        let r = radius_px.clamp(0.0, (pill_h_px * 0.5).max(0.0));
        let cap_w = (r.ceil() as u32).max(2);
        let bw = dpi.max(1.0);
        let stroke_w = (border_width_dips * dpi).max(0.0);
        let half_bw = if border.3 > 0.0 { bw.max(stroke_w) } else { bw } * 0.5;
        let is_dark = (u16::from(bg.0) + u16::from(bg.1) + u16::from(bg.2)) < 384;
        let top_bg = if flat {
            color_rgba(bg.0, bg.1, bg.2, bg.3)
        } else {
            color_rgba(
                bg.0.saturating_add(if is_dark { 10 } else { 6 }),
                bg.1.saturating_add(if is_dark { 10 } else { 6 }),
                bg.2.saturating_add(if is_dark { 12 } else { 6 }),
                bg.3,
            )
        };
        let bot_bg = color_rgba(bg.0, bg.1, bg.2, bg.3);
        let bd_col = color_rgba(border.0, border.1, border.2, border.3);
        let spec_alpha = if flat || bg.3 <= 0.0 {
            0.0_f32
        } else if is_dark {
            0.14_f32
        } else {
            0.72_f32
        };
        let spec_col = color_rgba(0xff, 0xff, 0xff, spec_alpha);

        let make_spec_grad = |dc: &ID2D1DeviceContext, fh: f32| unsafe {
            linear_grad_brush(
                dc,
                (0.0, half_bw + bw),
                (0.0, (fh * 0.62).max(half_bw + bw + 1.0)),
                &[
                    (0.0, color_rgba(0xff, 0xff, 0xff, spec_alpha)),
                    (0.55, color_rgba(0xff, 0xff, 0xff, spec_alpha * 0.36)),
                    (1.0, color_rgba(0xff, 0xff, 0xff, 0.0)),
                ],
            )
        };
        let make_grad = |dc: &ID2D1DeviceContext, fh: f32| unsafe {
            linear_grad_brush(dc, (0.0, 0.0), (0.0, fh), &[(0.0, top_bg), (1.0, bot_bg)])
        };
        let draw_cap = |is_left: bool| {
            self.draw_surface(cap_w, h, |dc, w, fh| unsafe {
                let bg_brush = make_grad(dc, fh)?;
                let bd_brush = dc.CreateSolidColorBrush(&bd_col, None)?;
                let spec_brush = make_spec_grad(dc, fh)?;
                let (ol, or, il, ir) = if is_left {
                    (half_bw, w + r * 2.0, half_bw + bw, w + r * 2.0)
                } else {
                    (-(r * 2.0), w - half_bw, -(r * 2.0), w - half_bw - bw)
                };
                let rr = rrect(ol, half_bw, or, fh - half_bw, r);
                let inner_rr = rrect(il, half_bw + bw, ir, fh - half_bw - bw, (r - bw).max(1.0));
                dc.PushAxisAlignedClip(
                    &rect(0.0, 0.0, w, fh),
                    windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                dc.FillRoundedRectangle(&rr, &bg_brush);
                if spec_alpha > 0.0 {
                    dc.DrawRoundedRectangle(&inner_rr, &spec_brush, bw, None);
                }
                if border.3 > 0.0 && stroke_w > 0.0 {
                    dc.DrawRoundedRectangle(&rr, &bd_brush, stroke_w, None);
                }
                dc.PopAxisAlignedClip();
                Ok(())
            })
        };

        let left_surf = draw_cap(true)?;
        let center_surf = self.draw_surface(1, h, |dc, _w, fh| unsafe {
            let bg_brush = make_grad(dc, fh)?;
            let bd_brush = dc.CreateSolidColorBrush(&bd_col, None)?;
            let spec_brush = dc.CreateSolidColorBrush(&spec_col, None)?;
            dc.FillRectangle(&rect(0.0, half_bw, 1.0, fh - half_bw), &bg_brush);
            if spec_alpha > 0.0 {
                dc.DrawLine(
                    Vector2 {
                        X: 0.0,
                        Y: half_bw + bw,
                    },
                    Vector2 {
                        X: 1.0,
                        Y: half_bw + bw,
                    },
                    &spec_brush,
                    bw,
                    None,
                );
            }
            if border.3 > 0.0 && stroke_w > 0.0 {
                for y in [half_bw, fh - half_bw] {
                    dc.DrawLine(
                        Vector2 { X: 0.0, Y: y },
                        Vector2 { X: 1.0, Y: y },
                        &bd_brush,
                        stroke_w,
                        None,
                    );
                }
            }
            Ok(())
        })?;
        let right_surf = draw_cap(false)?;

        let left = self.create_node()?;
        let center = self.create_node()?;
        let right = self.create_node()?;
        // The rounded outline already has Direct2D antialiasing in the textures.
        // Antialiasing the visual edges independently can expose the desktop at
        // the cap/center joins. The center has only one texel along the stretch
        // axis, so it does not need linear interpolation either.
        // SAFETY: These visuals were created on this UI thread above.
        unsafe {
            for node in [&left, &center, &right] {
                node.visual.SetBorderMode(DCOMPOSITION_BORDER_MODE_HARD)?;
            }
            center.visual.SetBitmapInterpolationMode(
                DCOMPOSITION_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
            )?;
        }
        left.set_content(Some(&left_surf));
        center.set_content(Some(&center_surf));
        right.set_content(Some(&right_surf));

        Ok(PillNodes {
            left,
            center,
            right,
            cap_w_px: cap_w as f32,
        })
    }

    pub fn create_rounded_rect_surface(
        &self,
        width: u32,
        height: u32,
        radius: f32,
        rgba: (u8, u8, u8, f32),
    ) -> Result<IDCompositionSurface> {
        let col = color_rgba(rgba.0, rgba.1, rgba.2, rgba.3);
        self.draw_surface(width, height, |dc, w, h| unsafe {
            let brush = dc.CreateSolidColorBrush(&col, None)?;
            let rx = radius.min(w * 0.5);
            let ry = radius.min(h * 0.5);
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w,
                    bottom: h,
                },
                radiusX: rx,
                radiusY: ry,
            };
            dc.FillRoundedRectangle(&rr, &brush);
            Ok(())
        })
    }

    pub(crate) fn create_keyboard_focus_surface(
        &self,
        width: u32,
        height: u32,
        margin_px: f32,
        stroke_px: f32,
        radius_px: f32,
        color: crate::design::Rgb,
    ) -> Result<IDCompositionSurface> {
        self.draw_surface(width, height, |dc, w, h| unsafe {
            let brush =
                dc.CreateSolidColorBrush(&color_rgba(color.0, color.1, color.2, 1.0), None)?;
            let inset = margin_px + stroke_px * 0.5;
            let shape = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: inset,
                    top: inset,
                    right: (w - inset).max(inset),
                    bottom: (h - inset).max(inset),
                },
                radiusX: radius_px.min(w * 0.5),
                radiusY: radius_px.min(h * 0.5),
            };
            dc.DrawRoundedRectangle(&shape, &brush, stroke_px, None);
            Ok(())
        })
    }

    pub fn create_icon_bubble_surface(
        &self,
        size_px: u32,
        radius_px: f32,
        rgb: (u8, u8, u8),
        opacity: f32,
        frosted: bool,
    ) -> Result<IDCompositionSurface> {
        let opacity = opacity.clamp(0.0, 1.0);
        let (red, green, blue) = rgb;
        self.draw_surface(size_px, size_px, |dc, w, h| {
            // SAFETY: draw_surface supplies the live D2D device context for this surface.
            unsafe {
                let inset = 0.6;
                let radius = radius_px.min(w * 0.5).min(h * 0.5);
                let shape = rrect(
                    inset,
                    inset,
                    w - inset,
                    h - inset,
                    (radius - inset).max(0.0),
                );
                if frosted {
                    let fill = linear_grad_brush(
                        dc,
                        (0.0, 0.0),
                        (0.0, h),
                        &[
                            (
                                0.0,
                                color_rgba(
                                    red.saturating_add(40),
                                    green.saturating_add(40),
                                    blue.saturating_add(40),
                                    opacity,
                                ),
                            ),
                            (1.0, color_rgba(red, green, blue, opacity * 0.7)),
                        ],
                    )?;
                    dc.FillRoundedRectangle(&shape, &fill);
                } else {
                    let fill =
                        dc.CreateSolidColorBrush(&color_rgba(red, green, blue, opacity), None)?;
                    dc.FillRoundedRectangle(&shape, &fill);
                }
                let rim = linear_grad_brush(
                    dc,
                    (0.0, 0.0),
                    (0.0, h),
                    &[
                        (0.0, color_rgba(255, 255, 255, opacity * 0.66)),
                        (1.0, color_rgba(255, 255, 255, opacity * 0.15)),
                    ],
                )?;
                dc.DrawRoundedRectangle(&shape, &rim, 1.2, None);
                Ok(())
            }
        })
    }

    /// Layered luminous glass pill backdrop for system shell buttons (Start / Search / Task View /
    /// Recycle Bin / Tray): replaces flat hover boxes with a subtle accent-tinted gradient,
    /// crisp inner hairline, and top specular rim distinct from app-icon fisheye.
    pub fn create_shell_pill_surface(
        &self,
        size: u32,
        radius: f32,
        base_rgba: (u8, u8, u8, f32),
        is_dark: bool,
        pressed: bool,
        accent: (u8, u8, u8),
    ) -> Result<IDCompositionSurface> {
        self.draw_surface(size, size, |dc, w, h| unsafe {
            let rx = radius.min(w * 0.5);
            let ry = radius.min(h * 0.5);
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: 0.5,
                    top: 0.5,
                    right: w - 0.5,
                    bottom: h - 0.5,
                },
                radiusX: rx,
                radiusY: ry,
            };
            let top_alpha = if pressed {
                (base_rgba.3 * 1.15).clamp(0.14, 0.42)
            } else {
                (base_rgba.3 * 1.35).clamp(0.12, 0.34)
            };
            let bot_alpha = (base_rgba.3 * 0.72).clamp(0.05, 0.24);
            let fill = linear_grad_brush(
                dc,
                (0.0, 0.0),
                (0.0, h),
                &[
                    (
                        0.0,
                        color_rgba(base_rgba.0, base_rgba.1, base_rgba.2, top_alpha),
                    ),
                    (
                        1.0,
                        color_rgba(base_rgba.0, base_rgba.1, base_rgba.2, bot_alpha),
                    ),
                ],
            )?;
            dc.FillRoundedRectangle(&rr, &fill);

            // Subtle accent-tinted specular sheen along the upper half on hover.
            if !pressed {
                let tint = linear_grad_brush(
                    dc,
                    (0.0, 0.0),
                    (0.0, h * 0.65),
                    &[
                        (
                            0.0,
                            color_rgba(
                                accent.0,
                                accent.1,
                                accent.2,
                                if is_dark { 0.20 } else { 0.14 },
                            ),
                        ),
                        (1.0, color_rgba(accent.0, accent.1, accent.2, 0.0)),
                    ],
                )?;
                dc.FillRoundedRectangle(&rr, &tint);
            }

            let rim = linear_grad_brush(
                dc,
                (0.0, 0.0),
                (0.0, h),
                &[
                    (
                        0.0,
                        if is_dark {
                            color_rgba(0xff, 0xff, 0xff, if pressed { 0.16 } else { 0.30 })
                        } else {
                            color_rgba(0xff, 0xff, 0xff, if pressed { 0.30 } else { 0.62 })
                        },
                    ),
                    (
                        1.0,
                        if is_dark {
                            color_rgba(
                                accent.0,
                                accent.1,
                                accent.2,
                                if pressed { 0.12 } else { 0.20 },
                            )
                        } else {
                            color_rgba(0x00, 0x00, 0x00, if pressed { 0.14 } else { 0.10 })
                        },
                    ),
                ],
            )?;
            dc.DrawRoundedRectangle(&rr, &rim, 1.0, None);
            Ok(())
        })
    }

    pub fn create_shell_glyph_surface(
        &self,
        kind: ShellGlyph,
        size_px: u32,
        is_dark: bool,
    ) -> Result<IDCompositionSurface> {
        self.create_tinted_shell_glyph_surface(kind, size_px, is_dark, None)
    }

    /// Same as `create_shell_glyph_surface`, in `tint` instead of the theme
    /// colour when one is given.
    pub fn create_tinted_shell_glyph_surface(
        &self,
        kind: ShellGlyph,
        size_px: u32,
        is_dark: bool,
        tint: Option<design::tokens::Rgba>,
    ) -> Result<IDCompositionSurface> {
        let pal = design::active_palette(is_dark);

        self.draw_surface(size_px, size_px, |dc, w, h| unsafe {
            if kind == ShellGlyph::Start {
                // Crisp Windows 11 4-pane logo with diagonal sky-to-azure gradient.
                let s = w / 24.0;
                // The user's own colour paints the logo flat. Otherwise a theme pack
                // or editor `WindowsLogoBrush` repaints it in its colours.
                let custom_stops = tint.map(|c| {
                    let color = color_rgba(c.r, c.g, c.b, f32::from(c.a) / 255.0);
                    vec![
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color,
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color,
                        },
                    ]
                });
                let stops = custom_stops
                    .or_else(themed_windows_logo_stops)
                    .unwrap_or_else(|| {
                        if is_dark {
                            vec![
                                D2D1_GRADIENT_STOP {
                                    position: 0.0,
                                    color: color_rgba(0x60, 0xcd, 0xff, 1.0),
                                },
                                D2D1_GRADIENT_STOP {
                                    position: 1.0,
                                    color: color_rgba(0x00, 0x78, 0xd4, 1.0),
                                },
                            ]
                        } else {
                            vec![
                                D2D1_GRADIENT_STOP {
                                    position: 0.0,
                                    color: color_rgba(0x00, 0x95, 0xf6, 1.0),
                                },
                                D2D1_GRADIENT_STOP {
                                    position: 1.0,
                                    color: color_rgba(0x00, 0x5f, 0xb8, 1.0),
                                },
                            ]
                        }
                    });
                let coll = dc.CreateGradientStopCollection(
                    &stops,
                    D2D1_COLOR_SPACE_SRGB,
                    D2D1_COLOR_SPACE_SRGB,
                    D2D1_BUFFER_PRECISION_8BPC_UNORM,
                    D2D1_EXTEND_MODE_CLAMP,
                    D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
                )?;
                let brush = dc.CreateLinearGradientBrush(
                    &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: Vector2 {
                            X: 2.5 * s,
                            Y: 2.5 * s,
                        },
                        endPoint: Vector2 {
                            X: 21.5 * s,
                            Y: 21.5 * s,
                        },
                    },
                    None,
                    &coll,
                )?;
                let rects = [(2.5, 2.5), (12.8, 2.5), (2.5, 12.8), (12.8, 12.8)];
                for (x, y) in rects {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x * s,
                            top: y * s,
                            right: (x + 8.7) * s,
                            bottom: (y + 8.7) * s,
                        },
                        radiusX: 1.6 * s,
                        radiusY: 1.6 * s,
                    };
                    dc.FillRoundedRectangle(&rr, &brush);
                }
                return Ok(());
            }

            let app_icon = match kind {
                ShellGlyph::Start => unreachable!(),
                ShellGlyph::Search => AppIcon::Search,
                ShellGlyph::TaskView => AppIcon::TaskView,
                ShellGlyph::TrayChevron => AppIcon::TrayChevron,
                ShellGlyph::RecycleBinEmpty => AppIcon::RecycleBinEmpty,
                ShellGlyph::RecycleBinFull => AppIcon::RecycleBinFull,
            };
            let theme_color = if kind == ShellGlyph::RecycleBinFull {
                pal.accent
            } else {
                pal.text_primary
            };
            let (color, alpha) = tint.map_or((theme_color, 0.96), |c| {
                ((c.r, c.g, c.b), 0.96 * f32::from(c.a) / 255.0)
            });
            let glyph_size = (w * 0.78).max(12.0);
            draw_fluent_glyph_d2d(
                self,
                dc,
                app_icon,
                D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w,
                    bottom: h,
                },
                glyph_size,
                color,
                alpha,
            )?;
            Ok(())
        })
    }

    /// Pure artwork surface for an extracted icon: no disc, no halo baked in.
    /// Contrast help for single-colour glyphs lives on the separate
    /// [`Self::create_glyph_backdrop_surface`] layer behind this surface, so
    /// pictorial artwork (folders, Recycle Bin, document icons) can never
    /// pick up a square behind it.
    pub fn create_app_icon_surface(&self, raw: &RawIcon) -> Result<IDCompositionSurface> {
        self.create_scaled_icon_surface(raw, raw.width, raw.height)
    }

    /// Draws `raw` scaled into an `out_w x out_h` px surface (e.g. an app overlay badge at dock DPI).
    pub fn create_scaled_icon_surface(
        &self,
        raw: &RawIcon,
        out_w: u32,
        out_h: u32,
    ) -> Result<IDCompositionSurface> {
        // Convert straight BGRA32 to premultiplied BGRA32 once at upload time.
        let mut premul = raw.pixels.to_vec();
        for px in premul.as_chunks_mut::<4>().0 {
            let a = u16::from(px[3]);
            if a == 0 {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
            } else if a < 255 {
                px[0] = ((u16::from(px[0]) * a + 127) / 255) as u8;
                px[1] = ((u16::from(px[1]) * a + 127) / 255) as u8;
                px[2] = ((u16::from(px[2]) * a + 127) / 255) as u8;
            }
        }
        self.create_premultiplied_bitmap_surface(
            &premul,
            raw.width.max(1),
            raw.height.max(1),
            out_w.max(1),
            out_h.max(1),
        )
    }

    /// Silhouette halo surface for a glyph icon: the icon's alpha shape
    /// dilated by ~3% of its edge, filled with the halo colour. Same pixel
    /// size as the glyph surface so both visuals share one transform; the
    /// dock composites this behind the glyph, never baked into it.
    pub fn create_glyph_backdrop_surface(
        &self,
        raw: &RawIcon,
        halo: GlyphHalo,
    ) -> Result<IDCompositionSurface> {
        let (w, h) = (raw.width.max(1), raw.height.max(1));
        let radius = (w.min(h) / 32).clamp(1, 4);
        let silhouette =
            opentaskbar_platform::icon_cache::dilated_alpha_silhouette(&raw.pixels, w, h, radius);
        // Halo colour in straight BGRA plus its straight-alpha scale.
        let (hb, hg, hr, scale) = match halo {
            GlyphHalo::Dark => (0x55u16, 0x41u16, 0x33u16, 0.92f64),
            GlyphHalo::Light => (0xffu16, 0xffu16, 0xffu16, 0.95f64),
        };
        let mut premul = vec![0u8; silhouette.len() * 4];
        for (px, alpha) in premul
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(silhouette.iter())
        {
            let a = (f64::from(*alpha) * scale).round() as u16;
            px[0] = ((hb * a + 127) / 255) as u8;
            px[1] = ((hg * a + 127) / 255) as u8;
            px[2] = ((hr * a + 127) / 255) as u8;
            px[3] = a as u8;
        }
        self.create_premultiplied_bitmap_surface(&premul, w, h, w, h)
    }

    fn create_premultiplied_bitmap_surface(
        &self,
        premul: &[u8],
        w: u32,
        h: u32,
        out_w: u32,
        out_h: u32,
    ) -> Result<IDCompositionSurface> {
        self.draw_surface(out_w.max(1), out_h.max(1), |dc, fw, fh| unsafe {
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let Some(pitch) = bgra_upload_pitch(w, h, premul.len()) else {
                // Invalid dimensions or a short buffer would make D2D read past
                // the allocation; skip the icon rather than risking OOB access.
                return Ok(());
            };
            let bitmap = dc.CreateBitmap(
                D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                Some(premul.as_ptr().cast()),
                pitch,
                &props,
            )?;
            dc.DrawBitmap(
                &bitmap,
                Some(&D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: fw,
                    bottom: fh,
                }),
                1.0,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
            Ok(())
        })
    }

    pub fn create_fallback_tile_surface(
        &self,
        letter: &str,
        size_px: u32,
    ) -> Result<IDCompositionSurface> {
        let wide: Vec<u16> = letter.encode_utf16().collect();
        self.draw_surface(size_px, size_px, |dc, w, h| unsafe {
            let bg = dc.CreateSolidColorBrush(&color_rgba(0x33, 0x41, 0x55, 0.85), None)?;
            let bd = dc.CreateSolidColorBrush(&color_rgba(0xff, 0xff, 0xff, 0.18), None)?;
            let fg = dc.CreateSolidColorBrush(&color_rgba(0xf8, 0xfa, 0xfc, 1.0), None)?;
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: 1.0,
                    top: 1.0,
                    right: w - 1.0,
                    bottom: h - 1.0,
                },
                radiusX: w * 0.22,
                radiusY: h * 0.22,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &bd, 1.0, None);
            dc.DrawText(
                &wide,
                &self.fallback_format,
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w,
                    bottom: h,
                },
                &fg,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
            Ok(())
        })
    }

    /// Creates a crisp DirectWrite tooltip pill surface and returns `(surface, width_dips, height_dips)`.
    pub fn create_tooltip_surface(
        &self,
        text: &str,
        dpi: f32,
        is_dark: bool,
        border_rgb: Rgb,
        border_width_dips: f32,
    ) -> Result<(IDCompositionSurface, f32, f32)> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout = unsafe {
            self.dwrite_factory
                .CreateTextLayout(&wide, &self.tooltip_format, 418.0, 28.0)?
        };
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe {
            layout.GetMetrics(&mut metrics)?;
        }
        let w_dips = (metrics.widthIncludingTrailingWhitespace + 22.0)
            .clamp(48.0, 440.0)
            .ceil();
        let h_dips = (metrics.height + 10.0).max(26.0).ceil();
        unsafe {
            layout.SetMaxWidth((w_dips - 22.0).max(16.0))?;
            layout.SetMaxHeight(h_dips)?;
        }
        let w_px = (w_dips * dpi).ceil() as u32;
        let h_px = (h_dips * dpi).ceil() as u32;

        let pal = design::palette_with_border(is_dark, Some(border_rgb));
        let (bg_c, bd_c, fg_c) = (
            color_rgba(pal.surface.0, pal.surface.1, pal.surface.2, 0.96),
            color_rgba(pal.border_rgb.0, pal.border_rgb.1, pal.border_rgb.2, 0.90),
            color_rgba(
                pal.text_primary.0,
                pal.text_primary.1,
                pal.text_primary.2,
                1.0,
            ),
        );

        let surface = self.draw_surface(w_px, h_px, |dc, w, h| unsafe {
            let bg = dc.CreateSolidColorBrush(&bg_c, None)?;
            let bd = dc.CreateSolidColorBrush(&bd_c, None)?;
            let fg = dc.CreateSolidColorBrush(&fg_c, None)?;
            let bw = (border_width_dips * dpi).max(0.0);
            let half_bw = bw * 0.5;
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: half_bw,
                    top: half_bw,
                    right: w - half_bw,
                    bottom: h - half_bw,
                },
                radiusX: 8.0 * dpi,
                radiusY: 8.0 * dpi,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &bd, bw, None);

            // Scale DirectWrite DIPs into physical pixels while preserving the DComp atlas offset.
            let mut prev = Matrix3x2::identity();
            dc.GetTransform(&mut prev);
            dc.SetTransform(&Matrix3x2 {
                M11: dpi,
                M12: 0.0,
                M21: 0.0,
                M22: dpi,
                M31: prev.M31,
                M32: prev.M32,
            });
            dc.DrawTextLayout(
                Vector2 { X: 11.0, Y: 0.0 },
                &layout,
                &fg,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
            Ok(())
        })?;

        Ok((surface, w_dips, h_dips))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_platform::icon_cache::GlyphTone;

    #[test]
    fn glyph_halo_only_when_glyph_fights_the_pill_tone() {
        // White glyph: dark halo on a light pill, bare on a dark pill.
        assert_eq!(glyph_halo(GlyphTone::Light, false), Some(GlyphHalo::Dark));
        assert_eq!(glyph_halo(GlyphTone::Light, true), None);
        // Black glyph: light halo on a dark pill, bare on a light pill.
        assert_eq!(glyph_halo(GlyphTone::Dark, true), Some(GlyphHalo::Light));
        assert_eq!(glyph_halo(GlyphTone::Dark, false), None);
        // Pictorial / mid-tone icons never get a halo on either pill.
        assert_eq!(glyph_halo(GlyphTone::None, true), None);
        assert_eq!(glyph_halo(GlyphTone::None, false), None);
    }
}
