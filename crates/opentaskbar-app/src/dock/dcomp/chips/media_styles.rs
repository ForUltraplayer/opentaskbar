//! Direct2D renderer for the 6 additional Media widget visual styles.
//!
//! `MediaChipStyle::Original` stays in `paint.rs` untouched so upstream
//! layout, dimensions, controls, and seekable timeline behavior are preserved.
//! All styles here are purely static per-snapshot draws with zero continuous
//! animations and zero extra OS/SMTC queries.
#![allow(clippy::borrow_as_ptr, clippy::too_many_arguments)]

use crate::dock::dcomp::*;
use opentaskbar_core::settings::MediaChipStyle;
use opentaskbar_ui::media_style::{MediaButtonAction, MediaStyleLayout, media_style_layout};
use windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush;
use windows::Win32::Graphics::DirectWrite::IDWriteTypography;

pub(crate) struct MediaStylePaintParams<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub position_text: &'a str,
    pub duration_text: &'a str,
    pub progress: f32,
    pub hint: &'a crate::widgets::MediaChipHint,
    pub width_dips: f32,
    pub height_dips: f32,
    pub card_radius: f32,
    pub is_dark: bool,
    pub active_sub: Option<u8>,
    pub pal: &'a design::Palette,
    pub tone: super::ChipTone,
    pub fmt_11_b_l: &'a IDWriteTextFormat,
    pub fmt_10_l: &'a IDWriteTextFormat,
    pub fmt_9_l: &'a IDWriteTextFormat,
    pub tnum_typo: &'a IDWriteTypography,
    pub p_brush: &'a ID2D1SolidColorBrush,
    pub s_brush: &'a ID2D1SolidColorBrush,
}

