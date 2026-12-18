#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
use crate::dock::dcomp::*;

impl DcompEngine {
    pub(crate) fn create_group_overflow_badge_surface(
        &self,
        extra_count: usize,
        is_dark: bool,
        dpi: f32,
    ) -> Result<IDCompositionSurface> {
        let (width_dips, height_dips, label) = group_overflow_badge_layout(extra_count);
        let width_px = (width_dips * dpi).ceil().max(1.0) as u32;
        let height_px = (height_dips * dpi).ceil().max(1.0) as u32;
        let pal = design::active_palette(is_dark);
        let (red, green, blue) = pal.accent;
        let background = color_rgba(red, green, blue, 1.0);
        // Contrast-derived ink on the actual accent fill, honouring an authored
        // `AccentText`; the badge must not assume the canvas colour is readable.
        let ink = design::tokens::Rgba::from_rgb(red, green, blue)
            .best_foreground(design::active_accent_text(), 4.5);
        let foreground = color_rgba(ink.r, ink.g, ink.b, 1.0);
        let text: windows::core::HSTRING = HSTRING::from(label);
        self.draw_surface(width_px, height_px, |dc, w, h| unsafe {
            let bg = dc.CreateSolidColorBrush(&background, None)?;
            let fg = dc.CreateSolidColorBrush(&foreground, None)?;
            let pill = rrect(0.5, 0.5, w - 0.5, h - 0.5, h * 0.5);
            dc.FillRoundedRectangle(&pill, &bg);
            let format = self.cached_text_format(10.5 * dpi, true, 0)?;
            dc.DrawText(
                &text,
                &format,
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

    pub fn create_widget_text_surface(
        &self,
        primary: &str,
        secondary: Option<&str>,
        width_dips: f32,
        height_dips: f32,
        dpi: f32,
        is_dark: bool,
    ) -> Result<IDCompositionSurface> {
        let w_px = (width_dips * dpi).ceil().max(1.0) as u32;
        let h_px = (height_dips * dpi).ceil().max(1.0) as u32;
        let primary_w: Vec<u16> = primary.encode_utf16().collect();
        let secondary_w: Option<Vec<u16>> = secondary.map(|s| s.encode_utf16().collect());
        let pal = design::active_palette(is_dark);
        let (fg_primary, fg_secondary) = (
            color_rgba(
                pal.text_primary.0,
                pal.text_primary.1,
                pal.text_primary.2,
                0.96,
            ),
            color_rgba(
                pal.text_secondary.0,
                pal.text_secondary.1,
                pal.text_secondary.2,
                0.90,
            ),
        );
        let sec_fmt = unsafe {
            let fmt = self.dwrite_factory.CreateTextFormat(
                &HSTRING::from(design::fonts::dwrite_ui_family_for_weight(500).as_str()),
                None,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                design::fonts::scaled_size(10.5),
                &HSTRING::from(design::fonts::ui_locale().as_str()),
            )?;
            fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            fmt
        };

        self.draw_surface(w_px, h_px, |dc, _w, _h| unsafe {
            let p_brush = dc.CreateSolidColorBrush(&fg_primary, None)?;
            let s_brush = dc.CreateSolidColorBrush(&fg_secondary, None)?;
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
            if let Some(ref sw) = secondary_w {
                let mid = height_dips * 0.52;
                dc.DrawText(
                    &primary_w,
                    &self.tooltip_format,
                    &D2D_RECT_F {
                        left: 0.0,
                        top: 2.0,
                        right: width_dips,
                        bottom: mid + 2.0,
                    },
                    &p_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                );
                dc.DrawText(
                    sw,
                    &sec_fmt,
                    &D2D_RECT_F {
                        left: 0.0,
                        top: mid - 1.0,
                        right: width_dips,
                        bottom: height_dips - 2.0,
                    },
                    &s_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                );
            } else {
                dc.DrawText(
                    &primary_w,
                    &self.tooltip_format,
                    &D2D_RECT_F {
                        left: 0.0,
                        top: 0.0,
                        right: width_dips,
                        bottom: height_dips,
                    },
                    &p_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            Ok(())
        })
    }

    /// Notification badge: red unread dot (`u32::MAX` sentinel) or numbered capsule pill
    /// (`1..=99+`) with a subtle 1 DIP dark/light contrast rim (`TrackedWindow.HasNotification`).
    pub fn create_notification_badge_surface(
        &self,
        count: u32,
        is_dark: bool,
        dpi: f32,
    ) -> Result<IDCompositionSurface> {
        let (w_dips, h_dips, label) = notification_badge_layout(count);
        let w_px = (w_dips * dpi).ceil().max(1.0) as u32;
        let h_px = (h_dips * dpi).ceil().max(1.0) as u32;
        let pal = design::active_palette(is_dark);
        let rim_color = color_rgba(pal.canvas.0, pal.canvas.1, pal.canvas.2, 0.88);
        let bg_rgb = pal.danger;
        let fg_rgba =
            design::tokens::Rgba::from_rgb(bg_rgb.0, bg_rgb.1, bg_rgb.2).best_foreground(None, 4.5);
        self.draw_surface(w_px, h_px, |dc, w, h| unsafe {
            let bg =
                dc.CreateSolidColorBrush(&color_rgba(bg_rgb.0, bg_rgb.1, bg_rgb.2, 1.0), None)?;
            let rim = dc.CreateSolidColorBrush(&rim_color, None)?;
            let rim_w = (1.0 * dpi).max(1.0);
            let inset = rim_w * 0.5;
            match label {
                None => {
                    let ell = D2D1_ELLIPSE {
                        point: Vector2 {
                            X: w * 0.5,
                            Y: h * 0.5,
                        },
                        radiusX: (w * 0.5 - inset).max(1.0),
                        radiusY: (h * 0.5 - inset).max(1.0),
                    };
                    dc.FillEllipse(&ell, &bg);
                    dc.DrawEllipse(&ell, &rim, rim_w, None);
                }
                Some(text_label) => {
                    let pill_h = (h - rim_w).max(2.0);
                    let pill = rrect(
                        inset,
                        inset,
                        (w - inset).max(inset + 2.0),
                        (h - inset).max(inset + 2.0),
                        pill_h * 0.5,
                    );
                    dc.FillRoundedRectangle(&pill, &bg);
                    dc.DrawRoundedRectangle(&pill, &rim, rim_w, None);
                    let fmt = self.cached_text_format(10.0 * dpi, true, 0)?;
                    let fg = dc.CreateSolidColorBrush(
                        &color_rgba(fg_rgba.r, fg_rgba.g, fg_rgba.b, 1.0),
                        None,
                    )?;
                    let text: windows::core::HSTRING = HSTRING::from(text_label.as_ref());
                    dc.DrawText(
                        &text,
                        &fmt,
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
                }
            }
            Ok(())
        })
    }
}

pub unsafe fn draw_fluent_str_d2d(
    engine: &DcompEngine,
    dc: &ID2D1DeviceContext,
    glyph_str: &str,
    dest: D2D_RECT_F,
    font_size: f32,
    color: Rgb,
    alpha: f32,
) -> Result<()> {
    let glyph: Vec<u16> = glyph_str.encode_utf16().collect();
    let col = color_rgba(color.0, color.1, color.2, alpha);
    unsafe {
        let fmt = fluent_glyph_format(engine, font_size)?;
        let brush = dc.CreateSolidColorBrush(&col, None)?;
        dc.DrawText(
            &glyph,
            &fmt,
            &dest,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
        );
    }
    Ok(())
}

pub(crate) fn fluent_glyph_format(
    engine: &DcompEngine,
    font_size: f32,
) -> Result<windows::Win32::Graphics::DirectWrite::IDWriteTextFormat> {
    // SAFETY: the engine owns the live DirectWrite factory and text formats.
    unsafe {
        let key = font_size.to_bits();
        let cached = engine.glyph_formats.borrow_mut().get_mut(&key).cloned();
        let fmt = if let Some(cached) = cached {
            cached
        } else {
            let fmt = engine.dwrite_factory.CreateTextFormat(
                &HSTRING::from(design::icons::icon_font_family()),
                None,
                windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font_size,
                &HSTRING::from(design::fonts::ui_locale().as_str()),
            )?;
            fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            engine.glyph_formats.borrow_mut().insert(key, fmt.clone());
            fmt
        };
        Ok(fmt)
    }
}

/// Center visible glyph ink within a vertically centered DirectWrite layout.
/// Signed overhangs account for whitespace at both vertical edges.
pub(crate) fn text_ink_center_offset(
    layout: &windows::Win32::Graphics::DirectWrite::IDWriteTextLayout,
) -> f32 {
    // SAFETY: layout is a live DirectWrite object.
    if let Ok(overhangs) = unsafe { layout.GetOverhangMetrics() } {
        (overhangs.top - overhangs.bottom) * 0.5
    } else {
        0.0
    }
}

pub unsafe fn draw_fluent_glyph_d2d(
    engine: &DcompEngine,
    dc: &ID2D1DeviceContext,
    icon: AppIcon,
    dest: D2D_RECT_F,
    font_size: f32,
    color: Rgb,
    alpha: f32,
) -> Result<()> {
    unsafe {
        draw_fluent_str_d2d(
            engine,
            dc,
            icons::fluent_glyph(icon),
            dest,
            font_size,
            color,
            alpha,
        )
    }
}
