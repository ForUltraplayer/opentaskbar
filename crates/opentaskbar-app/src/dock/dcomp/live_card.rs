//! Direct2D foregrounds for expanded Twitch / Kick / YouTube cards and
//! compact dock and island pills. Content and geometry come
//! from `widgets::live_card` and `dynamic_island::island_live_detail_layout`, so drawing
//! and hit testing share one snapshot. Everything is drawn once into cached surfaces;
//! nothing here animates.
use crate::dock::dcomp::*;
use crate::dock::dynamic_island::{DipRect, IslandDetailLayout, IslandLiveLayout};
use crate::widgets::{
    IslandDetailAction, IslandLiveDetail, LiveChannelPill, LivePlatform, LiveWash,
    VideoPlaybackPill, live_wash,
};
use windows::Win32::Graphics::Direct2D::{ID2D1Brush, ID2D1RenderTarget, ID2D1SolidColorBrush};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE;

/// Segoe Fluent "View" (eye) glyph used by the viewer badge and pill.
const EYE_GLYPH: &str = "\u{E890}";
/// Viewer badge chrome over the preview image (fixed: it sits on arbitrary artwork).
const BADGE_FILL: (Rgb, f32) = ((0x11, 0x13, 0x19), 0.84);
const BADGE_EDGE_ALPHA: f32 = 0.28;

const PILL_LOGO_X: f32 = 10.0;
const PILL_LOGO_SIZE: f32 = 16.0;
const PILL_AVATAR_SIZE: f32 = 22.0;
const PILL_NAME_MAX_W: f32 = 140.0;
const PILL_GAP: f32 = 8.0;
const PILL_RIGHT_PAD: f32 = 10.0;
const PILL_CHIP_H: f32 = 20.0;
const PILL_CHIP_PAD: f32 = 7.0;
const PILL_EYE_W: f32 = 12.0;
const PILL_BAR_W: f32 = 56.0;
const PILL_BAR_H: f32 = 4.0;

/// Text run options for [`DcompEngine::draw_live_text`].
#[derive(Clone, Copy)]
struct TextStyle {
    color: Rgb,
    alpha: f32,
    underline: bool,
}

impl TextStyle {
    const fn solid(color: Rgb) -> Self {
        Self {
            color,
            alpha: 1.0,
            underline: false,
        }
    }
}

/// Theme-aware pill colors. Forced Colors (High Contrast) replaces the brand tints.
struct PillColors {
    ink: Rgb,
    muted: Rgb,
    brand: Rgb,
    avatar_ink: Rgb,
}

impl PillColors {
    fn resolve(platform: LivePlatform, is_dark: bool, brand: Rgb) -> Self {
        let wash = live_wash(platform, true, is_dark);
        match crate::platform::win32::forced_window_colors() {
            Some((ink, bg)) => Self {
                ink,
                muted: ink,
                brand: ink,
                avatar_ink: bg,
            },
            None => Self {
                ink: wash.ink,
                muted: wash.muted,
                brand: match platform {
                    LivePlatform::YouTube => brand,
                    LivePlatform::Twitch | LivePlatform::Kick => wash.accent,
                },
                avatar_ink: wash.base,
            },
        }
    }
}

