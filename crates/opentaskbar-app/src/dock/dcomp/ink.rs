//! Direct2D drawing helpers shared by the island card painters.
// Direct2D drawing is FFI; every call runs inside `DcompEngine::draw_surface`.
#![allow(clippy::undocumented_unsafe_blocks)]

use crate::dock::dcomp::*;
use crate::ui::flyout::FlyoutIcon;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
};
use windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush;
use windows::Win32::Graphics::DirectWrite::DWRITE_WORD_WRAPPING_WRAP;

pub(super) type Rect = (f32, f32, f32, f32);

/// Drawing helpers over one surface draw; every rect is offset by `origin`. All shapes and
/// text share one scratch brush that is recolored per call, so a redraw allocates a single
/// brush however many blocks it paints.
pub(super) struct Ink<'a> {
    pub(super) engine: &'a DcompEngine,
    pub(super) dc: &'a ID2D1RenderTarget,
    pub(super) origin: (f32, f32),
    pub(super) pal: design::Palette,
    pub(super) is_dark: bool,
    scratch: ID2D1SolidColorBrush,
}

impl<'a> Ink<'a> {
    pub(super) fn new(
        engine: &'a DcompEngine,
        dc: &'a ID2D1RenderTarget,
        origin: (f32, f32),
        is_dark: bool,
    ) -> Result<Self> {
        // SAFETY: `dc` is the live context of the surface being drawn.
        let scratch = unsafe { dc.CreateSolidColorBrush(&color_rgba(0, 0, 0, 0.0), None)? };
        Ok(Self {
            engine,
            dc,
            origin,
            pal: design::active_palette(is_dark),
            is_dark,
            scratch,
        })
    }

    pub(super) fn d2d(&self, r: Rect) -> D2D_RECT_F {
        D2D_RECT_F {
            left: r.0 - self.origin.0,
            top: r.1 - self.origin.1,
            right: r.2 - self.origin.0,
            bottom: r.3 - self.origin.1,
        }
    }

    pub(super) fn point(&self, x: f32, y: f32) -> Vector2 {
        Vector2 {
            X: x - self.origin.0,
            Y: y - self.origin.1,
        }
    }

    /// Optical white (dark themes) or black (light themes) overlay ink.
    ///
    /// Deliberately not a theme colour: this is the pure highlight/shade laid
    /// over coloured fills and imagery, where theme ink would tint the result.
    /// Neutral tracks, gridlines and soft fills use [`Self::theme_ink`].
    pub(super) fn neutral(&self) -> Rgb {
        if self.is_dark {
            (0xff, 0xff, 0xff)
        } else {
            (0x00, 0x00, 0x00)
        }
    }

    /// Theme ink for low-alpha neutral overlays (tracks, gridlines, soft fills).
    ///
    /// Mirrors the flyout gallery: an optical neutral overlay still follows the
    /// active theme's text ink instead of a fixed white/black, so theme packs
    /// keep every layer on their own palette.
    pub(super) fn theme_ink(&self) -> Rgb {
        self.pal.text_primary
    }

    /// Foreground that stays legible on the live accent fill.
    pub(super) fn accent_foreground(&self) -> Rgb {
        let accent =
            design::tokens::Rgba::from_rgb(self.pal.accent.0, self.pal.accent.1, self.pal.accent.2);
        let fg = accent.best_foreground(design::active_accent_text(), 4.5);
        (fg.r, fg.g, fg.b)
    }

    /// The scratch brush in `color`; it holds that color only until the next call.
    pub(super) unsafe fn brush(&self, color: Rgb, alpha: f32) -> &ID2D1SolidColorBrush {
        unsafe {
            self.scratch
                .SetColor(&color_rgba(color.0, color.1, color.2, alpha));
        }
        &self.scratch
    }

