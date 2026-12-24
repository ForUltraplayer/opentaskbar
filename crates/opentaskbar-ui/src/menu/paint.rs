#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::map_unwrap_or)]
use crate::menu::*;

pub fn create_menu_formats() -> Option<MenuTextFormats> {
    unsafe {
        let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
        // Single verified installed family name for DirectWrite (never a CSS comma list).
        let ui_font = HSTRING::from(fonts::dwrite_ui_family().as_str());
        let icon_font = HSTRING::from(opentaskbar_design::icons::icon_font_family());
        let locale = HSTRING::from(fonts::ui_locale().as_str());

        let rtl = crate::direction::direction().is_rtl();
        let reading_direction = if rtl {
            windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
        } else {
            windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
        };
        let text_fmt = dwrite
            .CreateTextFormat(
                &ui_font,
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                fonts::scaled_role_size(TypeRole::Control),
                &locale,
            )
            .ok()?;
        let _ = text_fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        let _ = text_fmt.SetReadingDirection(reading_direction);
        let _ = text_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = text_fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        let trim = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        if let Ok(ellipsis) = dwrite.CreateEllipsisTrimmingSign(&text_fmt) {
            let _ = text_fmt.SetTrimming(&trim, &ellipsis);
        }

        let hint_fmt = dwrite
            .CreateTextFormat(
                &ui_font,
                None,
                fonts::dwrite_role_weight(TypeRole::Metadata),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                fonts::scaled_role_size(TypeRole::Metadata),
                &locale,
            )
            .ok()?;
        // Keep shortcut hints (e.g. `Ctrl+C`) in LTR reading order so `+`
        // and key labels never bidi-reorder inside an RTL menu; align to the
        // physical opposite edge of the menu row.
        let _ = hint_fmt.SetTextAlignment(if rtl {
            DWRITE_TEXT_ALIGNMENT_LEADING
        } else {
            DWRITE_TEXT_ALIGNMENT_TRAILING
        });
        let _ = hint_fmt.SetReadingDirection(
            windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_LEFT_TO_RIGHT,
        );
        let _ = hint_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = hint_fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);

        let icon_fmt = dwrite
            .CreateTextFormat(
                &icon_font,
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                fonts::scaled_size(15.0),
                &locale,
            )
            .ok()?;
        let _ = icon_fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        let _ = icon_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

        let chevron_fmt = dwrite
            .CreateTextFormat(
                &icon_font,
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                fonts::scaled_size(10.0),
                &locale,
            )
            .ok()?;
        let _ = chevron_fmt.SetTextAlignment(if rtl {
            DWRITE_TEXT_ALIGNMENT_LEADING
        } else {
            DWRITE_TEXT_ALIGNMENT_TRAILING
        });
        let _ = chevron_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

        Some(MenuTextFormats {
            dwrite,
            text_fmt,
            hint_fmt,
            icon_fmt,
            chevron_fmt,
        })
    }
}

pub fn create_menu_d2d(
    hwnd: HWND,
    width_px: u32,
    height_px: u32,
    dpi: f32,
    formats: Option<MenuTextFormats>,
) -> Option<MenuD2d> {
    let formats = formats.or_else(create_menu_formats)?;
    let dpi = dpi.max(0.5);
    unsafe {
        let factory: ID2D1Factory =
            D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0 * dpi,
            dpiY: 96.0 * dpi,
            ..Default::default()
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd: WinHwnd(hwnd),
            pixelSize: D2D_SIZE_U {
                width: width_px.max(1),
                height: height_px.max(1),
            },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        let rt = factory
            .CreateHwndRenderTarget(&rt_props, &hwnd_props)
            .ok()?;
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

        Some(MenuD2d { rt, formats })
    }
}

