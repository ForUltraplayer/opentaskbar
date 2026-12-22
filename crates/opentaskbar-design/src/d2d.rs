//! Small error-path helpers shared by the Direct2D/DirectComposition drawing code.
//!
//! These keep a drawing surface from being left locked in its drawing state, and
//! keep a device-context transform from leaking after an early `?` return.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]

/// Runs `draw` and **always** calls `end` (the surface's `EndDraw`) before
/// propagating either error. This mirrors `dock/dcomp.rs::draw_surface`: a
/// failed brush creation inside `BeginDraw`/`EndDraw` must not leave a
/// `CompositionDrawingSurface` locked, which would make every later repaint
/// fail and freeze the glass layer.
pub fn with_surface_draw<R, E>(
    draw: impl FnOnce() -> Result<R, E>,
    end: impl FnOnce() -> Result<(), E>,
) -> Result<R, E> {
    let draw_res = draw();
    // EndDraw is unconditional and happens before any error is propagated.
    let end_res = end();
    match draw_res {
        Ok(value) => end_res.map(|()| value),
        // The draw error is the primary cause; a concurrent EndDraw error is
        // still reported when the draw itself succeeded.
        Err(err) => Err(err),
    }
}

/// Restores a saved device-context transform when it goes out of scope,
/// including on early `?` returns. The setter is a closure so this works with
/// both `ID2D1DeviceContext` and lightweight test doubles.
pub struct TransformGuard<'a, T, S: Fn(&T)> {
    previous: &'a T,
    set: S,
}

impl<'a, T, S: Fn(&T)> TransformGuard<'a, T, S> {
    pub fn new(previous: &'a T, set: S) -> Self {
        Self { previous, set }
    }
}

impl<T, S: Fn(&T)> Drop for TransformGuard<'_, T, S> {
    fn drop(&mut self) {
        (self.set)(self.previous);
    }
}

/// RAM budget of the per-flyout premultiplied icon `ID2D1Bitmap` cache. 8 MiB holds
/// every icon bitmap of an open flyout; the LRU evicts beyond it so a long-lived UI
/// thread's icon cache cannot grow with browsing history. (Album covers keep their
/// own, larger budget: see `COVER_CACHE_LIMIT`.)
pub const D2D_BITMAP_CACHE_LIMIT: usize = 8 * 1024 * 1024;

/// `true` when a bitmap of `entry_bytes` may be cached on top of `cached_bytes`
/// within `limit`. An entry larger than the whole budget is drawn but never cached.
pub const fn d2d_bitmap_cache_entry_fits(
    cached_bytes: usize,
    entry_bytes: usize,
    limit: usize,
) -> bool {
    entry_bytes <= limit && cached_bytes.saturating_add(entry_bytes) <= limit
}

/// Converts a design `Rgb` + alpha into the normalized Direct2D colour used by
/// every dock popup/renderer. Keeps the conversion math in one place instead of
/// five near-identical local helpers.
#[cfg(windows)]
pub fn d2d_color(
    rgb: super::Rgb,
    alpha: f32,
) -> windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F {
    d2d_color_channels(rgb.0, rgb.1, rgb.2, alpha)
}

#[cfg(windows)]
pub fn d2d_color_channels(
    r: u8,
    g: u8,
    b: u8,
    alpha: f32,
) -> windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F {
    windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: alpha.clamp(0.0, 1.0),
    }
}

#[cfg(windows)]
pub use dc_renderer::{
    D2dIconBitmapCache, DcD2d, DibBuffer, TextAlign, d2d_rect, paint_buffered_d2d, paint_dib_d2d,
    release_thread_resources, release_transient_covers, render_offscreen_d2d,
};