impl DcompEngine {
    /// Draws `text` trimmed with an ellipsis inside `rect` using tabular numerals.
    ///
    /// # Safety
    /// `dc` must be between `BeginDraw` and `EndDraw`.
    unsafe fn draw_live_text(
        &self,
        dc: &ID2D1DeviceContext,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        style: TextStyle,
    ) -> Result<()> {
        if text.is_empty() || rect.right <= rect.left {
            return Ok(());
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        let range = DWRITE_TEXT_RANGE {
            startPosition: 0,
            length: u32::try_from(wide.len()).unwrap_or(u32::MAX),
        };
        // SAFETY: the factory, format and context are live for this draw call.
        unsafe {
            let layout = self.dwrite_factory.CreateTextLayout(
                &wide,
                fmt,
                (rect.right - rect.left).max(1.0),
                (rect.bottom - rect.top).max(1.0),
            )?;
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            let sign = self.dwrite_factory.CreateEllipsisTrimmingSign(fmt)?;
            layout.SetTrimming(&raw const trimming, &sign)?;
            layout.SetTypography(&self.tnum_typo, range)?;
            if style.underline {
                layout.SetUnderline(true, range)?;
            }
            let brush = dc.CreateSolidColorBrush(
                &color_rgba(style.color.0, style.color.1, style.color.2, style.alpha),
                None,
            )?;
            dc.DrawTextLayout(
                Vector2 {
                    X: rect.left,
                    Y: rect.top,
                },
                &layout,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        Ok(())
    }

    /// Width of `text` in `fmt`, capped at `max`.
    pub(crate) fn live_text_width(&self, text: &str, fmt: &IDWriteTextFormat, max: f32) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the factory and format are live COM objects owned by this engine.
        let measured = unsafe {
            self.dwrite_factory
                .CreateTextLayout(&wide, fmt, 1000.0, 40.0)
                .ok()
                .and_then(|layout| {
                    let _ = layout.SetTypography(
                        &self.tnum_typo,
                        DWRITE_TEXT_RANGE {
                            startPosition: 0,
                            length: u32::try_from(wide.len()).unwrap_or(u32::MAX),
                        },
                    );
                    let mut metrics = DWRITE_TEXT_METRICS::default();
                    layout
                        .GetMetrics(&raw mut metrics)
                        .ok()
                        .map(|()| metrics.widthIncludingTrailingWhitespace.ceil())
                })
        };
        measured
            .unwrap_or_else(|| text.chars().count() as f32 * 7.0)
            .min(max)
    }

    /// Bold text format in the largest of `sizes` whose line fits `max_w`, else the smallest.
    pub(crate) fn fitted_text_format(
        &self,
        text: &str,
        sizes: &[f32],
        align: u8,
        max_w: f32,
    ) -> Result<IDWriteTextFormat> {
        let mut smallest = None;
        for &size in sizes {
            let fmt = self.cached_text_format(design::fonts::scaled_size(size), true, align)?;
            if self.live_text_width(text, &fmt, f32::MAX) <= max_w {
                return Ok(fmt);
            }
            smallest = Some(fmt);
        }
        match smallest {
            Some(fmt) => Ok(fmt),
            None => self.cached_text_format(design::fonts::scaled_size(11.0), true, align),
        }
    }

    /// Circular avatar: a monogram on the accent fill with a subtle 1 DIP rim.
    ///
    /// # Safety
    /// `dc` must be between `BeginDraw` and `EndDraw`.
    unsafe fn draw_live_avatar(
        &self,
        dc: &ID2D1DeviceContext,
        bounds: D2D_RECT_F,
        monogram: &str,
        fill: Rgb,
        letter: Rgb,
        rim: Rgb,
    ) -> Result<()> {
        let radius = ((bounds.right - bounds.left).min(bounds.bottom - bounds.top) * 0.5).max(1.0);
        let circle = D2D1_ELLIPSE {
            point: Vector2 {
                X: (bounds.left + bounds.right) * 0.5,
                Y: (bounds.top + bounds.bottom) * 0.5,
            },
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: brushes are created from and used on the live context.
        unsafe {
            let fill_brush =
                dc.CreateSolidColorBrush(&color_rgba(fill.0, fill.1, fill.2, 1.0), None)?;
            dc.FillEllipse(&raw const circle, &fill_brush);
            let rim_brush =
                dc.CreateSolidColorBrush(&color_rgba(rim.0, rim.1, rim.2, 0.22), None)?;
            dc.DrawEllipse(
                &D2D1_ELLIPSE {
                    radiusX: radius - 0.5,
                    radiusY: radius - 0.5,
                    ..circle
                },
                &rim_brush,
                1.0,
                None,
            );
            let fmt =
                self.cached_text_format(design::fonts::scaled_size(radius * 0.95), true, 0)?;
            self.draw_live_text(dc, monogram, &fmt, bounds, TextStyle::solid(letter))
        }
    }

    /// Draws `pixels` into the rounded `dest`, center-cropped to fill it.
    ///
    /// # Safety
    /// `dc` must be between `BeginDraw` and `EndDraw`.
    unsafe fn draw_live_thumbnail(
        &self,
        dc: &ID2D1DeviceContext,
        dest: D2D1_ROUNDED_RECT,
        pixels: &(u32, u32, Vec<u8>),
    ) -> Result<bool> {
        let (bw, bh, data) = pixels;
        let Some(pitch) = bgra_upload_pitch(*bw, *bh, data.len()) else {
            return Ok(false);
        };
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        let rc = dest.rect;
        let dest_aspect = (rc.right - rc.left) / (rc.bottom - rc.top).max(1.0);
        let (src_w, src_h) = (*bw as f32, *bh as f32);
        let source = if src_w / src_h.max(1.0) > dest_aspect {
            let crop_w = src_h * dest_aspect;
            rect((src_w - crop_w) * 0.5, 0.0, (src_w + crop_w) * 0.5, src_h)
        } else {
            let crop_h = src_w / dest_aspect.max(0.01);
            rect(0.0, (src_h - crop_h) * 0.5, src_w, (src_h + crop_h) * 0.5)
        };
        // SAFETY: the pixel buffer outlives `CreateBitmap` (it copies), and the layer is
        // popped by `DrawingLayer` before the context ends the draw.
        unsafe {
            let Ok(bitmap) = dc.CreateBitmap(
                D2D_SIZE_U {
                    width: *bw,
                    height: *bh,
                },
                Some(data.as_ptr().cast()),
                pitch,
                &raw const props,
            ) else {
                return Ok(false);
            };
            let mask: windows::Win32::Graphics::Direct2D::ID2D1Geometry = self
                .d2d_factory
                .CreateRoundedRectangleGeometry(&raw const dest)?
                .into();
            let params = windows::Win32::Graphics::Direct2D::D2D1_LAYER_PARAMETERS1 {
                contentBounds: rc,
                geometricMask: std::mem::ManuallyDrop::new(Some(mask)),
                maskAntialiasMode:
                    windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: windows::Win32::Graphics::Direct2D::D2D1_LAYER_OPTIONS1_NONE,
            };
            let layer = DrawingLayer::push(dc, params);
            dc.DrawBitmap(
                &bitmap,
                Some(&raw const rc),
                1.0,
                D2D1_INTERPOLATION_MODE_LINEAR,
                Some(&raw const source),
                None,
            );
            drop(layer);
        }
        Ok(true)
    }

    /// Radial glow brush fading from `color` to transparent.
    ///
    /// # Safety
    /// `dc` must be between `BeginDraw` and `EndDraw`.
    unsafe fn live_glow_brush(
        dc: &ID2D1DeviceContext,
        color: Rgb,
        center: Vector2,
        radius: Vector2,
    ) -> Result<ID2D1Brush> {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: color_rgba(color.0, color.1, color.2, 1.0),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: color_rgba(color.0, color.1, color.2, 0.0),
            },
        ];
        // SAFETY: the stop collection and brush belong to the live context.
        unsafe {
            let target: &ID2D1RenderTarget = dc;
            let collection = target.CreateGradientStopCollection(
                &stops,
                windows::Win32::Graphics::Direct2D::D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            Ok(dc
                .CreateRadialGradientBrush(
                    &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                        center,
                        gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                        radiusX: radius.X,
                        radiusY: radius.Y,
                    },
                    None,
                    &collection,
                )?
                .into())
        }
    }

    /// Paints the expanded live card into a panel-local surface (DPI transform already set).
    ///
    /// # Safety
    /// `dc` must be between `BeginDraw` and `EndDraw`.
    #[allow(clippy::too_many_arguments)] // one cached surface: content, geometry and state
    pub(crate) unsafe fn paint_island_live_card(
        &self,
        dc: &ID2D1DeviceContext,
        live: &IslandLiveDetail,
        layout: &IslandDetailLayout,
        live_layout: &IslandLiveLayout,
        actions: &[IslandDetailAction],
        is_dark: bool,
        hovered_button: Option<usize>,
        pressed_button: Option<usize>,
    ) -> Result<()> {
        let (pl, pt, pr, pb) = layout.panel;
        let local = |r: DipRect| rect(r.0 - pl, r.1 - pt, r.2 - pl, r.3 - pt);
        let rounded = |r: D2D_RECT_F, radius: f32| D2D1_ROUNDED_RECT {
            rect: r,
            radiusX: radius,
            radiusY: radius,
        };
        let (pw, ph) = (pr - pl, pb - pt);
        let forced = crate::platform::win32::forced_window_colors();
        let wash = match forced {
            Some((ink, background)) => LiveWash {
                base: background,
                glow_a: background,
                glow_b: background,
                ink,
                muted: ink,
                accent: ink,
            },
            None => live_wash(live.platform, live.active, is_dark),
        };
        let solid = |rgb: Rgb, alpha: f32| -> Result<ID2D1SolidColorBrush> {
            // SAFETY: brushes are created from and used on the live context.
            unsafe { dc.CreateSolidColorBrush(&color_rgba(rgb.0, rgb.1, rgb.2, alpha), None) }
        };

        // SAFETY: every brush, geometry and layout below belongs to the live context.
        unsafe {
            // Keep the moving composition layer visible behind active cards.
            let card = rounded(rect(0.0, 0.0, pw, ph), 18.0);
            let (base, alpha) = if live.active && forced.is_none() {
                crate::widgets::live_scrim(is_dark)
            } else {
                (wash.base, 1.0)
            };
            dc.FillRoundedRectangle(&raw const card, &solid(base, alpha)?);
            if !live.active && forced.is_none() {
                for (color, cx, cy) in [(wash.glow_a, 0.18, 0.65), (wash.glow_b, 0.78, 0.24)] {
                    let brush = Self::live_glow_brush(
                        dc,
                        color,
                        Vector2 {
                            X: pw * cx,
                            Y: ph * cy,
                        },
                        Vector2 {
                            X: pw * 0.75,
                            Y: ph * 0.55,
                        },
                    )?;
                    dc.FillRoundedRectangle(&raw const card, &brush);
                }
            }

            // 2. 16:9 preview: artwork when available, otherwise a brand surface.
            let thumb_rc = local(live_layout.thumbnail);
            let thumb = rounded(thumb_rc, 12.0);
            let drew_artwork = match live.thumbnail.as_deref() {
                Some(pixels) => self.draw_live_thumbnail(dc, thumb, pixels)?,
                None => false,
            };
            if !drew_artwork {
                let fill = if forced.is_some() {
                    wash.base
                } else {
                    wash.glow_a
                };
                dc.FillRoundedRectangle(&raw const thumb, &solid(fill, 1.0)?);
                dc.FillRoundedRectangle(&raw const thumb, &solid(wash.ink, 0.06)?);
                let logo = 40.0_f32.min((thumb_rc.bottom - thumb_rc.top) * 0.4);
                let cx = (thumb_rc.left + thumb_rc.right) * 0.5;
                let cy = (thumb_rc.top + thumb_rc.bottom) * 0.5;
                design::brand_paths::draw_brand_logo(
                    &self.d2d_factory,
                    dc,
                    live.platform.brand_id(),
                    rect(
                        cx - logo * 0.5,
                        cy - logo * 0.5,
                        cx + logo * 0.5,
                        cy + logo * 0.5,
                    ),
                    wash.accent,
                    0.9,
                )?;
            }
            dc.DrawRoundedRectangle(
                &rounded(
                    rect(
                        thumb_rc.left + 0.5,
                        thumb_rc.top + 0.5,
                        thumb_rc.right - 0.5,
                        thumb_rc.bottom - 0.5,
                    ),
                    11.5,
                ),
                &solid(wash.ink, 0.10)?,
                1.0,
                None,
            );

            // 3. Viewer badge on the preview's bottom-right corner: eye + exact count.
            if let Some(viewers) = live.viewers.as_deref() {
                let fmt = self.cached_text_format(design::fonts::scaled_size(12.0), true, 1)?;
                let count_w = self.live_text_width(viewers, &fmt, 120.0);
                let badge_w = 8.0 + 15.0 + 5.0 + count_w + 8.0;
                let right = thumb_rc.right - 8.0;
                let bottom = thumb_rc.bottom - 8.0;
                let badge = rect(right - badge_w, bottom - 22.0, right, bottom);
                let pill = rounded(badge, 11.0);
                let (fill, fill_alpha) = BADGE_FILL;
                dc.FillRoundedRectangle(&raw const pill, &solid(fill, fill_alpha)?);
                dc.DrawRoundedRectangle(
                    &raw const pill,
                    &solid((0xff, 0xff, 0xff), BADGE_EDGE_ALPHA)?,
                    1.0,
                    None,
                );
                draw_fluent_str_d2d(
                    self,
                    dc,
                    EYE_GLYPH,
                    rect(badge.left + 8.0, badge.top, badge.left + 23.0, badge.bottom),
                    12.0,
                    (0xff, 0xff, 0xff),
                    1.0,
                )?;
                self.draw_live_text(
                    dc,
                    viewers,
                    &fmt,
                    rect(
                        badge.left + 28.0,
                        badge.top,
                        badge.right - 6.0,
                        badge.bottom,
                    ),
                    TextStyle::solid((0xff, 0xff, 0xff)),
                )?;
            }

            // 4. Avatar + channel name, meta on the right.
            self.draw_live_avatar(
                dc,
                local(live_layout.avatar),
                &live.monogram,
                wash.accent,
                wash.base,
                wash.ink,
            )?;
            let fmt_channel = self.cached_text_format(design::fonts::scaled_size(13.0), true, 1)?;
            self.draw_live_text(
                dc,
                &live.channel,
                &fmt_channel,
                local(live_layout.channel),
                TextStyle::solid(wash.ink),
            )?;
            let fmt_meta = self.cached_text_format(design::fonts::scaled_size(12.0), false, 2)?;
            self.draw_live_text(
                dc,
                &live.meta,
                &fmt_meta,
                local(live_layout.meta),
                TextStyle::solid(wash.muted),
            )?;

            // 5. Title.
            let fmt_title = self.cached_text_format(design::fonts::scaled_size(17.0), true, 1)?;
            self.draw_live_text(
                dc,
                &live.title,
                &fmt_title,
                local(live_layout.title),
                TextStyle::solid(wash.ink),
            )?;

            // 6. Timeline: track, accent fill, elapsed / total.
            if let Some(timeline) = &live.timeline {
                let bar = local(live_layout.progress_bar);
                let radius = (bar.bottom - bar.top) * 0.5;
                dc.FillRoundedRectangle(&rounded(bar, radius), &solid(wash.ink, 0.16)?);
                let fill_w = (bar.right - bar.left) * timeline.ratio.clamp(0.0, 1.0);
                if fill_w >= 1.0 {
                    dc.FillRoundedRectangle(
                        &rounded(
                            rect(bar.left, bar.top, bar.left + fill_w, bar.bottom),
                            radius,
                        ),
                        &solid(wash.accent, 1.0)?,
                    );
                }
                let fmt_l = self.cached_text_format(design::fonts::scaled_size(11.5), false, 1)?;
                let fmt_r = self.cached_text_format(design::fonts::scaled_size(11.5), false, 2)?;
                self.draw_live_text(
                    dc,
                    &timeline.elapsed,
                    &fmt_l,
                    local(live_layout.elapsed_label),
                    TextStyle::solid(wash.muted),
                )?;
                self.draw_live_text(
                    dc,
                    &timeline.total,
                    &fmt_r,
                    local(live_layout.total_label),
                    TextStyle::solid(wash.muted),
                )?;
            }

            // 7. Footer: eyebrow plus the channel link, or the setup actions.
            let fmt_eyebrow =
                self.cached_text_format(design::fonts::scaled_size(12.0), false, 1)?;
            self.draw_live_text(
                dc,
                &live.eyebrow,
                &fmt_eyebrow,
                local(live_layout.eyebrow),
                TextStyle::solid(wash.muted),
            )?;
            for (idx, (button, action)) in layout.buttons.iter().zip(actions).enumerate() {
                let rc = local(*button);
                let hovered = hovered_button == Some(idx);
                let pressed = pressed_button == Some(idx);
                let state_alpha = match (pressed, hovered) {
                    (true, _) => 0.16,
                    (false, true) => 0.10,
                    (false, false) => 0.0,
                };
                if live.link.is_some() {
                    if state_alpha > 0.0 {
                        dc.FillRoundedRectangle(&rounded(rc, 8.0), &solid(wash.base, state_alpha)?);
                    }
                    let fmt_link =
                        self.cached_text_format(design::fonts::scaled_size(12.5), true, 2)?;
                    self.draw_live_text(
                        dc,
                        &format!("{} \u{2197}", action.label),
                        &fmt_link,
                        rect(rc.left + 6.0, rc.top, rc.right - 6.0, rc.bottom),
                        TextStyle {
                            color: if live.active { wash.ink } else { wash.accent },
                            alpha: 1.0,
                            underline: true,
                        },
                    )?;
                } else {
                    dc.FillRoundedRectangle(
                        &rounded(rc, 10.0),
                        &solid(wash.ink, 0.08 + state_alpha)?,
                    );
                    let fmt_button =
                        self.cached_text_format(design::fonts::scaled_size(11.5), true, 0)?;
                    self.draw_live_text(
                        dc,
                        &action.label,
                        &fmt_button,
                        rect(rc.left + 6.0, rc.top, rc.right - 6.0, rc.bottom),
                        TextStyle::solid(wash.ink),
                    )?;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn live_pill_width(&self, spec: &WidgetChipSpec) -> Option<f32> {
        spec.live_pill_width_with(|text, size, max| {
            let format = self
                .cached_text_format(design::fonts::scaled_size(size), true, 1)
                .ok()?;
            Some(self.live_text_width(text, &format, max))
        })
    }

    /// Live dock and island pill with brand, avatar, name and a trailing viewer badge.
    ///
    /// # Safety
    /// `dc` must be between `BeginDraw` and `EndDraw` with the DPI transform applied.
    #[allow(clippy::too_many_arguments)] // flat inputs of one cached chip surface
    pub(crate) unsafe fn paint_live_channel_pill(
        &self,
        dc: &ID2D1DeviceContext,
        platform: LivePlatform,
        pill: &LiveChannelPill,
        width: f32,
        height: f32,
        is_dark: bool,
    ) -> Result<()> {
        let colors = PillColors::resolve(platform, is_dark, (0, 0, 0));
        let cy = height * 0.5;
        // SAFETY: brushes and layouts belong to the live context.
        unsafe {
            design::brand_paths::draw_brand_logo(
                &self.d2d_factory,
                dc,
                platform.brand_id(),
                pill_logo_rect(cy),
                colors.brand,
                0.98,
            )?;
            let small_fmt = self.cached_text_format(design::fonts::scaled_size(11.5), true, 1)?;
            let count_w = self.live_text_width(&pill.viewers, &small_fmt, 80.0);
            let chip_r = width - PILL_RIGHT_PAD;
            let avatar_l = PILL_LOGO_X + PILL_LOGO_SIZE + PILL_GAP;
            let chip_l = (chip_r - pill_chip_width(count_w)).max(avatar_l);
            let show_avatar = chip_l >= pill_name_left() + PILL_GAP + 20.0;
            let name_l = if show_avatar {
                pill_name_left()
            } else {
                avatar_l
            };
            if show_avatar {
                self.draw_live_avatar(
                    dc,
                    rect(
                        avatar_l,
                        cy - PILL_AVATAR_SIZE * 0.5,
                        avatar_l + PILL_AVATAR_SIZE,
                        cy + PILL_AVATAR_SIZE * 0.5,
                    ),
                    &pill.monogram,
                    colors.brand,
                    colors.avatar_ink,
                    colors.ink,
                )?;
            }
            let chip = rect(
                chip_l,
                cy - PILL_CHIP_H * 0.5,
                chip_r,
                cy + PILL_CHIP_H * 0.5,
            );
            let chip_brush = dc.CreateSolidColorBrush(
                &color_rgba(colors.ink.0, colors.ink.1, colors.ink.2, 0.09),
                None,
            )?;
            dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: chip,
                    radiusX: PILL_CHIP_H * 0.5,
                    radiusY: PILL_CHIP_H * 0.5,
                },
                &chip_brush,
            );
            draw_fluent_str_d2d(
                self,
                dc,
                EYE_GLYPH,
                rect(
                    chip.left + PILL_CHIP_PAD,
                    chip.top,
                    chip.left + PILL_CHIP_PAD + PILL_EYE_W,
                    chip.bottom,
                ),
                11.0,
                colors.muted,
                1.0,
            )?;
            self.draw_live_text(
                dc,
                &pill.viewers,
                &small_fmt,
                rect(
                    chip.left + PILL_CHIP_PAD + PILL_EYE_W + 4.0,
                    chip.top,
                    chip.right - PILL_CHIP_PAD + 2.0,
                    chip.bottom,
                ),
                TextStyle::solid(colors.muted),
            )?;
            let name_fmt = self.cached_text_format(design::fonts::scaled_size(13.0), true, 1)?;
            self.draw_live_text(
                dc,
                &pill.channel,
                &name_fmt,
                rect(name_l, 0.0, (chip_l - PILL_GAP).max(name_l), height),
                TextStyle::solid(colors.ink),
            )
        }
    }

    /// Compact YouTube dock and island pill: logo, channel name, a slim progress bar and the
    /// elapsed time of the matched video.
    ///
    /// # Safety
    /// `dc` must be between `BeginDraw` and `EndDraw` with the DPI transform applied.
    #[allow(clippy::too_many_arguments)] // flat inputs of one cached chip surface
    pub(crate) unsafe fn paint_video_playback_pill(
        &self,
        dc: &ID2D1DeviceContext,
        channel: &str,
        playback: Option<&VideoPlaybackPill>,
        brand: Rgb,
        width: f32,
        height: f32,
        is_dark: bool,
    ) -> Result<()> {
        let colors = PillColors::resolve(LivePlatform::YouTube, is_dark, brand);
        let cy = height * 0.5;
        // SAFETY: brushes and layouts belong to the live context.
        unsafe {
            design::brand_paths::draw_brand_logo(
                &self.d2d_factory,
                dc,
                LivePlatform::YouTube.brand_id(),
                pill_logo_rect(cy),
                colors.brand,
                0.98,
            )?;
            let small_fmt = self.cached_text_format(design::fonts::scaled_size(11.5), true, 1)?;
            let elapsed = playback.map_or("", |p| p.elapsed.as_str());
            let time_w = self.live_text_width(elapsed, &small_fmt, 80.0);
            let time_l = width - PILL_RIGHT_PAD - time_w;
            self.draw_live_text(
                dc,
                elapsed,
                &small_fmt,
                rect(time_l, 0.0, width - PILL_RIGHT_PAD + 2.0, height),
                TextStyle::solid(colors.muted),
            )?;
            let name_l = PILL_LOGO_X + PILL_LOGO_SIZE + PILL_GAP;
            let bar_r = time_l - PILL_GAP;
            let bar_l = (bar_r - PILL_BAR_W).max(name_l + 30.0).min(bar_r);
            if bar_r > bar_l {
                let bar = rect(bar_l, cy - PILL_BAR_H * 0.5, bar_r, cy + PILL_BAR_H * 0.5);
                let radius = PILL_BAR_H * 0.5;
                let track = dc.CreateSolidColorBrush(
                    &color_rgba(colors.ink.0, colors.ink.1, colors.ink.2, 0.12),
                    None,
                )?;
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: bar,
                        radiusX: radius,
                        radiusY: radius,
                    },
                    &track,
                );
                let fill_w = (bar_r - bar_l)
                    * f32::from(playback.map_or(0, |p| p.ratio_permille.min(1000)))
                    / 1000.0;
                if fill_w >= 1.0 {
                    let fill = dc.CreateSolidColorBrush(
                        &color_rgba(colors.muted.0, colors.muted.1, colors.muted.2, 1.0),
                        None,
                    )?;
                    dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(bar_l, bar.top, bar_l + fill_w, bar.bottom),
                            radiusX: radius,
                            radiusY: radius,
                        },
                        &fill,
                    );
                }
            }
            let name_fmt = self.cached_text_format(design::fonts::scaled_size(13.0), true, 1)?;
            self.draw_live_text(
                dc,
                channel,
                &name_fmt,
                rect(name_l, 0.0, (bar_l - PILL_GAP).max(name_l), height),
                TextStyle::solid(colors.ink),
            )
        }
    }
}