pub fn measure_text_width_dwrite(
    dwrite: &IDWriteFactory,
    fmt: &IDWriteTextFormat,
    text: &str,
) -> Option<f32> {
    if text.is_empty() {
        return Some(0.0);
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let layout = unsafe { dwrite.CreateTextLayout(&wide, fmt, 4096.0, 64.0).ok()? };
    let mut metrics = DWRITE_TEXT_METRICS::default();
    unsafe {
        layout.GetMetrics(&mut metrics).ok()?;
    }
    Some(metrics.widthIncludingTrailingWhitespace.ceil())
}

pub fn estimate_text_width_dips(text: &str, font_size_dips: f32) -> f32 {
    let mut units = 0.0_f32;
    for ch in text.chars() {
        units += match ch {
            ' ' | 'i' | 'l' | 'I' | 'ı' | '.' | ',' | ':' | ';' | '!' | '|' | '\'' => 0.34,
            'f' | 'j' | 'r' | 't' | '(' | ')' | '[' | ']' | '-' | '/' => 0.42,
            'm' | 'w' | 'M' | 'W' => 0.84,
            c if c.is_uppercase() => 0.68,
            c if c as u32 > 0x2E80 => 1.0,
            _ => 0.56,
        };
    }
    (units * font_size_dips).ceil()
}

pub fn menu_max_width_dips() -> f32 {
    fonts::scaled_size(MENU_MAX_W_DIPS).max(MENU_W_DIPS)
}

/// Shifts a row's DIP vertical bounds by the scroll offset and reports whether
/// it intersects the viewport. Used by painting to skip rows outside the
/// capped window while keeping hit-testing in lockstep.
#[must_use]
pub fn visible_row_bounds_dips(
    top: f32,
    bottom: f32,
    scroll_dips: f32,
    viewport_h_dips: f32,
) -> Option<(f32, f32)> {
    let top = top - scroll_dips;
    let bottom = bottom - scroll_dips;
    (bottom > 0.0 && top < viewport_h_dips).then_some((top, bottom))
}

pub fn compute_menu_width_dips_with(
    entries: &[MenuEntry],
    min_w: f32,
    max_w: f32,
    mut measure_label: impl FnMut(&str) -> f32,
    mut measure_hint: impl FnMut(&str) -> f32,
) -> f32 {
    // Horizontal chrome matches `draw_menu_entries_rt`:
    // - Item: PAD_X + 36.0 left icon column, PAD_X + 10.0 right inset (56.0 DIPs),
    //   plus MENU_WIDTH_HEADROOM_DIPS (8.0 DIPs) breathing room for DirectWrite diacritics/overhang.
    // - Submenu: PAD_X + 36.0 left icon column, PAD_X + 24.0 chevron inset (70.0 DIPs),
    //   plus MENU_WIDTH_HEADROOM_DIPS.
    let item_chrome = PAD_X_DIPS * 2.0 + 36.0 + 10.0 + MENU_WIDTH_HEADROOM_DIPS;
    let submenu_chrome = PAD_X_DIPS * 2.0 + 36.0 + 24.0 + MENU_WIDTH_HEADROOM_DIPS;
    let mut needed = min_w;
    for entry in entries {
        let row_w = match entry {
            MenuEntry::Item {
                label, shortcut, ..
            } => {
                let label_w = measure_label(label);
                match shortcut.as_deref() {
                    Some(sc) if !sc.is_empty() => {
                        item_chrome + label_w + MENU_LABEL_SHORTCUT_GAP_DIPS + measure_hint(sc)
                    }
                    _ => item_chrome + label_w,
                }
            }
            MenuEntry::Submenu { label, .. } => submenu_chrome + measure_label(label),
            MenuEntry::Separator => 0.0,
        };
        needed = needed.max(row_w);
    }
    needed.clamp(min_w, max_w.max(min_w)).ceil()
}

pub fn compute_menu_width_dips_with_formats(
    entries: &[MenuEntry],
    min_w: f32,
    max_w: f32,
    formats: Option<&MenuTextFormats>,
) -> f32 {
    let label_size = fonts::scaled_role_size(TypeRole::Control);
    let hint_size = fonts::scaled_role_size(TypeRole::Metadata);
    if let Some(fmts) = formats {
        compute_menu_width_dips_with(
            entries,
            min_w,
            max_w,
            |text| {
                measure_text_width_dwrite(&fmts.dwrite, &fmts.text_fmt, text)
                    .map(|w| w + 4.0)
                    .unwrap_or_else(|| estimate_text_width_dips(text, label_size))
            },
            |text| {
                measure_text_width_dwrite(&fmts.dwrite, &fmts.hint_fmt, text)
                    .map(|w| w + 2.0)
                    .unwrap_or_else(|| estimate_text_width_dips(text, hint_size))
            },
        )
    } else {
        compute_menu_width_dips_with(
            entries,
            min_w,
            max_w,
            |text| estimate_text_width_dips(text, label_size),
            |text| estimate_text_width_dips(text, hint_size),
        )
    }
}

/// Computes the pixel-snapped DIP destination rect for a menu row bitmap icon.
///
/// Matches the 16 DIP optical weight of Windows 11 context menu icons and
/// centers the bitmap inside the same 24 DIP icon column (`left + 6 .. left + 30`)
/// used by Fluent glyphs so mixed glyph/bitmap rows align cleanly across DPIs.
#[must_use]
pub(crate) fn menu_item_image_rect(left: f32, top: f32, bottom: f32, dpi: f32) -> D2D_RECT_F {
    let dpi = if dpi.is_finite() && dpi > 0.0 {
        dpi.max(0.5)
    } else {
        1.0
    };
    let row_h = (bottom - top).max(0.0);
    let max_side = (row_h - 8.0).clamp(12.0, 22.0);
    let side_dips = fonts::scaled_size(16.0).clamp(14.0, max_side);
    // Snap size and top-left to physical pixels to avoid half-pixel resampling blur.
    let side = ((side_dips * dpi).round().max(1.0)) / dpi;
    let icon_left = ((left + 6.0 + (24.0 - side) * 0.5) * dpi).round() / dpi;
    let icon_top = ((top + (row_h - side) * 0.5) * dpi).round() / dpi;
    D2D_RECT_F {
        left: icon_left,
        top: icon_top,
        right: icon_left + side,
        bottom: icon_top + side,
    }
}

/// Uploads a straight-BGRA32 app or Jump List icon into a D2D bitmap and draws
/// it in the row's icon column. The bitmap is render-target-bound and released
/// automatically when this function returns.
fn draw_menu_item_image(
    rt: &ID2D1RenderTarget,
    image: &MenuBitmap,
    left: f32,
    top: f32,
    bottom: f32,
    dpi: f32,
) {
    if !image.is_usable() {
        return;
    }
    let width = image.width;
    let height = image.height;
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    // Premultiply the straight-alpha pixels (D2D premultiplied target).
    let mut premul = Vec::with_capacity(width as usize * height as usize * 4);
    for px in image
        .bgra
        .as_chunks::<4>()
        .0
        .iter()
        .take(width as usize * height as usize)
    {
        let a = u16::from(px[3]);
        premul.push(((u16::from(px[0]) * a + 127) / 255) as u8);
        premul.push(((u16::from(px[1]) * a + 127) / 255) as u8);
        premul.push(((u16::from(px[2]) * a + 127) / 255) as u8);
        premul.push(px[3]);
    }
    let Ok(bitmap) = (unsafe {
        rt.CreateBitmap(
            D2D_SIZE_U { width, height },
            Some(premul.as_ptr().cast()),
            width * 4,
            &props,
        )
    }) else {
        return;
    };
    let dst = menu_item_image_rect(left, top, bottom, dpi);
    unsafe {
        rt.DrawBitmap(
            &bitmap,
            Some(&dst),
            1.0,
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            None,
        );
    }
}

/// Draws the Fluent glyph for a row, unless the row intentionally has no icon.
fn draw_menu_icon_glyph(
    rt: &ID2D1RenderTarget,
    fmts: &MenuTextFormats,
    icon: MenuIcon,
    inline: (f32, f32),
    top: f32,
    bottom: f32,
    brush: &ID2D1SolidColorBrush,
) {
    let Some(app_icon) = to_app_icon(icon) else {
        return;
    };
    let glyph_w: Vec<u16> = icons::fluent_glyph(app_icon).encode_utf16().collect();
    let (left, right) = inline;
    // SAFETY: `rt`, `fmts.icon_fmt` and `brush` are live D2D objects borrowed
    // from the active render pass; all rects are finite DIP coordinates.
    unsafe {
        rt.DrawText(
            &glyph_w,
            &fmts.icon_fmt,
            &D2D_RECT_F {
                left,
                top,
                right,
                bottom,
            },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

/// Hue-preserving readable ink for destructive text painted at `alpha` over
/// `fill`. Keeps `danger_fg` when the painted result clears 4.5:1; otherwise
/// walks it toward the endpoint (black or white) that can actually reach the
/// target, so the direction is chosen by achievable contrast rather than by a
/// luminance heuristic. The contract is total: if no hue-preserving mix
/// passes, the best achievable endpoint is returned.
fn danger_ink_on(fill: opentaskbar_design::tokens::Rgba, base: Rgb, alpha: f32) -> Rgb {
    use opentaskbar_design::tokens::Rgba;
    let paint = |ink: Rgba| {
        ink.with_alpha((alpha.clamp(0.0, 1.0) * 255.0).round() as u8)
            .composite_over(fill)
    };
    let base = Rgba::from_rgb(base.0, base.1, base.2);
    if fill.contrast_ratio(paint(base)) >= 4.5 {
        return (base.r, base.g, base.b);
    }
    let black = Rgba::from_rgb(0, 0, 0);
    let white = Rgba::from_rgb(255, 255, 255);
    let target = if fill.contrast_ratio(paint(black)) >= fill.contrast_ratio(paint(white)) {
        black
    } else {
        white
    };
    let mut ink = target;
    for step in 1..=50 {
        let candidate = base.mix(target, f64::from(step) / 50.0);
        ink = candidate;
        if fill.contrast_ratio(paint(candidate)) >= 4.5 {
            break;
        }
    }
    (ink.r, ink.g, ink.b)
}

/// Keeps the one-DIP hover edge inside the filled pill.
fn hover_edge_rect(pill: D2D1_ROUNDED_RECT) -> D2D1_ROUNDED_RECT {
    let rect = pill.rect;
    D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: rect.left + 0.5,
            top: rect.top + 0.5,
            right: (rect.right - 0.5).max(rect.left + 0.5),
            bottom: (rect.bottom - 0.5).max(rect.top + 0.5),
        },
        radiusX: (pill.radiusX - 0.5).max(0.0),
        radiusY: (pill.radiusY - 0.5).max(0.0),
    }
}

/// Every colour of one menu paint, resolved for the surface below the text.
pub(crate) struct MenuInks {
    pub(crate) clear: D2D1_COLOR_F,
    pub(crate) hover: D2D1_COLOR_F,
    /// Soft outline of the hovered row; transparent outside frosted glass.
    pub(crate) hover_edge: D2D1_COLOR_F,
    pub(crate) danger_hover: D2D1_COLOR_F,
    pub(crate) danger_hover_border: D2D1_COLOR_F,
    pub(crate) text: D2D1_COLOR_F,
    pub(crate) text_active: D2D1_COLOR_F,
    pub(crate) icon: D2D1_COLOR_F,
    pub(crate) hint: D2D1_COLOR_F,
    pub(crate) hint_active: D2D1_COLOR_F,
    pub(crate) chevron_open: D2D1_COLOR_F,
    pub(crate) danger_idle: D2D1_COLOR_F,
    pub(crate) danger: D2D1_COLOR_F,
    pub(crate) separator: D2D1_COLOR_F,
    pub(crate) accent: D2D1_COLOR_F,
    pub(crate) border: Rgb,
}

impl MenuInks {
    pub(crate) fn resolve(
        is_dark: bool,
        border: BorderStyle,
        acrylic: bool,
        transparent_glass_bg: bool,
    ) -> Self {
        use opentaskbar_design::tokens::Rgba;

        let col = |c: Rgb, a: f32| rgba_f(c.0, c.1, c.2, a);
        if let Some((ink, base)) = border.system_colors {
            // High contrast: the hovered row swaps the system pair.
            return Self {
                clear: col(base, 1.0),
                hover: col(ink, 1.0),
                hover_edge: col(ink, 1.0),
                danger_hover: col(ink, 1.0),
                danger_hover_border: col(ink, 1.0),
                text: col(ink, 1.0),
                text_active: col(base, 1.0),
                icon: col(ink, 1.0),
                hint: col(ink, 1.0),
                hint_active: col(base, 1.0),
                chevron_open: col(base, 1.0),
                danger_idle: col(ink, 1.0),
                danger: col(base, 1.0),
                separator: col(ink, 1.0),
                accent: col(ink, 1.0),
                border: ink,
            };
        }
        // Live (theme-pack / editor aware) palette; identical to the base palette for the
        // stock theme.
        let pal = opentaskbar_design::active_palette(is_dark);
        let themed = opentaskbar_design::theme::has_active_theme_customization();
        let frosted = border.glass_config.frosted.filter(|_| transparent_glass_bg);

        // Transparent Glass keeps a fully clear background so `SpatialGlassHost` shows through.
        let clear = if transparent_glass_bg {
            rgba_f(0, 0, 0, 0.0)
        } else if acrylic {
            let alpha = if is_dark {
                border.glass_tint_alpha.clamp(0.14, 0.45)
            } else {
                border.glass_tint_alpha.clamp(0.18, 0.50)
            };
            col(pal.surface, alpha)
        } else {
            col(pal.surface, 0.98)
        };
        // Stock glass keeps its neutral veil hover; themed glass and opaque menus use the
        // palette hover colour.
        let hover = if transparent_glass_bg && !themed {
            if is_dark {
                rgba_f(0xff, 0xff, 0xff, 0.13)
            } else {
                rgba_f(0x00, 0x00, 0x00, 0.08)
            }
        } else {
            col(pal.hover, if transparent_glass_bg { 0.62 } else { 0.95 })
        };
        let hover_edge = match (frosted.is_some(), is_dark) {
            (true, true) => rgba_f(0xff, 0xff, 0xff, 0.14),
            (true, false) => rgba_f(0x00, 0x00, 0x00, 0.10),
            (false, _) => rgba_f(0, 0, 0, 0.0),
        };
        let danger_hover_alpha: f32 = if is_dark { 0.26 } else { 0.18 };
        let text = col(pal.text_primary, if is_dark { 0.99 } else { 0.98 });
        let hint = if frosted.is_some() {
            col(FrostedBody::secondary_ink(is_dark), 0.96)
        } else {
            col(pal.text_secondary, 0.92)
        };
        // Destructive ink is resolved against the surface it is painted on: the
        // idle row uses the plain menu material at 0.86 alpha, the hovered row the
        // composited danger tint at full alpha. Both polarities keep >= 4.5:1 while
        // the danger hue is preserved.
        let fill = frosted.map_or(pal.surface, |body| body.hardest_body(is_dark));
        let menu_fill = Rgba::from_rgb(fill.0, fill.1, fill.2);
        let danger_hover_fill = Rgba::from_rgb(pal.danger.0, pal.danger.1, pal.danger.2)
            .with_alpha((danger_hover_alpha * 255.0).round() as u8)
            .composite_over(menu_fill);
        let separator = match (frosted.is_some(), is_dark) {
            (true, true) => rgba_f(0xff, 0xff, 0xff, 0.16),
            (true, false) => rgba_f(0x00, 0x00, 0x00, 0.14),
            (false, _) => col(pal.sep_rgb, if transparent_glass_bg { 0.85 } else { 1.0 }),
        };
        Self {
            clear,
            hover,
            hover_edge,
            danger_hover: col(pal.danger, danger_hover_alpha),
            danger_hover_border: col(pal.danger_fg, if is_dark { 0.35 } else { 0.28 }),
            text,
            text_active: text,
            icon: col(pal.text_primary, if is_dark { 0.86 } else { 0.84 }),
            hint,
            hint_active: if frosted.is_some() { text } else { hint },
            chevron_open: if frosted.is_some() {
                text
            } else {
                col(pal.accent, 1.0)
            },
            danger_idle: col(danger_ink_on(menu_fill, pal.danger_fg, 0.86), 0.86),
            danger: col(danger_ink_on(danger_hover_fill, pal.danger_fg, 1.0), 1.0),
            separator,
            accent: col(pal.accent, 1.0),
            border: border.rgb,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_menu_entries_rt(
    rt: &ID2D1RenderTarget,
    fmts: &MenuTextFormats,
    entries: &[MenuEntry],
    row_rects: &[Option<RECT>],
    top_count: usize,
    top_content_h: i32,
    top_viewport_h: i32,
    divider_y: Option<i32>,
    is_dark: bool,
    acrylic: bool,
    transparent_glass_bg: bool,
    dpi: f32,
    width_dips: f32,
    height_dips: f32,
    border: BorderStyle,
    pointer_hover: Option<usize>,
    keyboard_focus: Option<usize>,
    open_submenu_idx: Option<usize>,
    scroll_y: i32,
    viewport_h: i32,
) -> windows::core::Result<()> {
    let MenuInks {
        clear: clear_col,
        hover: hover_col,
        hover_edge: hover_edge_col,
        danger_hover: danger_hover_col,
        danger_hover_border: danger_hover_border_col,
        text: text_col,
        text_active: text_active_col,
        icon: icon_col,
        hint: hint_col,
        hint_active: hint_active_col,
        chevron_open: chevron_open_col,
        danger_idle: danger_idle_col,
        danger: danger_col,
        separator: sep_col,
        accent: accent_col,
        border: border_rgb,
    } = MenuInks::resolve(is_dark, border, acrylic, transparent_glass_bg);

    // The original menu strokes the outline of its destructive row on the edge itself.
    let hover_edge = |pill| {
        if hover_edge_col.a > 0.0 {
            hover_edge_rect(pill)
        } else {
            pill
        }
    };

    let dpi = dpi.max(0.5);
    let inv_dpi = 1.0 / dpi;
    let (pad_x_px, pad_y_px, row_h_px, sep_h_px) = snapped_metrics_px(dpi);
    let pad_x_dips = (pad_x_px as f32) * inv_dpi;
    let row_h_dips = (row_h_px as f32) * inv_dpi;
    let scroll_dips = (scroll_y.max(0) as f32) * inv_dpi;
    let viewport_h_dips = (viewport_h.max(1) as f32) * inv_dpi;
    let top_viewport_h_dips = (top_viewport_h.max(0) as f32) * inv_dpi;
    let split = top_count.min(entries.len());

    unsafe {
        if !transparent_glass_bg {
            rt.Clear(Some(&clear_col));
        }

        let hover_br = rt.CreateSolidColorBrush(&hover_col, None)?;
        let danger_hover_br = rt.CreateSolidColorBrush(&danger_hover_col, None)?;
        let danger_hover_border_br = rt.CreateSolidColorBrush(&danger_hover_border_col, None)?;
        let hover_edge_br = rt.CreateSolidColorBrush(&hover_edge_col, None)?;
        let text_br = rt.CreateSolidColorBrush(&text_col, None)?;
        let text_active_br = rt.CreateSolidColorBrush(&text_active_col, None)?;
        let chevron_open_br = rt.CreateSolidColorBrush(&chevron_open_col, None)?;
        let hint_active_br = rt.CreateSolidColorBrush(&hint_active_col, None)?;
        let icon_br = rt.CreateSolidColorBrush(&icon_col, None)?;
        let hint_br = rt.CreateSolidColorBrush(&hint_col, None)?;
        let danger_br = rt.CreateSolidColorBrush(&danger_col, None)?;
        let danger_idle_br = rt.CreateSolidColorBrush(&danger_idle_col, None)?;
        let sep_br = rt.CreateSolidColorBrush(&sep_col, None)?;
        let accent_br = rt.CreateSolidColorBrush(&accent_col, None)?;

        let draw_section = |range: std::ops::Range<usize>,
                            section_scroll_dips: f32,
                            clip_top_dips: f32,
                            clip_bottom_dips: f32,
                            initial_y_px: i32| {
            let clip = D2D_RECT_F {
                left: 0.0,
                top: clip_top_dips,
                right: width_dips,
                bottom: clip_bottom_dips,
            };
            rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            let mut y_px = initial_y_px;
            for idx in range {
                let entry = &entries[idx];
                match entry {
                    MenuEntry::Item {
                        icon,
                        image,
                        label,
                        shortcut,
                        destructive,
                        ..
                    } => {
                        let (left, top_content, right, bottom_content) =
                            if let Some(rc) = row_rects.get(idx).copied().flatten() {
                                y_px = rc.bottom;
                                let l = (rc.left as f32) * inv_dpi;
                                let r = (width_dips - pad_x_dips).max(l);
                                (
                                    l,
                                    (rc.top as f32) * inv_dpi,
                                    r,
                                    (rc.bottom as f32) * inv_dpi,
                                )
                            } else {
                                let t = (y_px as f32) * inv_dpi;
                                y_px += row_h_px;
                                let r = (width_dips - pad_x_dips).max(pad_x_dips);
                                (pad_x_dips, t, r, t + row_h_dips)
                            };
                        let Some((top, bottom)) = visible_row_bounds_dips(
                            top_content,
                            bottom_content,
                            section_scroll_dips,
                            clip_bottom_dips,
                        ) else {
                            continue;
                        };
                        if bottom <= clip_top_dips {
                            continue;
                        }
                        let (hovered, keyboard_focused) =
                            menu_row_emphasis(idx, pointer_hover, keyboard_focus);
                        if hovered {
                            let rr = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left,
                                    top,
                                    right,
                                    bottom,
                                },
                                radiusX: 7.0,
                                radiusY: 7.0,
                            };
                            rt.FillRoundedRectangle(
                                &rr,
                                if *destructive {
                                    &danger_hover_br
                                } else {
                                    &hover_br
                                },
                            );
                            rt.DrawRoundedRectangle(
                                &hover_edge(rr),
                                if *destructive {
                                    &danger_hover_border_br
                                } else {
                                    &hover_edge_br
                                },
                                1.0,
                                None,
                            );
                            if keyboard_focused {
                                rt.DrawRoundedRectangle(&rr, &accent_br, 2.0, None);
                            }
                        }

                        let active_danger = *destructive && hovered;
                        let glyph_brush = if active_danger {
                            &danger_br
                        } else if *destructive {
                            &danger_idle_br
                        } else if hovered {
                            &text_active_br
                        } else {
                            &icon_br
                        };
                        let rtl = crate::direction::direction().is_rtl();
                        if let Some(image) = image.as_ref().filter(|img| img.is_usable()) {
                            draw_menu_item_image(
                                rt,
                                image,
                                if rtl { right - 30.0 } else { left },
                                top,
                                bottom,
                                dpi,
                            );
                        } else {
                            let inline = if rtl {
                                (right - 30.0, right - 6.0)
                            } else {
                                (left + 6.0, left + 30.0)
                            };
                            draw_menu_icon_glyph(rt, fmts, *icon, inline, top, bottom, glyph_brush);
                        }

                        let label_w: Vec<u16> = label.encode_utf16().collect();
                        let (text_left, text_right) = if rtl {
                            (left + 10.0, (right - 36.0).max(left + 10.0))
                        } else {
                            (left + 36.0, (right - 10.0).max(left + 36.0))
                        };
                        let text_rect = D2D_RECT_F {
                            left: text_left,
                            top,
                            right: text_right,
                            bottom,
                        };
                        let shortcut_width =
                            shortcut.as_deref().filter(|sc| !sc.is_empty()).map(|sc| {
                                measure_text_width_dwrite(&fmts.dwrite, &fmts.hint_fmt, sc)
                                    .unwrap_or_else(|| {
                                        estimate_text_width_dips(
                                            sc,
                                            fonts::scaled_role_size(TypeRole::Metadata),
                                        )
                                    })
                            });
                        let label_rect = match shortcut_width {
                            Some(sc_w) if rtl => D2D_RECT_F {
                                left: (text_rect.left + sc_w + MENU_LABEL_SHORTCUT_GAP_DIPS)
                                    .min(text_rect.right),
                                right: text_rect.right,
                                ..text_rect
                            },
                            Some(sc_w) => D2D_RECT_F {
                                right: (text_rect.right - sc_w - MENU_LABEL_SHORTCUT_GAP_DIPS)
                                    .max(text_rect.left + 20.0)
                                    .min(text_rect.right),
                                ..text_rect
                            },
                            None => text_rect,
                        };
                        rt.DrawText(
                            &label_w,
                            &fmts.text_fmt,
                            &label_rect,
                            if active_danger {
                                &danger_br
                            } else if *destructive {
                                &danger_idle_br
                            } else if hovered {
                                &text_active_br
                            } else {
                                &text_br
                            },
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );

                        if let Some(sc) = shortcut {
                            let sc_w: Vec<u16> = sc.encode_utf16().collect();
                            rt.DrawText(
                                &sc_w,
                                &fmts.hint_fmt,
                                &text_rect,
                                if hovered { &hint_active_br } else { &hint_br },
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                    }
                    MenuEntry::Submenu { icon, label, .. } => {
                        let (left, top_content, right, bottom_content) =
                            if let Some(rc) = row_rects.get(idx).copied().flatten() {
                                y_px = rc.bottom;
                                let l = (rc.left as f32) * inv_dpi;
                                let r = (width_dips - pad_x_dips).max(l);
                                (
                                    l,
                                    (rc.top as f32) * inv_dpi,
                                    r,
                                    (rc.bottom as f32) * inv_dpi,
                                )
                            } else {
                                let t = (y_px as f32) * inv_dpi;
                                y_px += row_h_px;
                                let r = (width_dips - pad_x_dips).max(pad_x_dips);
                                (pad_x_dips, t, r, t + row_h_dips)
                            };
                        let Some((top, bottom)) = visible_row_bounds_dips(
                            top_content,
                            bottom_content,
                            section_scroll_dips,
                            clip_bottom_dips,
                        ) else {
                            continue;
                        };
                        if bottom <= clip_top_dips {
                            continue;
                        }
                        let (highlighted, keyboard_focused) =
                            menu_row_emphasis(idx, pointer_hover, keyboard_focus);
                        let active = highlighted || open_submenu_idx == Some(idx);
                        if active {
                            let rr = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left,
                                    top,
                                    right,
                                    bottom,
                                },
                                radiusX: 7.0,
                                radiusY: 7.0,
                            };
                            rt.FillRoundedRectangle(&rr, &hover_br);
                            rt.DrawRoundedRectangle(&hover_edge(rr), &hover_edge_br, 1.0, None);
                            if keyboard_focused {
                                rt.DrawRoundedRectangle(&rr, &accent_br, 2.0, None);
                            }
                        }

                        let rtl = crate::direction::direction().is_rtl();
                        let inline = if rtl {
                            (right - 30.0, right - 6.0)
                        } else {
                            (left + 6.0, left + 30.0)
                        };
                        draw_menu_icon_glyph(
                            rt,
                            fmts,
                            *icon,
                            inline,
                            top,
                            bottom,
                            if active { &text_active_br } else { &icon_br },
                        );

                        let label_w: Vec<u16> = label.encode_utf16().collect();
                        let (text_left, text_right) = if rtl {
                            (left + 24.0, (right - 36.0).max(left + 24.0))
                        } else {
                            (left + 36.0, (right - 24.0).max(left + 36.0))
                        };
                        let text_rect = D2D_RECT_F {
                            left: text_left,
                            top,
                            right: text_right,
                            bottom,
                        };
                        rt.DrawText(
                            &label_w,
                            &fmts.text_fmt,
                            &text_rect,
                            if active { &text_active_br } else { &text_br },
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );

                        let chevron = crate::direction::glyph("\u{E76C}");
                        let chev_w: Vec<u16> = chevron.encode_utf16().collect();
                        let (chev_left, chev_right) = if rtl {
                            (left + 8.0, (left + 24.0).max(left))
                        } else {
                            ((right - 24.0).max(left), (right - 8.0).max(left))
                        };
                        rt.DrawText(
                            &chev_w,
                            &fmts.chevron_fmt,
                            &D2D_RECT_F {
                                left: chev_left,
                                top,
                                right: chev_right,
                                bottom,
                            },
                            if open_submenu_idx == Some(idx) {
                                &chevron_open_br
                            } else if active {
                                &hint_active_br
                            } else {
                                &hint_br
                            },
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                    MenuEntry::Separator => {
                        let sy = ((y_px as f32 + sep_h_px as f32 * 0.5).floor() + 0.5) * inv_dpi
                            - section_scroll_dips;
                        y_px += sep_h_px;
                        if sy < clip_top_dips || sy >= clip_bottom_dips {
                            continue;
                        }
                        rt.DrawLine(
                            Vector2 {
                                X: pad_x_dips + 8.0,
                                Y: sy,
                            },
                            Vector2 {
                                X: (width_dips - pad_x_dips - 8.0).max(pad_x_dips + 8.0),
                                Y: sy,
                            },
                            &sep_br,
                            inv_dpi,
                            None,
                        );
                    }
                }
            }

            rt.PopAxisAlignedClip();
        };

        // 1. Scrollable top section.
        let top_clip_bottom = height_dips.min(top_viewport_h_dips);
        draw_section(0..split, scroll_dips, 0.0, top_clip_bottom, pad_y_px);

        // 2. Scrollbar thumb strictly inside the scrollable top region.
        let effective_top_content_h = top_content_h.max(top_viewport_h);
        if effective_top_content_h > top_viewport_h && top_viewport_h > 0 {
            let track_h = (top_viewport_h_dips - 12.0).max(1.0);
            let thumb_h = (track_h * top_viewport_h as f32 / effective_top_content_h as f32)
                .clamp(12.0_f32.min(track_h), track_h);
            let offset = (scroll_y as f32 / (effective_top_content_h - top_viewport_h) as f32)
                .clamp(0.0, 1.0);
            let top = 6.0 + (track_h - thumb_h) * offset;
            let thumb = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: width_dips - 5.0,
                    top,
                    right: width_dips - 2.0,
                    bottom: top + thumb_h,
                },
                radiusX: 1.5,
                radiusY: 1.5,
            };
            rt.FillRoundedRectangle(&thumb, &hint_br);
        }

        // 3. Fixed divider and non-scrolling bottom footer section (when present).
        if let Some(dy) = divider_y {
            let sy = ((dy as f32 + sep_h_px as f32 * 0.5).floor() + 0.5) * inv_dpi;
            rt.DrawLine(
                Vector2 {
                    X: pad_x_dips + 8.0,
                    Y: sy,
                },
                Vector2 {
                    X: (width_dips - pad_x_dips - 8.0).max(pad_x_dips + 8.0),
                    Y: sy,
                },
                &sep_br,
                inv_dpi,
                None,
            );
            if split < entries.len() {
                draw_section(
                    split..entries.len(),
                    0.0,
                    top_clip_bottom,
                    height_dips.min(viewport_h_dips),
                    dy + sep_h_px,
                );
            }
        }

        // Draw a crisp rounded outline matching Win11 `DWMWCP_ROUND` (8 DIP radius):
        // - Always in non-Glass mode (Solid/TrueBlack/fallback) when `width_dips > 0`.
        // - In Glass mode whenever `edge_glow <= 0.01` (e.g. OLED glow reduction disabled
        //   the optical glass rim) OR the user configured a border thicker than 1 DIP.
        let draw_border = border.width_dips > 0.0
            && (!transparent_glass_bg
                || border.glass_config.edge_glow <= 0.01
                || border.width_dips > 1.0);
        if draw_border {
            let stroke_alpha = if transparent_glass_bg {
                if border.width_dips > 1.0 { 0.92 } else { 0.72 }
            } else {
                1.0
            };
            let stroke_col = rgba_f(border_rgb.0, border_rgb.1, border_rgb.2, stroke_alpha);
            let stroke_br = rt.CreateSolidColorBrush(&stroke_col, None)?;
            let inset = border.width_dips * 0.5;
            let radius = (8.0 - inset).max(1.0);
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: inset,
                    top: inset,
                    right: (width_dips - inset).max(inset),
                    bottom: (height_dips - inset).max(inset),
                },
                radiusX: radius,
                radiusY: radius,
            };
            rt.DrawRoundedRectangle(&rr, &stroke_br, border.width_dips, None);
        }
        Ok(())
    }
}