#[cfg(windows)]
mod dc_renderer {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};

    use windows::Win32::Foundation::RECT as WinRect;
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
        D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_CUSTOM,
        D2D1_DASH_STYLE_SOLID, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
        D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_LINE_JOIN_ROUND,
        D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
        D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
        D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Bitmap, ID2D1DCRenderTarget,
        ID2D1Factory, ID2D1Factory1, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    };
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
        DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
        DWRITE_FONT_WEIGHT_NORMAL, DWRITE_MEASURING_MODE_NATURAL,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_METRICS,
        DWRITE_TEXT_RANGE, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
        DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory,
        IDWriteFactory, IDWriteTextFormat, IDWriteTypography,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Gdi::HDC as WinHdc;
    use windows::core::{HSTRING, Interface};
    use windows_numerics::Vector2;
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CreateCompatibleDC,
        CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, EndPaint, PAINTSTRUCT, SRCCOPY,
        SelectObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;

    use crate::spatial_glass::DCompForeground;
    use crate::{fonts, icons};

    #[inline]
    pub fn d2d_rect(l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F {
        D2D_RECT_F {
            left: l,
            top: t,
            right: r,
            bottom: b,
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum TextAlign {
        /// Physical left edge, independent of the UI direction.
        Left,
        Center,
        /// Physical right edge, independent of the UI direction.
        Right,
        /// Inline start: left in LTR, right in RTL.
        Start,
        /// Inline end: right in LTR, left in RTL.
        End,
    }

    impl TextAlign {
        const fn code(self) -> u8 {
            match self {
                Self::Left => 0,
                Self::Center => 1,
                Self::Right => 2,
                Self::Start => 3,
                Self::End => 4,
            }
        }

        /// DirectWrite alignment for this request in `direction`.
        ///
        /// `LEADING`/`TRAILING` follow the format's reading direction, so
        /// `Start`/`End` map onto them directly while physical `Left`/`Right`
        /// swap in RTL.
        const fn dwrite(
            self,
            rtl: bool,
        ) -> windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT {
            use windows::Win32::Graphics::DirectWrite::{
                DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            };
            match (self, rtl) {
                (Self::Center, _) => DWRITE_TEXT_ALIGNMENT_CENTER,
                (Self::Start, _) | (Self::Left, false) | (Self::Right, true) => {
                    DWRITE_TEXT_ALIGNMENT_LEADING
                }
                (Self::End, _) | (Self::Right, false) | (Self::Left, true) => {
                    DWRITE_TEXT_ALIGNMENT_TRAILING
                }
            }
        }
    }

    static NEXT_TARGET_GEN: AtomicU64 = AtomicU64::new(1);

    type FormatKey = (
        bool,
        u16,
        u16,
        u8,
        std::borrow::Cow<'static, str>,
        &'static str,
    );

    fn wide_text<'a>(text: &str, scratch: &'a mut [u16]) -> std::borrow::Cow<'a, [u16]> {
        // UTF-8 byte length bounds the number of UTF-16 code units.
        if text.len() > scratch.len() {
            return std::borrow::Cow::Owned(text.encode_utf16().collect());
        }
        let mut len = 0;
        for unit in text.encode_utf16() {
            scratch[len] = unit;
            len += 1;
        }
        std::borrow::Cow::Borrowed(&scratch[..len])
    }

    /// Thread-local Direct2D + DirectWrite renderer bound to a 32-bit DIB section.
    ///
    /// Shared across dock flyouts, live thumbnail previews, and the window picker so
    /// every popup gets cached DirectWrite formats, tabular numerals, and antialiased
    /// primitives without duplicating GDI/DIB/D2D setup.
    pub struct DcD2d {
        // Declared in reverse dependency order (bitmaps/formats/typography -> render target ->
        // DirectWrite/Direct2D factories) so child COM objects drop before their owning factories.
        /// Album-cover bitmaps keyed by path: `(LRU clock, bitmap, byte size)`.
        /// Failed loads stay cached as `(clock, None, 0)` to skip re-reading disk.
        covers: HashMap<String, (u64, Option<ID2D1Bitmap>, usize)>,
        cover_bytes: usize,
        cover_clock: u64,
        formats: fonts::TextCache<FormatKey, IDWriteTextFormat, 96>,
        tabular: Option<IDWriteTypography>,
        target: ID2D1DCRenderTarget,
        target_generation: u64,
        dwrite: IDWriteFactory,
        _factory: ID2D1Factory1,
    }

    thread_local! {
        static DC_D2D: RefCell<Option<DcD2d>> = const { RefCell::new(None) };
        #[cfg(feature = "testing")]
        static UPLOADS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
        #[cfg(feature = "testing")]
        static PRESENTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    impl DcD2d {
        pub fn create() -> Option<Self> {
            unsafe {
                let factory: ID2D1Factory1 =
                    D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
                let dwrite: IDWriteFactory =
                    DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
                let props = D2D1_RENDER_TARGET_PROPERTIES {
                    r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    usage: D2D1_RENDER_TARGET_USAGE_NONE,
                    minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
                };
                let target = factory.CreateDCRenderTarget(&props).ok()?;
                target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                let tabular = dwrite.CreateTypography().ok().inspect(|typo| {
                    let _ = typo.AddFontFeature(DWRITE_FONT_FEATURE {
                        nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                        parameter: 1,
                    });
                });
                let target_generation = NEXT_TARGET_GEN.fetch_add(1, Ordering::Relaxed);
                Some(Self {
                    _factory: factory,
                    dwrite,
                    target,
                    target_generation,
                    tabular,
                    formats: fonts::TextCache::default(),
                    covers: HashMap::new(),
                    cover_bytes: 0,
                    cover_clock: 0,
                })
            }
        }

        pub fn factory(&self) -> &ID2D1Factory1 {
            &self._factory
        }

        pub fn target(&self) -> &ID2D1DCRenderTarget {
            &self.target
        }

        /// Monotonic generation of the active `ID2D1DCRenderTarget`. Callers caching
        /// target-bound `ID2D1Bitmap`s clear their cache whenever this changes.
        pub fn target_generation(&self) -> u64 {
            self.target_generation
        }

        pub fn clear(&self, color: D2D1_COLOR_F) {
            unsafe {
                self.target.Clear(Some(&color));
            }
        }

        fn brush(&self, color: D2D1_COLOR_F) -> Option<ID2D1SolidColorBrush> {
            unsafe { self.target.CreateSolidColorBrush(&color, None).ok() }
        }

        fn text_format(
            &mut self,
            fluent: bool,
            size_px: f32,
            weight: DWRITE_FONT_WEIGHT,
            align: TextAlign,
        ) -> Option<IDWriteTextFormat> {
            self.text_format_with_family(fluent, None, size_px, weight, align)
        }

        /// Shared cache/setup behind [`Self::text_format`]. `family_override` forces an
        /// explicit font family (e.g. a monospace face) while every other property
        /// (`fluent` sizing, weight, alignment, trimming) is unchanged.
        fn text_format_with_family(
            &mut self,
            fluent: bool,
            family_override: Option<&'static str>,
            size_px: f32,
            weight: DWRITE_FONT_WEIGHT,
            align: TextAlign,
        ) -> Option<IDWriteTextFormat> {
            let eff_size = if fluent {
                size_px.max(9.0)
            } else {
                fonts::scaled_size(size_px).max(9.0)
            };
            let family: std::borrow::Cow<'static, str> = match family_override {
                Some(family) => std::borrow::Cow::Borrowed(family),
                None if fluent => std::borrow::Cow::Borrowed(icons::icon_font_family()),
                None => fonts::resolved_family(weight.0 as u16),
            };
            let locale = if fluent {
                "en-US"
            } else {
                opentaskbar_core::i18n::language()
            };
            let key = (
                fluent,
                (eff_size * 2.0).round() as u16,
                weight.0 as u16,
                align.code(),
                family.clone(),
                locale,
            );
            if let Some(fmt) = self.formats.get_mut(&key) {
                return Some(fmt.clone());
            }
            let rtl = opentaskbar_core::i18n::direction_for(locale).is_rtl();
            unsafe {
                let fmt = self
                    .dwrite
                    .CreateTextFormat(
                        &HSTRING::from(family.as_ref()),
                        None,
                        weight,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        eff_size,
                        &HSTRING::from(locale),
                    )
                    .ok()?;
                let _ = fmt.SetTextAlignment(align.dwrite(rtl));
                let _ = fmt.SetReadingDirection(if rtl {
                    windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
                } else {
                    windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
                });
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                let sign = self.dwrite.CreateEllipsisTrimmingSign(&fmt).ok();
                let _ = fmt.SetTrimming(&trimming, sign.as_ref());
                self.formats.insert(key, fmt.clone());
                Some(fmt)
            }
        }

        pub fn fill_rect(&self, l: f32, t: f32, r: f32, b: f32, color: D2D1_COLOR_F) {
            if r <= l || b <= t {
                return;
            }
            if let Some(brush) = self.brush(color) {
                let rect = d2d_rect(l, t, r, b);
                unsafe {
                    self.target.FillRectangle(&rect, &brush);
                }
            }
        }

        pub fn fill_rrect(&self, l: f32, t: f32, r: f32, b: f32, rad: f32, color: D2D1_COLOR_F) {
            if r <= l || b <= t {
                return;
            }
            if let Some(brush) = self.brush(color) {
                let rr = D2D1_ROUNDED_RECT {
                    rect: d2d_rect(l, t, r, b),
                    radiusX: rad,
                    radiusY: rad,
                };
                unsafe {
                    self.target.FillRoundedRectangle(&rr, &brush);
                }
            }
        }

        #[allow(clippy::too_many_arguments)]
        pub fn stroke_rrect(
            &self,
            l: f32,
            t: f32,
            r: f32,
            b: f32,
            rad: f32,
            color: D2D1_COLOR_F,
            stroke_w: f32,
        ) {
            if stroke_w <= 0.0 || r <= l || b <= t {
                return;
            }
            if let Some(brush) = self.brush(color) {
                let inset = stroke_w * 0.5;
                let rr = D2D1_ROUNDED_RECT {
                    rect: d2d_rect(l + inset, t + inset, r - inset, b - inset),
                    radiusX: (rad - inset).max(0.0),
                    radiusY: (rad - inset).max(0.0),
                };
                unsafe {
                    self.target
                        .DrawRoundedRectangle(&rr, &brush, stroke_w, None);
                }
            }
        }

        /// Strokes a dashed rounded rectangle using a custom `[4, 3]` dash pattern.
        ///
        /// Falls back to a solid stroke when the stroke style cannot be created so
        /// the outline never silently disappears.
        #[allow(clippy::too_many_arguments)]
        pub fn stroke_dashed_rrect(
            &self,
            l: f32,
            t: f32,
            r: f32,
            b: f32,
            rad: f32,
            color: D2D1_COLOR_F,
            width: f32,
        ) {
            if width <= 0.0 || r <= l || b <= t {
                return;
            }
            let Some(brush) = self.brush(color) else {
                return;
            };
            let inset = width * 0.5;
            let rr = D2D1_ROUNDED_RECT {
                rect: d2d_rect(l + inset, t + inset, r - inset, b - inset),
                radiusX: (rad - inset).max(0.0),
                radiusY: (rad - inset).max(0.0),
            };
            let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
                dashStyle: D2D1_DASH_STYLE_CUSTOM,
                ..Default::default()
            };
            let dashes = [4.0f32, 3.0];
            let stroke_style = self
                ._factory
                .cast::<ID2D1Factory>()
                .ok()
                .and_then(|factory| {
                    // SAFETY: `factory` is the live factory that owns this render target.
                    unsafe {
                        factory
                            .CreateStrokeStyle(&stroke_props, Some(&dashes[..]))
                            .ok()
                    }
                });
            unsafe {
                self.target
                    .DrawRoundedRectangle(&rr, &brush, width, stroke_style.as_ref());
            }
        }

        #[allow(clippy::too_many_arguments)]
        pub fn fill_rrect_bordered(
            &self,
            l: f32,
            t: f32,
            r: f32,
            b: f32,
            rad: f32,
            fill: D2D1_COLOR_F,
            border: D2D1_COLOR_F,
            stroke_w: f32,
        ) {
            self.fill_rrect(l, t, r, b, rad, fill);
            self.stroke_rrect(l, t, r, b, rad, border, stroke_w);
        }

        pub fn fill_circle(&self, cx: f32, cy: f32, rad: f32, color: D2D1_COLOR_F) {
            if rad <= 0.0 {
                return;
            }
            if let Some(brush) = self.brush(color) {
                let ell = D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy },
                    radiusX: rad,
                    radiusY: rad,
                };
                unsafe {
                    self.target.FillEllipse(&ell, &brush);
                }
            }
        }

        pub fn stroke_circle(
            &self,
            cx: f32,
            cy: f32,
            rad: f32,
            color: D2D1_COLOR_F,
            stroke_w: f32,
        ) {
            if rad <= 0.0 || stroke_w <= 0.0 {
                return;
            }
            if let Some(brush) = self.brush(color) {
                let ell = D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy },
                    radiusX: rad,
                    radiusY: rad,
                };
                unsafe {
                    self.target.DrawEllipse(&ell, &brush, stroke_w, None);
                }
            }
        }

        pub fn draw_line(
            &self,
            x0: f32,
            y0: f32,
            x1: f32,
            y1: f32,
            color: D2D1_COLOR_F,
            stroke_w: f32,
        ) {
            if let Some(brush) = self.brush(color) {
                unsafe {
                    self.target.DrawLine(
                        Vector2 { X: x0, Y: y0 },
                        Vector2 { X: x1, Y: y1 },
                        &brush,
                        stroke_w,
                        None,
                    );
                }
            }
        }

        #[allow(clippy::too_many_arguments)]
        pub fn draw_text(
            &mut self,
            text: &str,
            rect: D2D_RECT_F,
            size_px: f32,
            weight: DWRITE_FONT_WEIGHT,
            align: TextAlign,
            color: D2D1_COLOR_F,
            tabular: bool,
        ) {
            if text.is_empty() || rect.right <= rect.left || rect.bottom <= rect.top {
                return;
            }
            let Some(fmt) = self.text_format(false, size_px, weight, align) else {
                return;
            };
            let Some(brush) = self.brush(color) else {
                return;
            };
            let mut scratch = [0; 96];
            let wtxt = wide_text(text, &mut scratch);
            unsafe {
                if let Ok(layout) = self.dwrite.CreateTextLayout(
                    &wtxt,
                    &fmt,
                    (rect.right - rect.left).max(1.0),
                    (rect.bottom - rect.top).max(1.0),
                ) {
                    if tabular && let Some(typo) = &self.tabular {
                        let _ = layout.SetTypography(
                            typo,
                            DWRITE_TEXT_RANGE {
                                startPosition: 0,
                                length: wtxt.len() as u32,
                            },
                        );
                    }
                    self.target.DrawTextLayout(
                        Vector2 {
                            X: rect.left,
                            Y: rect.top,
                        },
                        &layout,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
        }

        /// Draws single-line, ellipsized monospace text (`Consolas`) inside `rect`,
        /// matching [`Self::draw_text`] geometry and trimming.
        #[allow(clippy::too_many_arguments)]
        pub fn draw_mono_text(
            &mut self,
            text: &str,
            rect: D2D_RECT_F,
            size_px: f32,
            weight: DWRITE_FONT_WEIGHT,
            align: TextAlign,
            color: D2D1_COLOR_F,
        ) {
            if text.is_empty() || rect.right <= rect.left || rect.bottom <= rect.top {
                return;
            }
            let Some(fmt) =
                self.text_format_with_family(false, Some("Consolas"), size_px, weight, align)
            else {
                return;
            };
            let Some(brush) = self.brush(color) else {
                return;
            };
            let mut scratch = [0; 96];
            let wtxt = wide_text(text, &mut scratch);
            unsafe {
                if let Ok(layout) = self.dwrite.CreateTextLayout(
                    &wtxt,
                    &fmt,
                    (rect.right - rect.left).max(1.0),
                    (rect.bottom - rect.top).max(1.0),
                ) {
                    self.target.DrawTextLayout(
                        Vector2 {
                            X: rect.left,
                            Y: rect.top,
                        },
                        &layout,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
        }

        /// Draws multi-line wrapped text top-aligned inside `rect`, matching
        /// `note_height_px` and `paragraph_height_px` so wrapped notes never
        /// collapse into a single vertically centered ellipsized line.
        #[allow(clippy::too_many_arguments)]
        pub fn draw_wrapped_text(
            &mut self,
            text: &str,
            rect: D2D_RECT_F,
            size_px: f32,
            weight: DWRITE_FONT_WEIGHT,
            align: TextAlign,
            color: D2D1_COLOR_F,
        ) {
            if text.is_empty() || rect.right <= rect.left || rect.bottom <= rect.top {
                return;
            }
            let Some(fmt) = self.text_format(false, size_px, weight, align) else {
                return;
            };
            let Some(brush) = self.brush(color) else {
                return;
            };
            let mut scratch = [0; 96];
            let wtxt = wide_text(text, &mut scratch);
            // SAFETY: `dwrite`, `fmt`, `target` and `brush` are valid COM objects owned by `self`.
            unsafe {
                if let Ok(layout) = self.dwrite.CreateTextLayout(
                    &wtxt,
                    &fmt,
                    (rect.right - rect.left).max(1.0),
                    (rect.bottom - rect.top).max(1.0),
                ) {
                    let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
                    let _ = layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                    self.target.DrawTextLayout(
                        Vector2 {
                            X: rect.left,
                            Y: rect.top,
                        },
                        &layout,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
        }

        /// Measures single-line advance width in physical pixels using DirectWrite
        /// font metrics rather than character-count heuristics.
        pub fn measure_text_width(
            &mut self,
            text: &str,
            size_px: f32,
            weight: DWRITE_FONT_WEIGHT,
            tabular: bool,
        ) -> f32 {
            if text.is_empty() {
                return 0.0;
            }
            let Some(fmt) = self.text_format(false, size_px, weight, TextAlign::Left) else {
                return 0.0;
            };
            let mut scratch = [0; 96];
            let wtxt = wide_text(text, &mut scratch);
            // SAFETY: `dwrite` and `fmt` are valid COM interfaces owned by `self`.
            unsafe {
                if let Ok(layout) = self.dwrite.CreateTextLayout(&wtxt, &fmt, 4096.0, 256.0) {
                    if tabular && let Some(typo) = &self.tabular {
                        let _ = layout.SetTypography(
                            typo,
                            DWRITE_TEXT_RANGE {
                                startPosition: 0,
                                length: wtxt.len() as u32,
                            },
                        );
                    }
                    let mut metrics = DWRITE_TEXT_METRICS::default();
                    if layout.GetMetrics(&mut metrics).is_ok() {
                        return metrics.widthIncludingTrailingWhitespace.max(metrics.width);
                    }
                }
            }
            0.0
        }

        pub fn draw_glyph(
            &mut self,
            glyph: char,
            rect: D2D_RECT_F,
            size_px: f32,
            color: D2D1_COLOR_F,
        ) {
            let Some(fmt) =
                self.text_format(true, size_px, DWRITE_FONT_WEIGHT_NORMAL, TextAlign::Center)
            else {
                return;
            };
            let Some(brush) = self.brush(color) else {
                return;
            };
            let mut buf = [0u16; 2];
            let encoded = glyph.encode_utf16(&mut buf);
            unsafe {
                self.target.DrawText(
                    encoded,
                    &fmt,
                    &rect,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        /// Paints a 24x24 vector brand logo path inside `rect` using the live D2D render target.
        pub fn draw_brand_path(
            &mut self,
            data: &str,
            rect: D2D_RECT_F,
            color: (u8, u8, u8),
            alpha: f32,
        ) -> bool {
            // SAFETY: `_factory` and `target` are live Direct2D objects on this thread.
            unsafe {
                crate::brand_paths::draw_path_data_logo(
                    &self._factory,
                    &self.target,
                    data,
                    rect,
                    color,
                    alpha,
                )
                .is_ok()
            }
        }

        /// Creates a rounded cap/join stroke style, optionally with a custom dash pattern.
        pub fn create_stroke_style(
            &self,
            round_caps: bool,
            dashes: Option<&[f32]>,
        ) -> Option<ID2D1StrokeStyle> {
            let cap = if round_caps {
                D2D1_CAP_STYLE_ROUND
            } else {
                D2D1_CAP_STYLE_FLAT
            };
            let props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: cap,
                endCap: cap,
                dashCap: cap,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                dashStyle: if dashes.is_some() {
                    D2D1_DASH_STYLE_CUSTOM
                } else {
                    D2D1_DASH_STYLE_SOLID
                },
                ..Default::default()
            };
            let factory = self._factory.cast::<ID2D1Factory>().ok()?;
            unsafe { factory.CreateStrokeStyle(&props, dashes).ok() }
        }

        /// Paints a 24x24 outline SVG icon path with rounded caps/joins.
        pub fn draw_svg_stroke_24(
            &self,
            data: &str,
            rect: D2D_RECT_F,
            color: (u8, u8, u8),
            alpha: f32,
            stroke_width_24: f32,
        ) -> bool {
            let style = self.create_stroke_style(true, None);
            unsafe {
                crate::brand_paths::draw_path_data_stroke_24(
                    &self._factory,
                    &self.target,
                    data,
                    rect,
                    color,
                    alpha,
                    style.as_ref(),
                    stroke_width_24,
                )
                .is_ok()
            }
        }

        /// Paints a filled SVG icon path centered in `rect` from a square `view_box`.
        pub fn draw_svg_fill(
            &self,
            data: &str,
            view_box: f32,
            rect: D2D_RECT_F,
            color: (u8, u8, u8),
            alpha: f32,
        ) -> bool {
            unsafe {
                crate::brand_paths::draw_path_data_fill_viewbox(
                    &self._factory,
                    &self.target,
                    data,
                    view_box,
                    rect,
                    color,
                    alpha,
                )
                .is_ok()
            }
        }

        /// Draws a clockwise circular arc starting at `start_rad` (`-PI/2` = 12 o'clock).
        #[allow(clippy::too_many_arguments)]
        pub fn draw_ring_arc(
            &self,
            cx: f32,
            cy: f32,
            radius: f32,
            start_rad: f32,
            sweep_rad: f32,
            color: D2D1_COLOR_F,
            stroke_w: f32,
            round_caps: bool,
            dashes: Option<&[f32]>,
        ) {
            let style = self.create_stroke_style(round_caps, dashes);
            unsafe {
                let _ = crate::brand_paths::draw_circular_arc(
                    &self._factory,
                    &self.target,
                    cx,
                    cy,
                    radius,
                    start_rad,
                    sweep_rad,
                    color,
                    stroke_w,
                    style.as_ref(),
                );
            }
        }

        /// Draws a dashed line between two points using `dashes` (in multiples of `stroke_w`).
        #[allow(clippy::too_many_arguments)]
        pub fn draw_dashed_line(
            &self,
            x0: f32,
            y0: f32,
            x1: f32,
            y1: f32,
            color: D2D1_COLOR_F,
            stroke_w: f32,
            dashes: &[f32],
        ) {
            let Some(brush) = self.brush(color) else {
                return;
            };
            let style = self.create_stroke_style(false, Some(dashes));
            unsafe {
                self.target.DrawLine(
                    Vector2 { X: x0, Y: y0 },
                    Vector2 { X: x1, Y: y1 },
                    &brush,
                    stroke_w,
                    style.as_ref(),
                );
            }
        }

        fn create_premul_bitmap(&self, w: u32, h: u32, premul: &[u8]) -> Option<ID2D1Bitmap> {
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let bitmap = unsafe {
                self.target
                    .CreateBitmap(
                        D2D_SIZE_U {
                            width: w,
                            height: h,
                        },
                        Some(premul.as_ptr().cast()),
                        w.checked_mul(4)?,
                        &props,
                    )
                    .ok()?
            };
            #[cfg(feature = "testing")]
            {
                let (count, bytes) = UPLOADS.get();
                UPLOADS.set((count + 1, bytes + premul.len()));
            }
            Some(bitmap)
        }

        /// Premultiplies a straight-alpha BGRA32 buffer and uploads it to an `ID2D1Bitmap`
        /// bound to the current render target.
        pub fn create_bgra_bitmap(
            &self,
            width: u32,
            height: u32,
            straight_bgra: &[u8],
        ) -> Option<ID2D1Bitmap> {
            let expected = (width as usize)
                .checked_mul(height as usize)?
                .checked_mul(4)?;
            if width == 0 || height == 0 || straight_bgra.len() < expected {
                return None;
            }
            let src = &straight_bgra[..expected];
            let mut premul = Vec::with_capacity(expected);
            for px in src.as_chunks::<4>().0 {
                let a = u16::from(px[3]);
                premul.push(((u16::from(px[0]) * a + 127) / 255) as u8);
                premul.push(((u16::from(px[1]) * a + 127) / 255) as u8);
                premul.push(((u16::from(px[2]) * a + 127) / 255) as u8);
                premul.push(px[3]);
            }
            self.create_premul_bitmap(width, height, &premul)
        }

        /// Draws an already-uploaded `ID2D1Bitmap` into `dst`.
        pub fn draw_bitmap(&self, bitmap: &ID2D1Bitmap, dst: D2D_RECT_F) {
            self.draw_bitmap_alpha(bitmap, dst, 1.0);
        }

        /// Draws an already-uploaded `ID2D1Bitmap` into `dst` with an explicit opacity.
        pub fn draw_bitmap_alpha(&self, bitmap: &ID2D1Bitmap, dst: D2D_RECT_F, alpha: f32) {
            let alpha = alpha.clamp(0.0, 1.0);
            if alpha <= 0.001 {
                return;
            }
            unsafe {
                self.target.DrawBitmap(
                    bitmap,
                    Some(&dst),
                    alpha,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        }

        /// Draws a straight-alpha BGRA32 buffer into `dst` (premultiplies for D2D).
        pub fn draw_bgra_bitmap(
            &self,
            width: u32,
            height: u32,
            straight_bgra: &[u8],
            dst: D2D_RECT_F,
        ) {
            if let Some(bitmap) = self.create_bgra_bitmap(width, height, straight_bgra) {
                self.draw_bitmap(&bitmap, dst);
            }
        }

        /// Draws an already-premultiplied BGRA32 buffer (e.g. decoded SMTC artwork)
        /// into `dst` without premultiplying it a second time.
        pub fn draw_premultiplied_bgra_bitmap(
            &self,
            width: u32,
            height: u32,
            premultiplied_bgra: &[u8],
            dst: D2D_RECT_F,
        ) {
            let Some(expected) = (width as usize)
                .checked_mul(height as usize)
                .and_then(|n| n.checked_mul(4))
            else {
                return;
            };
            if width == 0 || height == 0 || premultiplied_bgra.len() < expected {
                return;
            }
            if let Some(bitmap) =
                self.create_premul_bitmap(width, height, &premultiplied_bgra[..expected])
            {
                self.draw_bitmap(&bitmap, dst);
            }
        }

        /// Loads an album cover from disk and premultiplies it for D2D. Returns the
        /// bitmap together with its `w * h * 4` byte size so the caller can budget it.
        fn load_cover_bitmap(&self, path: &str) -> Option<(ID2D1Bitmap, usize)> {
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(4096);
            limits.max_image_height = Some(4096);
            limits.max_alloc = Some(64 * 1024 * 1024);
            let mut reader = image::ImageReader::open(path)
                .ok()?
                .with_guessed_format()
                .ok()?;
            reader.limits(limits);
            let mut img = reader.decode().ok()?.into_rgba8();
            let (w, h) = (img.width(), img.height());
            if w == 0 || h == 0 {
                return None;
            }
            let bytes = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
            for px in img.as_mut().as_chunks_mut::<4>().0 {
                let [r, g, b, alpha] = *px;
                let a = u16::from(alpha);
                *px = [
                    ((u16::from(b) * a + 127) / 255) as u8,
                    ((u16::from(g) * a + 127) / 255) as u8,
                    ((u16::from(r) * a + 127) / 255) as u8,
                    alpha,
                ];
            }
            let bitmap = self.create_premul_bitmap(w, h, img.as_raw())?;
            Some((bitmap, bytes))
        }

        pub fn draw_cover_image(&mut self, path: &str, dst: D2D_RECT_F) {
            self.cover_clock = self.cover_clock.wrapping_add(1);
            if !self.covers.contains_key(path) {
                let loaded = self.load_cover_bitmap(path);
                let bytes = loaded.as_ref().map_or(0, |(_, bytes)| *bytes);
                // Evict LRU until the byte budget fits the new entry. An entry
                // larger than the whole budget is still cached (alone): repeated
                // paints must never re-decode the same cover from disk per frame.
                while self.covers.len() >= MAX_CACHED_COVERS
                    || !super::d2d_bitmap_cache_entry_fits(
                        self.cover_bytes,
                        bytes,
                        COVER_CACHE_LIMIT,
                    )
                {
                    let Some(old) = self
                        .covers
                        .iter()
                        .min_by_key(|(_, v)| v.0)
                        .map(|(k, _)| k.clone())
                    else {
                        break;
                    };
                    if let Some((_, _, old_bytes)) = self.covers.remove(&old) {
                        self.cover_bytes -= old_bytes;
                    }
                }
                self.cover_bytes += bytes;
                self.covers.insert(
                    path.to_owned(),
                    (self.cover_clock, loaded.map(|(bitmap, _)| bitmap), bytes),
                );
            }
            let Some((stamp, bitmap, _)) = self.covers.get_mut(path) else {
                return;
            };
            *stamp = self.cover_clock;
            let Some(bitmap) = bitmap.as_ref() else {
                return;
            };
            unsafe {
                self.target.DrawBitmap(
                    bitmap,
                    Some(&dst),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        }
    }

    const MAX_CACHED_ICON_BITMAPS: usize = 128;
    /// Entry ceiling of the thread-local cover cache. The byte budget below is
    /// the primary bound; this only keeps thousands of tiny covers out of the map.
    const MAX_CACHED_COVERS: usize = 64;
    /// Byte ceiling of the cover cache: 12 MiB holds 12 full 512x512 (or 48 full
    /// 256x256) album covers simultaneously so visible music flyout rows never
    /// evict each other, while lowering peak transient cover RAM by 20 MiB from
    /// the prior 32 MiB ceiling. Cleared entirely on flyout close.
    const COVER_CACHE_LIMIT: usize = 12 * 1024 * 1024;

    /// Fast 64-bit content fingerprint for an icon BGRA buffer (`chunks_exact(8)`).
    fn bgra_content_hash(width: u32, height: u32, bgra: &[u8]) -> u64 {
        const K: u64 = 0x517c_c1b7_2722_0a95;
        let mut h = ((u64::from(width) << 32) | u64::from(height)).wrapping_mul(K);
        let (chunks, rem) = bgra.as_chunks::<8>();
        for chunk in chunks {
            let word = u64::from_le_bytes(*chunk);
            h = (h.rotate_left(5) ^ word).wrapping_mul(K);
        }
        for &byte in rem {
            h = (h.rotate_left(5) ^ u64::from(byte)).wrapping_mul(K);
        }
        h ^ (bgra.len() as u64)
    }

    /// Per-flyout cache of premultiplied `ID2D1Bitmap`s keyed by `(content_hash, width, height)`.
    /// Automatically invalidates if the thread-local `DcD2d` render target is recreated,
    /// and releases all GPU bitmaps when cleared or dropped on flyout close.
    #[derive(Default)]
    pub struct D2dIconBitmapCache {
        target_gen: u64,
        entries: HashMap<(u64, u32, u32), (u64, usize, ID2D1Bitmap)>,
        bytes: usize,
        clock: u64,
        revision_keys: HashMap<usize, u64>,
    }

    impl D2dIconBitmapCache {
        #[cfg(feature = "testing")]
        pub fn presentation_attempts() -> usize {
            PRESENTS.get()
        }

        /// Retained bitmap count and payload bytes plus cumulative uploads on this thread.
        #[cfg(feature = "testing")]
        pub fn bitmap_stats(&self) -> ((usize, usize), (usize, usize)) {
            let mut retained = (self.entries.len(), self.bytes);
            DC_D2D.with(|slot| {
                if let Some(d2d) = slot.borrow().as_ref() {
                    retained.0 += d2d.covers.values().filter(|v| v.1.is_some()).count();
                    retained.1 += d2d.cover_bytes;
                }
            });
            (retained, UPLOADS.get())
        }

        pub fn clear(&mut self) {
            self.entries.clear();
            self.target_gen = 0;
            self.bytes = 0;
            self.revision_keys.clear();
        }

        /// Discard identities before replacing the owning immutable flyout specification.
        pub fn end_revision(&mut self) {
            self.revision_keys.clear();
        }
        pub fn draw_revision_icon(
            &mut self,
            d2d: &DcD2d,
            width: u32,
            height: u32,
            straight_bgra: &[u8],
            dst: D2D_RECT_F,
        ) {
            self.draw_revision_icon_alpha(d2d, width, height, straight_bgra, dst, 1.0);
        }

        pub fn draw_revision_icon_alpha(
            &mut self,
            d2d: &DcD2d,
            width: u32,
            height: u32,
            straight_bgra: &[u8],
            dst: D2D_RECT_F,
            alpha: f32,
        ) {
            let alpha = alpha.clamp(0.0, 1.0);
            if alpha <= 0.001 {
                return;
            }
            let expected = match (width as usize)
                .checked_mul(height as usize)
                .and_then(|n| n.checked_mul(4))
            {
                Some(n) if width > 0 && height > 0 && straight_bgra.len() >= n => n,
                _ => return,
            };
            let target_gen = d2d.target_generation();
            if self.target_gen != target_gen {
                self.clear();
                self.target_gen = target_gen;
            }
            let pixels = &straight_bgra[..expected];
            let identity = pixels.as_ptr() as usize;
            let hash = if let Some(&hash) = self.revision_keys.get(&identity) {
                hash
            } else {
                let hash = bgra_content_hash(width, height, pixels);
                if self.revision_keys.len() < MAX_CACHED_ICON_BITMAPS {
                    self.revision_keys.insert(identity, hash);
                }
                hash
            };
            let key = (hash, width, height);
            self.clock = self.clock.wrapping_add(1);
            if let Some((stamp, _, bitmap)) = self.entries.get_mut(&key) {
                *stamp = self.clock;
                d2d.draw_bitmap_alpha(bitmap, dst, alpha);
                return;
            }
            if let Some(bitmap) = d2d.create_bgra_bitmap(width, height, pixels) {
                d2d.draw_bitmap_alpha(&bitmap, dst, alpha);
                if expected > super::D2D_BITMAP_CACHE_LIMIT {
                    return;
                }
                while self.entries.len() >= MAX_CACHED_ICON_BITMAPS
                    || self.bytes + expected > super::D2D_BITMAP_CACHE_LIMIT
                {
                    let Some(old) = self
                        .entries
                        .iter()
                        .min_by_key(|(_, v)| v.0)
                        .map(|(k, _)| *k)
                    else {
                        break;
                    };
                    if let Some((_, size, _)) = self.entries.remove(&old) {
                        self.bytes -= size;
                    }
                }
                self.entries.insert(key, (self.clock, expected, bitmap));
                self.bytes += expected;
            }
        }
    }

    /// Frees the thread-local renderer's album-cover bitmaps. Called when a modal
    /// flyout session ends so an idle UI thread retains no cover pixel memory;
    /// the tiny shared text-format cache is intentionally kept.
    pub fn release_transient_covers() {
        DC_D2D.with(|slot| {
            // A paint in progress on this thread keeps its cache; the next
            // flyout-close drops it instead.
            let Ok(mut guard) = slot.try_borrow_mut() else {
                return;
            };
            if let Some(d2d) = guard.as_mut() {
                d2d.covers = HashMap::new();
                d2d.cover_bytes = 0;
            }
        });
    }

    /// Releases the calling thread's cached Direct2D/DirectWrite/WARP render target.
    ///
    /// Must run on the owning UI thread before `CoUninitialize()` and before
    /// `std::process::exit()` enters `LdrShutdownProcess`: dropping an
    /// `ID2D1DCRenderTarget` from a TLS destructor during loader teardown tears down
    /// `d3d10warp.dll`'s threadpool after worker threads are killed and faults in
    /// `ntdll!TpReleaseTimer` with `STATUS_INVALID_PARAMETER` (`0xC000000D`).
    pub fn release_thread_resources() {
        DC_D2D.with(|slot| {
            if let Ok(mut guard) = slot.try_borrow_mut() {
                *guard = None;
            }
        });
    }

    #[cfg(test)]
    pub(super) fn ensure_thread_resources_for_test() -> bool {
        DC_D2D.with(|slot| {
            let mut guard = slot.borrow_mut();
            if guard.is_none() {
                *guard = DcD2d::create();
            }
            guard.is_some()
        })
    }

    #[cfg(test)]
    pub(super) fn has_thread_resources_for_test() -> bool {
        DC_D2D.with(|slot| slot.borrow().is_some())
    }

    /// Runs `BeginPaint`, allocates a 32-bit top-down DIB section, binds the thread-local
    /// [`DcD2d`] render target, invokes `draw(d2d, width, height)`, and presents via
    /// `DCompForeground::upload_bgra` (when `dcomp_fg` is `Some`) or `BitBlt`.
    ///
    /// # Safety
    /// `hwnd` must be a live window owned by the calling thread; `draw` runs
    /// between `BeginPaint`/`EndPaint` on that thread.
    pub unsafe fn paint_dib_d2d(
        hwnd: HWND,
        dcomp_fg: Option<&mut DCompForeground>,
        draw: impl FnOnce(&mut DcD2d, i32, i32),
    ) {
        // SAFETY: forwarded from this function's caller contract (`hwnd` is the
        // caller's live, thread-owned window).
        unsafe { paint_buffered_d2d(hwnd, &mut None, dcomp_fg, draw) };
    }

    struct Paint(HWND, PAINTSTRUCT);
    impl Drop for Paint {
        fn drop(&mut self) {
            unsafe {
                EndPaint(self.0, &self.1);
            }
        }
    }

    pub struct DibBuffer {
        dc: windows_sys::Win32::Graphics::Gdi::HDC,
        bitmap: windows_sys::Win32::Graphics::Gdi::HBITMAP,
        old: windows_sys::Win32::Graphics::Gdi::HGDIOBJ,
        bits: *mut std::ffi::c_void,
        size: (i32, i32),
        bytes: usize,
    }
    impl Drop for DibBuffer {
        fn drop(&mut self) {
            unsafe {
                if !self.old.is_null() {
                    SelectObject(self.dc, self.old);
                }
                DeleteDC(self.dc);
                DeleteObject(self.bitmap);
            }
        }
    }
    impl DibBuffer {
        /// Creates a compatible memory DC + 32-bit DIB section of `cw`×`ch`.
        ///
        /// # Safety
        /// `screen_hdc` must be a valid screen-compatible device context (or
        /// null, for a screen DC) owned by the calling thread; the buffer
        /// borrows nothing from it after creation.
        pub unsafe fn new(
            screen_hdc: windows_sys::Win32::Graphics::Gdi::HDC,
            cw: i32,
            ch: i32,
        ) -> Option<Self> {
            let bytes = (cw as usize).checked_mul(ch as usize)?.checked_mul(4)?;
            if bytes > isize::MAX as usize {
                return None;
            }
            let mem_dc = unsafe { CreateCompatibleDC(screen_hdc) };
            if mem_dc.is_null() {
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: cw,
                    biHeight: -ch,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..unsafe { std::mem::zeroed() }
                },
                ..unsafe { std::mem::zeroed() }
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let mem_bmp = unsafe {
                CreateDIBSection(
                    mem_dc,
                    &bmi,
                    DIB_RGB_COLORS,
                    &mut bits,
                    std::ptr::null_mut(),
                    0,
                )
            };
            let mut buffer = Self {
                dc: mem_dc,
                bitmap: mem_bmp,
                old: std::ptr::null_mut(),
                bits,
                size: (cw, ch),
                bytes,
            };
            if mem_bmp.is_null() || bits.is_null() {
                return None;
            }
            let old = unsafe { SelectObject(mem_dc, mem_bmp) };
            if old.is_null() || old as isize == -1 {
                return None;
            }
            buffer.old = old;
            Some(buffer)
        }

        /// Compatible DC to bind a Direct2D DC render target to.
        pub fn dc(&self) -> windows_sys::Win32::Graphics::Gdi::HDC {
            self.dc
        }

        /// Raw 32-bit DIB-section bits (`byte_len()` long).
        pub fn bits(&self) -> *mut std::ffi::c_void {
            self.bits
        }

        /// Total DIB-section size in bytes.
        pub fn byte_len(&self) -> usize {
            self.bytes
        }
    }
    /// Runs one buffered `WM_PAINT` cycle for `hwnd` through the thread-local
    /// Direct2D renderer.
    ///
    /// # Safety
    /// `hwnd` must be a live window owned by the calling thread; `draw` runs
    /// between `BeginPaint`/`EndPaint` on that thread.
    pub unsafe fn paint_buffered_d2d(
        hwnd: HWND,
        buffer: &mut Option<DibBuffer>,
        dcomp_fg: Option<&mut DCompForeground>,
        draw: impl FnOnce(&mut DcD2d, i32, i32),
    ) {
        let mut ps = unsafe { std::mem::zeroed() };
        let screen_hdc = unsafe { BeginPaint(hwnd, &mut ps) };
        let dirty = ps.rcPaint;
        let paint = Paint(hwnd, ps);
        if screen_hdc.is_null() {
            return;
        }
        let mut client = RECT::default();
        if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
            return;
        }
        let (cw, ch) = (client.right, client.bottom);
        if cw <= 0 || ch <= 0 {
            return;
        }
        if buffer.as_ref().map(|b| b.size) != Some((cw, ch)) {
            // SAFETY: `screen_hdc` came from `BeginPaint` above on this thread.
            let Some(next) = (unsafe { DibBuffer::new(screen_hdc, cw, ch) }) else {
                return;
            };
            *buffer = Some(next);
        }
        let Some(buffer) = buffer else {
            return;
        };
        let mem_dc = buffer.dc;
        let result = DC_D2D.with(|slot| {
            let Ok(mut guard) = slot.try_borrow_mut() else {
                return None;
            };
            if guard.is_none() {
                *guard = DcD2d::create();
            }
            let Some(d2d) = guard.as_mut() else {
                return Some(false);
            };
            let win_rc = WinRect {
                left: 0,
                top: 0,
                right: cw,
                bottom: ch,
            };
            if unsafe { d2d.target.BindDC(WinHdc(mem_dc as _), &win_rc) }.is_err() {
                *guard = None;
                return Some(false);
            }
            unsafe { d2d.target.BeginDraw() };
            draw(d2d, cw, ch);
            if unsafe { d2d.target.EndDraw(None, None) }.is_err() {
                *guard = None;
                return Some(false);
            }
            Some(true)
        });

        if result.is_none() {
            drop(paint);
            unsafe {
                windows_sys::Win32::Graphics::Gdi::InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            return;
        }
        if result != Some(true) {
            return;
        }
        #[cfg(feature = "testing")]
        PRESENTS.set(PRESENTS.get() + 1);
        if let Some(fg) = dcomp_fg {
            let pixels =
                unsafe { std::slice::from_raw_parts(buffer.bits.cast::<u8>(), buffer.bytes) };
            let _ = fg.upload_bgra(cw as u32, ch as u32, pixels);
        } else {
            // BeginPaint clips the destination to the update region. Restrict
            // the source copy as well, keeping client and DIB origins aligned.
            let dirty = if dirty.right > dirty.left && dirty.bottom > dirty.top {
                dirty
            } else {
                client
            };
            unsafe {
                BitBlt(
                    screen_hdc,
                    dirty.left,
                    dirty.top,
                    dirty.right - dirty.left,
                    dirty.bottom - dirty.top,
                    mem_dc,
                    dirty.left,
                    dirty.top,
                    SRCCOPY,
                );
            }
        }
    }

    /// Renders `draw` offscreen into a `cw`×`ch` 32-bit BGRA DIB buffer through
    /// the thread-local Direct2D DC renderer without creating any Win32 window.
    #[must_use]
    pub fn render_offscreen_d2d(
        cw: i32,
        ch: i32,
        draw: impl FnOnce(&mut DcD2d, i32, i32),
    ) -> Option<Vec<u8>> {
        if cw <= 0 || ch <= 0 {
            return None;
        }
        // SAFETY: null screen DC creates a memory DC compatible with the primary display.
        let buffer = unsafe { DibBuffer::new(std::ptr::null_mut(), cw, ch) }?;
        let mem_dc = buffer.dc;
        let ok = DC_D2D.with(|slot| {
            let Ok(mut guard) = slot.try_borrow_mut() else {
                return false;
            };
            if guard.is_none() {
                *guard = DcD2d::create();
            }
            let Some(d2d) = guard.as_mut() else {
                return false;
            };
            let win_rc = WinRect {
                left: 0,
                top: 0,
                right: cw,
                bottom: ch,
            };
            if unsafe { d2d.target.BindDC(WinHdc(mem_dc as _), &win_rc) }.is_err() {
                *guard = None;
                return false;
            }
            unsafe { d2d.target.BeginDraw() };
            draw(d2d, cw, ch);
            if unsafe { d2d.target.EndDraw(None, None) }.is_err() {
                *guard = None;
                return false;
            }
            true
        });
        if !ok {
            return None;
        }
        // SAFETY: `buffer` owns `buffer.bytes` readable BGRA bytes for its lifetime.
        let slice = unsafe { std::slice::from_raw_parts(buffer.bits.cast::<u8>(), buffer.bytes) };
        Some(slice.to_vec())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn text_alignment_resolves_logical_edges_per_direction() {
            use windows::Win32::Graphics::DirectWrite::{
                DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            };
            assert_eq!(TextAlign::Left.dwrite(false), DWRITE_TEXT_ALIGNMENT_LEADING);
            assert_eq!(TextAlign::Left.dwrite(true), DWRITE_TEXT_ALIGNMENT_TRAILING);
            assert_eq!(
                TextAlign::Right.dwrite(false),
                DWRITE_TEXT_ALIGNMENT_TRAILING
            );
            assert_eq!(TextAlign::Right.dwrite(true), DWRITE_TEXT_ALIGNMENT_LEADING);
            for rtl in [false, true] {
                assert_eq!(TextAlign::Start.dwrite(rtl), DWRITE_TEXT_ALIGNMENT_LEADING);
                assert_eq!(TextAlign::End.dwrite(rtl), DWRITE_TEXT_ALIGNMENT_TRAILING);
                assert_eq!(TextAlign::Center.dwrite(rtl), DWRITE_TEXT_ALIGNMENT_CENTER);
            }
        }

        #[test]
        fn short_and_long_labels_preserve_utf16_units() {
            for label in ["", "90%", "音楽 🎶", &"ë".repeat(130)] {
                let mut scratch = [0; 96];
                assert_eq!(
                    wide_text(label, &mut scratch).as_ref(),
                    label.encode_utf16().collect::<Vec<_>>()
                );
            }
        }

        #[test]
        fn duplicate_icons_share_a_bitmap_until_the_target_changes() {
            let mut cache = D2dIconBitmapCache::default();
            let mut pixels = [40, 80, 128, 160].repeat(16);
            let duplicate = pixels.clone();
            let dst = d2d_rect(0., 0., 4., 4.);
            let draw = |cache: &mut D2dIconBitmapCache, data: &[u8]| {
                render_offscreen_d2d(4, 4, |dc, _, _| {
                    dc.clear(super::super::d2d_color((0, 0, 0), 0.0));
                    cache.draw_revision_icon(dc, 4, 4, data, dst);
                })
                .expect("offscreen paint")
            };
            let original = draw(&mut cache, &pixels);
            assert_eq!(draw(&mut cache, &duplicate), original);
            assert_eq!((cache.entries.len(), cache.bytes), (1, 64));
            cache.end_revision();
            pixels[0] = 240;
            let updated = draw(&mut cache, &pixels);
            assert_ne!(original, updated);
            assert_eq!(cache.entries.len(), 2);
            let generation = cache.target_gen;
            release_thread_resources();
            assert_eq!(draw(&mut cache, &pixels), updated);
            assert_ne!(cache.target_gen, generation);
            assert_eq!((cache.entries.len(), cache.bytes), (1, 64));
            cache.clear();
            assert_eq!(
                (cache.entries.len(), cache.bytes, cache.revision_keys.len()),
                (0, 0, 0)
            );
            release_thread_resources();
        }
    }
}

#[cfg(test)]
mod tests;