impl WidgetChipSpec {
    /// Share pill geometry across the dock, island and settings preview. Only
    /// text measurement differs between DirectWrite and GPUI.
    pub(crate) fn live_pill_width_with(
        &self,
        measure: impl Fn(&str, f32, f32) -> Option<f32>,
    ) -> Option<f32> {
        match self {
            Self::Twitch {
                live: Some(pill), ..
            }
            | Self::Kick {
                live: Some(pill), ..
            } => {
                let name_w = measure(&pill.channel, 13.0, PILL_NAME_MAX_W)?;
                let count_w = measure(&pill.viewers, 11.5, 80.0)?;
                Some(
                    pill_name_left()
                        + name_w
                        + PILL_GAP
                        + pill_chip_width(count_w)
                        + PILL_RIGHT_PAD,
                )
            }
            Self::Social {
                label,
                playback,
                ambient: Some(_),
                ..
            } => {
                let name_w = measure(label, 13.0, PILL_NAME_MAX_W)?;
                let time_w = match playback {
                    Some(p) => measure(&p.elapsed, 11.5, 80.0)?,
                    None => 0.0,
                };
                Some(
                    PILL_LOGO_X
                        + PILL_LOGO_SIZE
                        + PILL_GAP
                        + name_w
                        + PILL_GAP
                        + PILL_BAR_W
                        + PILL_GAP
                        + time_w
                        + PILL_RIGHT_PAD,
                )
            }
            _ => None,
        }
    }
}

fn pill_logo_rect(cy: f32) -> D2D_RECT_F {
    rect(
        PILL_LOGO_X,
        cy - PILL_LOGO_SIZE * 0.5,
        PILL_LOGO_X + PILL_LOGO_SIZE,
        cy + PILL_LOGO_SIZE * 0.5,
    )
}

const fn pill_name_left() -> f32 {
    PILL_LOGO_X + PILL_LOGO_SIZE + PILL_GAP + PILL_AVATAR_SIZE + PILL_GAP
}

fn pill_chip_width(count_w: f32) -> f32 {
    PILL_CHIP_PAD + PILL_EYE_W + 4.0 + count_w + PILL_CHIP_PAD
}