    pub(super) unsafe fn fill(&self, r: Rect, radius: f32, color: Rgb, alpha: f32) -> Result<()> {
        if r.2 - r.0 <= 0.0 || r.3 - r.1 <= 0.0 {
            return Ok(());
        }
        unsafe {
            let brush = self.brush(color, alpha);
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: self.d2d(r),
                    radiusX: radius,
                    radiusY: radius,
                },
                brush,
            );
        }
        Ok(())
    }

    pub(super) unsafe fn outline(
        &self,
        r: Rect,
        radius: f32,
        color: Rgb,
        alpha: f32,
    ) -> Result<()> {
        unsafe {
            let brush = self.brush(color, alpha);
            self.dc.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: self.d2d((r.0 + 0.5, r.1 + 0.5, r.2 - 0.5, r.3 - 0.5)),
                    radiusX: radius,
                    radiusY: radius,
                },
                brush,
                1.0,
                None,
            );
        }
        Ok(())
    }

    pub(super) unsafe fn vline(
        &self,
        x: f32,
        top: f32,
        bottom: f32,
        color: Rgb,
        alpha: f32,
    ) -> Result<()> {
        unsafe {
            let brush = self.brush(color, alpha);
            self.dc
                .DrawLine(self.point(x, top), self.point(x, bottom), brush, 1.0, None);
        }
        Ok(())
    }

    pub(super) fn format(&self, size: f32, bold: bool, align: u8) -> Result<IDWriteTextFormat> {
        self.engine
            .cached_text_format(design::fonts::scaled_size(size), bold, align)
    }

    /// Advance width of `text`, used to lay out left-aligned pill content.
    pub(super) fn measure(&self, text: &str, size: f32, bold: bool) -> f32 {
        super::system_paint::measure_text(self.engine, text, size, bold)
    }

    /// Single-line text with tabular numerals; `align` is 0 center, 1 leading, 2 trailing.
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn text(
        &self,
        text: &str,
        size: f32,
        bold: bool,
        align: u8,
        r: Rect,
        color: Rgb,
        alpha: f32,
    ) -> Result<()> {
        if text.is_empty() || r.2 - r.0 < 1.0 {
            return Ok(());
        }
        let fmt = self.format(size, bold, align)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let layout = self.engine.dwrite_factory.CreateTextLayout(
                &wide,
                &fmt,
                r.2 - r.0,
                (r.3 - r.1).max(1.0),
            )?;
            let _ = layout.SetTypography(
                &self.engine.tnum_typo,
                windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: wide.len() as u32,
                },
            );
            let brush = self.brush(color, alpha);
            self.dc.DrawTextLayout(
                self.point(r.0, r.1),
                &layout,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        Ok(())
    }

    pub(super) unsafe fn glyph(
        &self,
        glyph: &str,
        r: Rect,
        size: f32,
        color: Rgb,
        alpha: f32,
    ) -> Result<()> {
        unsafe { draw_fluent_str_d2d(self.engine, self.dc, glyph, self.d2d(r), size, color, alpha) }
    }

    /// Smoothed line chart of `values` (`0..=1`) with a translucent area under it.
    pub(super) unsafe fn sparkline(
        &self,
        r: Rect,
        values: &[f32],
        color: Rgb,
        area_alpha: f32,
    ) -> Result<()> {
        if values.len() < 2 || r.2 - r.0 < 4.0 || r.3 - r.1 < 4.0 {
            return Ok(());
        }
        let step = (r.2 - r.0) / (values.len() - 1) as f32;
        let points: Vec<Vector2> = values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let y = r.3 - 1.0 - v.clamp(0.0, 1.0) * (r.3 - r.1 - 2.0);
                self.point(r.0 + i as f32 * step, y)
            })
            .collect();
        let build = |closed: bool| -> Result<ID2D1PathGeometry> {
            unsafe {
                let path = self.engine.d2d_factory.CreatePathGeometry()?;
                let sink = path.Open()?;
                sink.BeginFigure(
                    points[0],
                    if closed {
                        D2D1_FIGURE_BEGIN_FILLED
                    } else {
                        D2D1_FIGURE_BEGIN_HOLLOW
                    },
                );
                for pair in points.windows(2) {
                    let mid = (pair[0].X + pair[1].X) * 0.5;
                    sink.AddBezier(
                        &windows::Win32::Graphics::Direct2D::Common::D2D1_BEZIER_SEGMENT {
                            point1: Vector2 {
                                X: mid,
                                Y: pair[0].Y,
                            },
                            point2: Vector2 {
                                X: mid,
                                Y: pair[1].Y,
                            },
                            point3: pair[1],
                        },
                    );
                }
                if closed {
                    let bottom = r.3 - self.origin.1;
                    let last = points[points.len() - 1];
                    sink.AddLine(Vector2 {
                        X: last.X,
                        Y: bottom,
                    });
                    sink.AddLine(Vector2 {
                        X: points[0].X,
                        Y: bottom,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                } else {
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                }
                sink.Close()?;
                Ok(path.into())
            }
        };
        unsafe {
            if area_alpha > 0.0 {
                let area = build(true)?;
                self.dc
                    .FillGeometry(&area, self.brush(color, area_alpha), None);
            }
            let line = build(false)?;
            self.dc.DrawGeometry(
                &line,
                self.brush(color, 0.95),
                1.5,
                Some(&self.engine.round_stroke),
            );
        }
        Ok(())
    }

    pub(super) unsafe fn icon(&self, icon: &FlyoutIcon, r: Rect) -> Result<bool> {
        let Some(pitch) = bgra_upload_pitch(icon.width, icon.height, icon.bgra.len()) else {
            return Ok(false);
        };
        let props = windows::Win32::Graphics::Direct2D::D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        unsafe {
            let bitmap = self.dc.CreateBitmap(
                D2D_SIZE_U {
                    width: icon.width,
                    height: icon.height,
                },
                Some(icon.bgra.as_ptr().cast()),
                pitch,
                &raw const props,
            )?;
            self.dc.DrawBitmap(
                &bitmap,
                Some(&self.d2d(r)),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
        Ok(true)
    }

    /// Battery capsule with a terminal nub; a bolt sits inside while charging.
    /// Emerald green is used only while charging; normal state uses the accent colour.
    pub(super) unsafe fn battery(&self, r: Rect, percent: u32, charging: bool) -> Result<()> {
        let pal = &self.pal;
        let emerald = crate::dock::dcomp::chips::wireless_battery::emerald_rgb(self.is_dark);
        let edge = if charging {
            emerald
        } else {
            pal.text_secondary
        };
        let body = (r.0, r.1, r.2 - 3.0, r.3);
        let h = r.3 - r.1;
        unsafe {
            self.outline(body, 4.0, edge, 0.9)?;
            self.fill(
                (body.2 + 1.0, r.1 + h * 0.32, r.2, r.3 - h * 0.32),
                1.0,
                edge,
                0.9,
            )?;
            let inner = (body.0 + 2.0, body.1 + 2.0, body.2 - 2.0, body.3 - 2.0);
            let fill_w = (inner.2 - inner.0) * (percent.min(100) as f32 / 100.0);
            let fill = if charging {
                emerald
            } else if percent <= 10 {
                pal.danger
            } else if percent <= 20 {
                pal.warning
            } else {
                pal.accent
            };
            self.fill(
                (inner.0, inner.1, inner.0 + fill_w, inner.3),
                2.0,
                fill,
                0.95,
            )?;
            if charging {
                self.glyph("\u{E945}", body, (h - 2.0).max(8.0), pal.surface, 1.0)?;
            }
        }
        Ok(())
    }

    /// Thin value bar: track plus fill (fills from inline-start edge).
    pub(super) unsafe fn bar(&self, r: Rect, ratio: f32, color: Rgb) -> Result<()> {
        let radius = (r.3 - r.1) * 0.5;
        let rtl = opentaskbar_ui::direction::direction().is_rtl();
        unsafe {
            self.fill(
                r,
                radius,
                self.theme_ink(),
                if self.is_dark { 0.14 } else { 0.10 },
            )?;
            let fill_w = (r.2 - r.0) * ratio.clamp(0.0, 1.0);
            if fill_w >= 1.0 {
                let clamped = fill_w.max(radius * 2.0).min(r.2 - r.0);
                let (fl, fr) = if rtl {
                    (r.2 - clamped, r.2)
                } else {
                    (r.0, r.0 + clamped)
                };
                self.fill((fl, r.1, fr, r.3), radius, color, 0.95)?;
            }
        }
        Ok(())
    }

    /// Button chrome: hover/pressed lift a soft fill; `on` uses the selected fill.
    pub(super) unsafe fn button(
        &self,
        r: Rect,
        radius: f32,
        on: bool,
        hovered: bool,
        pressed: bool,
    ) -> Result<()> {
        let pal = &self.pal;
        unsafe {
            if on {
                let alpha = if pressed { 0.78 } else { 1.0 };
                self.fill(r, radius, pal.selected_fill, alpha)?;
            } else {
                let base = if self.is_dark { 0.07 } else { 0.05 };
                let lift = if pressed {
                    0.10
                } else if hovered {
                    0.05
                } else {
                    0.0
                };
                self.fill(r, radius, self.theme_ink(), base + lift)?;
            }
        }
        Ok(())
    }

    /// Text that wraps onto further lines inside `r`, leading aligned.
    pub(super) unsafe fn wrapped(
        &self,
        text: &str,
        size: f32,
        bold: bool,
        r: Rect,
        color: Rgb,
        alpha: f32,
    ) -> Result<()> {
        if text.is_empty() || r.2 - r.0 < 1.0 {
            return Ok(());
        }
        let fmt = self.format(size, bold, 1)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let layout = self.engine.dwrite_factory.CreateTextLayout(
                &wide,
                &fmt,
                r.2 - r.0,
                (r.3 - r.1).max(1.0),
            )?;
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            self.dc.DrawTextLayout(
                self.point(r.0, r.1),
                &layout,
                self.brush(color, alpha),
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        Ok(())
    }
}