impl DcompEngine {
    /// Paints any of the 6 non-Original Media widget styles onto `dc`.
    ///
    /// # Safety
    /// `dc` must be an active Direct2D render target inside `BeginDraw`/`EndDraw`,
    /// matching the contract of `paint_widget_chip_surface`.
    pub(crate) unsafe fn paint_media_custom_style(
        &self,
        dc: &ID2D1RenderTarget,
        p: &MediaStylePaintParams<'_>,
    ) -> Result<()> {
        let style = p.hint.style;
        let has_media = p.hint.has_media;
        let playing = p.hint.playing;
        let progress = p.progress.clamp(0.0, 1.0);
        let layout = media_style_layout(style, p.width_dips, p.height_dips, has_media, playing);

        let accent_rgb = p.tone.rgb(if p.hint.adaptive_bg_enabled {
            p.hint.ambient_accent.unwrap_or(p.pal.widget_accent)
        } else {
            p.pal.widget_accent
        });
        let progress_rgb = p
            .hint
            .progress_accent
            .map_or(accent_rgb, |accent| p.tone.rgb(accent));

        // Clipped surface washes / progress fills (static, zero animation).
        if has_media {
            unsafe {
                self.paint_media_surface_layer(
                    dc,
                    p,
                    accent_rgb,
                    progress_rgb,
                    progress,
                    layout.bottom_strip_top,
                )?;
            }
        }

        // Album cover (rounded square, circular ring, or idle music note).
        if has_media && style == MediaChipStyle::CoverRing {
            unsafe {
                self.paint_cover_ring(dc, p, &layout, progress_rgb, progress)?;
            }
        } else {
            unsafe {
                let art = rect(
                    layout.art_left,
                    layout.art_top,
                    layout.art_left + layout.art_size,
                    layout.art_top + layout.art_size,
                );
                self.paint_cover_box(dc, p.hint, art, p.pal, p.tone, p.is_dark)?;
            }
        }

        // Paused amber indicator for CompactControls.
        if let Some((dot_x, dot_y)) = layout.paused_dot_center {
            unsafe {
                let dot_b = dc.CreateSolidColorBrush(
                    &p.tone
                        .rgba(p.pal.warning.0, p.pal.warning.1, p.pal.warning.2, 0.96),
                    None,
                )?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: dot_x, Y: dot_y },
                        radiusX: 3.0,
                        radiusY: 3.0,
                    },
                    &dot_b,
                );
            }
        }

        // Text content (clipped strictly before transport controls).
        if !has_media {
            if style != MediaChipStyle::CompactControls
                && layout.text_right > layout.text_left + 8.0
            {
                unsafe {
                    self.draw_trimmed_media_text(
                        dc,
                        p.title,
                        p.fmt_10_l,
                        p.tnum_typo,
                        rect(layout.text_left, 0.0, layout.text_right, p.height_dips),
                        p.s_brush,
                    );
                }
            }
        } else {
            unsafe {
                self.paint_media_text(dc, p, &layout, progress);
            }
        }

        // Transport controls from the single-source-of-truth layout.
        unsafe {
            self.paint_media_buttons(dc, p, &layout, accent_rgb)?;
        }

        Ok(())
    }

    unsafe fn paint_media_surface_layer(
        &self,
        dc: &ID2D1RenderTarget,
        p: &MediaStylePaintParams<'_>,
        accent_rgb: Rgb,
        progress_rgb: Rgb,
        progress: f32,
        bottom_strip_top: Option<f32>,
    ) -> Result<()> {
        let style = p.hint.style;
        let strength = (p.hint.color_intensity as f32 / 100.0).clamp(0.0, 1.0);
        let draw_wash = style != MediaChipStyle::AmbientCapsule
            && !p.hint.adaptive_backdrop_active
            && p.hint.adaptive_bg_enabled
            && strength > 0.0;
        let draw_capsule_fill = style == MediaChipStyle::AmbientCapsule;
        let draw_bottom_strip = bottom_strip_top.is_some();

        if !draw_wash && !draw_capsule_fill && !draw_bottom_strip {
            return Ok(());
        }

        let card_rect = rect(0.5, 0.5, p.width_dips - 0.5, p.height_dips - 0.5);
        let card_rr = D2D1_ROUNDED_RECT {
            rect: card_rect,
            radiusX: p.card_radius,
            radiusY: p.card_radius,
        };
        unsafe {
            let mask: windows::Win32::Graphics::Direct2D::ID2D1Geometry = self
                .d2d_factory
                .CreateRoundedRectangleGeometry(&card_rr)?
                .into();
            let lp = windows::Win32::Graphics::Direct2D::D2D1_LAYER_PARAMETERS1 {
                contentBounds: card_rect,
                geometricMask: std::mem::ManuallyDrop::new(Some(mask)),
                maskAntialiasMode:
                    windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: windows::Win32::Graphics::Direct2D::D2D1_LAYER_OPTIONS1_NONE,
            };
            let _layer = DrawingLayer::push(dc, lp);

            if draw_wash {
                let left_a = 0.24 * strength;
                let right_a = 0.06 * strength;
                let wash = linear_grad_brush(
                    dc,
                    (0.0, 0.0),
                    (p.width_dips, 0.0),
                    &[
                        (
                            0.0,
                            p.tone
                                .rgba(accent_rgb.0, accent_rgb.1, accent_rgb.2, left_a),
                        ),
                        (
                            1.0,
                            p.tone
                                .rgba(accent_rgb.0, accent_rgb.1, accent_rgb.2, right_a),
                        ),
                    ],
                )?;
                dc.FillRectangle(&card_rect, &wash);
            }

            if draw_capsule_fill {
                let fill_w = (p.width_dips * progress).clamp(0.0, p.width_dips);
                if fill_w > 0.5 {
                    let fill_alpha = if p.hint.adaptive_bg_enabled && strength > 0.0 {
                        0.14 + 0.22 * strength
                    } else {
                        0.22
                    };
                    let fill_b = dc.CreateSolidColorBrush(
                        &p.tone
                            .rgba(progress_rgb.0, progress_rgb.1, progress_rgb.2, fill_alpha),
                        None,
                    )?;
                    dc.FillRectangle(&rect(0.0, 0.0, fill_w, p.height_dips), &fill_b);
                }
            }

            if let Some(strip_top) = bottom_strip_top {
                let track_col = if p.is_dark {
                    p.tone.rgba(0xff, 0xff, 0xff, 0.10)
                } else {
                    p.tone.rgba(0x00, 0x00, 0x00, 0.10)
                };
                let track_b = dc.CreateSolidColorBrush(&track_col, None)?;
                dc.FillRectangle(&rect(0.0, strip_top, p.width_dips, p.height_dips), &track_b);
                let fill_w = (p.width_dips * progress).clamp(0.0, p.width_dips);
                if fill_w > 0.5 {
                    let fill_b = dc.CreateSolidColorBrush(
                        &p.tone
                            .rgba(progress_rgb.0, progress_rgb.1, progress_rgb.2, 0.96),
                        None,
                    )?;
                    dc.FillRectangle(&rect(0.0, strip_top, fill_w, p.height_dips), &fill_b);
                }
            }
        }

        Ok(())
    }

    unsafe fn decode_cover_bitmap(
        &self,
        dc: &ID2D1RenderTarget,
        hint: &crate::widgets::MediaChipHint,
    ) -> Option<windows::Win32::Graphics::Direct2D::ID2D1Bitmap> {
        let decoded = hint.cover_pixels.clone().or_else(|| {
            hint.cover_path.as_ref().and_then(|path| {
                crate::widgets::widget_icons::load_bgra(std::path::Path::new(path))
            })
        })?;
        let (bw, bh, pixels) = &*decoded;
        let props = windows::Win32::Graphics::Direct2D::D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let pitch = bgra_upload_pitch(*bw, *bh, pixels.len())?;
        unsafe {
            dc.CreateBitmap(
                D2D_SIZE_U {
                    width: *bw,
                    height: *bh,
                },
                Some(pixels.as_ptr().cast()),
                pitch,
                &raw const props,
            )
            .ok()
        }
    }

    /// Paints the album cover in `art_rect`, or a note while the item has none.
    ///
    /// # Safety
    /// `dc` must be a live render target inside an active draw session.
    pub(super) unsafe fn paint_cover_box(
        &self,
        dc: &ID2D1RenderTarget,
        hint: &crate::widgets::MediaChipHint,
        art_rect: D2D_RECT_F,
        pal: &design::Palette,
        tone: super::ChipTone,
        is_dark: bool,
    ) -> Result<()> {
        let art_rr = D2D1_ROUNDED_RECT {
            rect: art_rect,
            radiusX: 6.0,
            radiusY: 6.0,
        };
        unsafe {
            if hint.has_media
                && let Some(bitmap) = self.decode_cover_bitmap(dc, hint)
            {
                let mask: windows::Win32::Graphics::Direct2D::ID2D1Geometry = self
                    .d2d_factory
                    .CreateRoundedRectangleGeometry(&art_rr)?
                    .into();
                let lp = windows::Win32::Graphics::Direct2D::D2D1_LAYER_PARAMETERS1 {
                    contentBounds: art_rect,
                    geometricMask: std::mem::ManuallyDrop::new(Some(mask)),
                    maskAntialiasMode:
                        windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: 1.0,
                    opacityBrush: std::mem::ManuallyDrop::new(None),
                    layerOptions: windows::Win32::Graphics::Direct2D::D2D1_LAYER_OPTIONS1_NONE,
                };
                let _layer = DrawingLayer::push(dc, lp);
                dc.DrawBitmap(
                    &bitmap,
                    Some(&art_rect),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
                drop(_layer);
                let border_b = dc.CreateSolidColorBrush(
                    &if is_dark {
                        tone.rim(0xff, 0xff, 0xff, 0.14)
                    } else {
                        tone.rim(0x00, 0x00, 0x00, 0.12)
                    },
                    None,
                )?;
                dc.DrawRoundedRectangle(&art_rr, &border_b, 1.0, None);
                return Ok(());
            }

            let (g0, g1) = if hint.has_media && hint.playing {
                (
                    tone.rgba(pal.accent.0, pal.accent.1, pal.accent.2, 0.85),
                    tone.rgba(
                        pal.widget_blue.0,
                        pal.widget_blue.1,
                        pal.widget_blue.2,
                        0.90,
                    ),
                )
            } else if is_dark {
                (
                    tone.rgba(0x47, 0x55, 0x69, 0.72),
                    tone.rgba(0x33, 0x41, 0x55, 0.85),
                )
            } else {
                (
                    tone.rgba(0x94, 0xa3, 0xb8, 0.55),
                    tone.rgba(0x64, 0x74, 0x8b, 0.70),
                )
            };
            let grad = linear_grad_brush(
                dc,
                (art_rect.left, art_rect.top),
                (art_rect.right, art_rect.bottom),
                &[(0.0, g0), (1.0, g1)],
            )?;
            dc.FillRoundedRectangle(&art_rr, &grad);
            let glyph_sz = ((art_rect.right - art_rect.left) * 0.52).clamp(10.0, 14.0);
            draw_fluent_str_d2d(
                self,
                dc,
                "\u{E8D6}",
                art_rect,
                glyph_sz,
                tone.on_ink(if is_dark {
                    (0xf8, 0xfa, 0xfc)
                } else {
                    (0xff, 0xff, 0xff)
                }),
                0.92,
            )
        }
    }

    unsafe fn paint_cover_ring(
        &self,
        dc: &ID2D1RenderTarget,
        p: &MediaStylePaintParams<'_>,
        layout: &MediaStyleLayout,
        accent_rgb: Rgb,
        progress: f32,
    ) -> Result<()> {
        let cx = layout.art_left + layout.art_size * 0.5;
        let cy = layout.art_top + layout.art_size * 0.5;
        let ring_r = (layout.art_size * 0.5 - 1.2).max(6.0);
        let inner_r = (ring_r - 2.6).max(5.0);

        unsafe {
            let track_b = dc.CreateSolidColorBrush(
                &if p.is_dark {
                    p.tone.rgba(0xff, 0xff, 0xff, 0.16)
                } else {
                    p.tone.rgba(0x00, 0x00, 0x00, 0.14)
                },
                None,
            )?;
            let ring_ellipse = D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: ring_r,
                radiusY: ring_r,
            };
            dc.DrawEllipse(&ring_ellipse, &track_b, 2.0, None);

            if progress > 0.005 {
                let accent_b = dc.CreateSolidColorBrush(
                    &p.tone.rgba(accent_rgb.0, accent_rgb.1, accent_rgb.2, 0.96),
                    None,
                )?;
                if progress >= 0.995 {
                    dc.DrawEllipse(&ring_ellipse, &accent_b, 2.0, None);
                } else {
                    let start = -std::f32::consts::FRAC_PI_2;
                    let sweep = progress * std::f32::consts::TAU;
                    let end = start + sweep;
                    let path = self.d2d_factory.CreatePathGeometry()?;
                    let sink = path.Open()?;
                    sink.BeginFigure(
                        Vector2 {
                            X: cx + start.cos() * ring_r,
                            Y: cy + start.sin() * ring_r,
                        },
                        D2D1_FIGURE_BEGIN_HOLLOW,
                    );
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: Vector2 {
                            X: cx + end.cos() * ring_r,
                            Y: cy + end.sin() * ring_r,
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
                    dc.DrawGeometry(&path, &accent_b, 2.0, None);
                }
            }

            let inner_rect = rect(cx - inner_r, cy - inner_r, cx + inner_r, cy + inner_r);
            let inner_ellipse = D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: inner_r,
                radiusY: inner_r,
            };
            if let Some(bitmap) = self.decode_cover_bitmap(dc, p.hint) {
                let mask: windows::Win32::Graphics::Direct2D::ID2D1Geometry = self
                    .d2d_factory
                    .CreateEllipseGeometry(&inner_ellipse)?
                    .into();
                let lp = windows::Win32::Graphics::Direct2D::D2D1_LAYER_PARAMETERS1 {
                    contentBounds: inner_rect,
                    geometricMask: std::mem::ManuallyDrop::new(Some(mask)),
                    maskAntialiasMode:
                        windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: 1.0,
                    opacityBrush: std::mem::ManuallyDrop::new(None),
                    layerOptions: windows::Win32::Graphics::Direct2D::D2D1_LAYER_OPTIONS1_NONE,
                };
                let _layer = DrawingLayer::push(dc, lp);
                dc.DrawBitmap(
                    &bitmap,
                    Some(&inner_rect),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
                return Ok(());
            }

            let fill_b = dc.CreateSolidColorBrush(
                &if p.hint.playing {
                    p.tone.rgba(accent_rgb.0, accent_rgb.1, accent_rgb.2, 0.85)
                } else if p.is_dark {
                    p.tone.rgba(0x47, 0x55, 0x69, 0.80)
                } else {
                    p.tone.rgba(0x94, 0xa3, 0xb8, 0.70)
                },
                None,
            )?;
            dc.FillEllipse(&inner_ellipse, &fill_b);
            draw_fluent_str_d2d(
                self,
                dc,
                "\u{E8D6}",
                inner_rect,
                (inner_r * 1.05).clamp(8.5, 11.5),
                p.tone.on_ink((0xf8, 0xfa, 0xfc)),
                0.94,
            )
        }
    }

    unsafe fn paint_media_text(
        &self,
        dc: &ID2D1RenderTarget,
        p: &MediaStylePaintParams<'_>,
        layout: &MediaStyleLayout,
        progress: f32,
    ) {
        if p.hint.style == MediaChipStyle::CompactControls
            || layout.text_right <= layout.text_left + 8.0
        {
            return;
        }
        let content_h = layout.bottom_strip_top.unwrap_or(p.height_dips).max(16.0);
        let mid = content_h * 0.50;

        unsafe {
            match p.hint.style {
                MediaChipStyle::WideTitle => {
                    let inline = if p.artist.trim().is_empty() {
                        p.title.to_owned()
                    } else {
                        format!("{} \u{B7} {}", p.title, p.artist)
                    };
                    self.draw_trimmed_media_text(
                        dc,
                        &inline,
                        p.fmt_11_b_l,
                        p.tnum_typo,
                        rect(layout.text_left, 0.0, layout.text_right, content_h),
                        p.p_brush,
                    );
                }
                MediaChipStyle::ProgressStrip => {
                    let secondary = if !p.position_text.is_empty() && !p.duration_text.is_empty() {
                        format!("{} / {}", p.position_text, p.duration_text)
                    } else if !p.position_text.is_empty() {
                        p.position_text.to_owned()
                    } else {
                        p.artist.to_owned()
                    };
                    self.paint_two_line_media_text(
                        dc, p, layout, content_h, mid, p.title, &secondary, p.fmt_9_l,
                    );
                }
                MediaChipStyle::AmbientCapsule => {
                    let pct = crate::widgets::format_percent((progress * 100.0).round() as u32);
                    let secondary = if !p.position_text.is_empty() && !p.duration_text.is_empty() {
                        format!("{} \u{B7} {pct}", p.position_text)
                    } else if !p.position_text.is_empty() {
                        p.position_text.to_owned()
                    } else if !p.artist.is_empty() {
                        p.artist.to_owned()
                    } else {
                        pct
                    };
                    self.paint_two_line_media_text(
                        dc, p, layout, content_h, mid, p.title, &secondary, p.fmt_9_l,
                    );
                }
                MediaChipStyle::CoverControls | MediaChipStyle::CoverRing => {
                    self.paint_two_line_media_text(
                        dc, p, layout, content_h, mid, p.title, p.artist, p.fmt_10_l,
                    );
                }
                MediaChipStyle::Original | MediaChipStyle::CompactControls => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn paint_two_line_media_text(
        &self,
        dc: &ID2D1RenderTarget,
        p: &MediaStylePaintParams<'_>,
        layout: &MediaStyleLayout,
        content_h: f32,
        mid: f32,
        primary: &str,
        secondary: &str,
        secondary_fmt: &IDWriteTextFormat,
    ) {
        let show_secondary = content_h >= 26.0 && !secondary.trim().is_empty();
        let title_top = if show_secondary { 3.0 } else { 0.0 };
        let title_bottom = if show_secondary { mid + 1.5 } else { content_h };
        unsafe {
            self.draw_trimmed_media_text(
                dc,
                primary,
                p.fmt_11_b_l,
                p.tnum_typo,
                rect(layout.text_left, title_top, layout.text_right, title_bottom),
                p.p_brush,
            );
            if show_secondary {
                self.draw_trimmed_media_text(
                    dc,
                    secondary,
                    secondary_fmt,
                    p.tnum_typo,
                    rect(
                        layout.text_left,
                        mid + 0.5,
                        layout.text_right,
                        content_h - 1.5,
                    ),
                    p.s_brush,
                );
            }
        }
    }

    unsafe fn paint_media_buttons(
        &self,
        dc: &ID2D1RenderTarget,
        p: &MediaStylePaintParams<'_>,
        layout: &MediaStyleLayout,
        accent_rgb: Rgb,
    ) -> Result<()> {
        for slot in layout.buttons.into_iter().flatten() {
            let brc = rect(slot.left, slot.top, slot.right, slot.bottom);
            let rr = D2D1_ROUNDED_RECT {
                rect: brc,
                radiusX: 6.0,
                radiusY: 6.0,
            };
            let hovered = p.active_sub == Some(slot.sub_index);
            unsafe {
                if slot.is_primary && p.hint.has_media && p.hint.playing {
                    let alpha = if hovered { 0.30 } else { 0.20 };
                    let fill = dc.CreateSolidColorBrush(
                        &p.tone.rgba(accent_rgb.0, accent_rgb.1, accent_rgb.2, alpha),
                        None,
                    )?;
                    dc.FillRoundedRectangle(&rr, &fill);
                } else if hovered {
                    let fill = dc.CreateSolidColorBrush(
                        &if p.is_dark {
                            p.tone.rgba(0xff, 0xff, 0xff, 0.16)
                        } else {
                            p.tone.rgba(0x00, 0x00, 0x00, 0.11)
                        },
                        None,
                    )?;
                    dc.FillRoundedRectangle(&rr, &fill);
                } else if slot.is_primary {
                    let fill = dc.CreateSolidColorBrush(
                        &if p.is_dark {
                            p.tone.rgba(0xff, 0xff, 0xff, 0.09)
                        } else {
                            p.tone.rgba(0x00, 0x00, 0x00, 0.07)
                        },
                        None,
                    )?;
                    dc.FillRoundedRectangle(&rr, &fill);
                }

                let glyph = match slot.action {
                    MediaButtonAction::Prev => "\u{E892}",
                    MediaButtonAction::PlayPause => {
                        if p.hint.has_media && p.hint.playing {
                            "\u{E769}"
                        } else {
                            "\u{E768}"
                        }
                    }
                    MediaButtonAction::Next => "\u{E893}",
                };
                let glyph_col = if slot.is_primary && p.hint.has_media && p.hint.playing {
                    accent_rgb
                } else if !p.hint.has_media && !hovered {
                    p.pal.text_secondary
                } else {
                    p.pal.text_primary
                };
                let glyph_sz = if slot.is_primary { 11.0 } else { 10.0 };
                draw_fluent_str_d2d(self, dc, glyph, brc, glyph_sz, p.tone.rgb(glyph_col), 0.95)?;
            }
        }
        Ok(())
    }

    unsafe fn draw_trimmed_media_text(
        &self,
        dc: &ID2D1RenderTarget,
        text: &str,
        fmt: &IDWriteTextFormat,
        tnum_typo: &IDWriteTypography,
        bounds: D2D_RECT_F,
        brush: &ID2D1SolidColorBrush,
    ) {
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
                    windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: wtxt.len() as u32,
                    },
                );
                dc.DrawTextLayout(
                    Vector2 {
                        X: bounds.left,
                        Y: bounds.top,
                    },
                    &layout,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
        }
    }
}
