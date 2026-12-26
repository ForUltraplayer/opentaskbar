#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::map_unwrap_or, clippy::redundant_closure_for_method_calls)]
use crate::dock::dcomp::counters::{Counter, record};
use crate::dock::dcomp::ink::Ink;
use crate::dock::dcomp::*;
use opentaskbar_design::fonts::TextCache;
use opentaskbar_ui::motion::Curve;

// Engine-independent DirectWrite objects and the DirectComposition device,
// shared by every engine built on one thread. A dock per monitor, the Dynamic
// Island and preview engines all live on the UI thread, so a thread-local
// cache dedupes the per-monitor device stack without crossing COM apartments.
// Keys cover every input that shapes the cached objects, so a font, scale,
// language or graphics-generation change rebuilds them instead of reusing
// stale state. HWND targets, visuals and the WinRT `Compositor` stay per
// engine: they are bound to one window, not duplicated work.
thread_local! {
    static SHARED_TEXT: RefCell<Option<SharedText>> = const { RefCell::new(None) };
    static SHARED_DCOMP: RefCell<Option<(u64, IDCompositionDevice)>> = const { RefCell::new(None) };
    // Bounded cache for per-widget custom font formats (e.g. clock font family),
    // keyed by `(size_sixteenth_pt, bold, align, locale, family)`.
    static CUSTOM_TEXT_FORMATS: RefCell<CustomTextFormatCache> = RefCell::default();
}

type CustomTextFormatCache =
    TextCache<(u16, bool, u8, &'static str, String), IDWriteTextFormat, 64>;
type CustomChipTextWidthCache =
    TextCache<(u16, bool, u16, u64, &'static str, bool, String), TextCache<String, f32, 64>, 16>;

static CUSTOM_CHIP_TEXT_WIDTHS: std::sync::LazyLock<std::sync::Mutex<CustomChipTextWidthCache>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(TextCache::default()));

/// DirectWrite objects that only depend on the UI font, locale and language
/// direction, never on the engine's device or window.
#[derive(Clone)]
struct SharedText {
    key: TextKey,
    factory: IDWriteFactory,
    tooltip: IDWriteTextFormat,
    fallback: IDWriteTextFormat,
    tnum: windows::Win32::Graphics::DirectWrite::IDWriteTypography,
}

#[derive(Clone, PartialEq, Eq)]
struct TextKey {
    family: String,
    /// Changes when the files behind an unchanged family name do.
    font_revision: u64,
    locale: String,
    tooltip_size: u32,
    fallback_size: u32,
    rtl: bool,
}

fn shared_text() -> Result<SharedText> {
    shared_text_for(TextKey {
        family: design::fonts::dwrite_ui_family_for_weight(500),
        font_revision: design::fonts::font_revision(),
        locale: design::fonts::ui_locale(),
        tooltip_size: design::fonts::scaled_size(12.0).to_bits(),
        fallback_size: design::fonts::scaled_size(18.0).to_bits(),
        rtl: opentaskbar_core::i18n::direction().is_rtl(),
    })
}

fn shared_text_for(key: TextKey) -> Result<SharedText> {
    SHARED_TEXT.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(shared) = slot.as_ref()
            && shared.key == key
        {
            return Ok(shared.clone());
        }
        let created = create_shared_text(&key)?;
        *slot = Some(created.clone());
        Ok(created)
    })
}

fn create_shared_text(key: &TextKey) -> Result<SharedText> {
    let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
    let font_name = HSTRING::from(key.family.as_str());
    let collection = design::fonts::collection_for(&key.family);
    let locale = HSTRING::from(key.locale.as_str());
    let reading = if key.rtl {
        windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
    } else {
        windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
    };
    // SAFETY: the factory is alive for the returned formats and typography;
    // all objects are created and configured on this thread.
    unsafe {
        let tooltip = factory.CreateTextFormat(
            &font_name,
            collection.as_ref(),
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            f32::from_bits(key.tooltip_size),
            &locale,
        )?;
        tooltip.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
        tooltip.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        tooltip.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        tooltip.SetReadingDirection(reading)?;
        let trim = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        if let Ok(ellipsis) = factory.CreateEllipsisTrimmingSign(&tooltip) {
            let _ = tooltip.SetTrimming(&trim, &ellipsis);
        }
        let fallback = factory.CreateTextFormat(
            &font_name,
            collection.as_ref(),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            f32::from_bits(key.fallback_size),
            &locale,
        )?;
        fallback.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
        fallback.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        fallback.SetReadingDirection(reading)?;
        let tnum = factory.CreateTypography()?;
        let _ = tnum.AddFontFeature(windows::Win32::Graphics::DirectWrite::DWRITE_FONT_FEATURE {
            nameTag: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
            parameter: 1,
        });
        Ok(SharedText {
            key: key.clone(),
            factory,
            tooltip,
            fallback,
            tnum,
        })
    }
}

/// The app builds engines and draws on its UI thread only, but parallel tests do
/// both on many threads over one D2D device. Creating a composition device while
/// another is created, or while a preview is drawn, makes that device drop
/// rounded fills. Creation holds this exclusively and drawing holds it shared.
#[cfg(test)]
static DEVICE_CREATION: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// One DirectComposition device per thread and graphics generation. A device
/// can serve many HWND targets, so a second monitor no longer creates another
/// one; a recreated D3D/D2D device bumps the generation and invalidates it.
fn shared_dcomp_device(d2d_device: &ID2D1Device) -> Result<IDCompositionDevice> {
    let generation = design::spatial_glass::graphics_generation();
    SHARED_DCOMP.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some((cached_generation, device)) = slot.as_ref()
            && *cached_generation == generation
        {
            return Ok(device.clone());
        }
        #[cfg(test)]
        let _creation = DEVICE_CREATION
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: the D2D device outlives the DirectComposition device's use on
        // this thread, and the caller holds the same graphics generation.
        let device: IDCompositionDevice = unsafe { DCompositionCreateDevice2(d2d_device)? };
        *slot = Some((generation, device.clone()));
        Ok(device)
    })
}

/// Releases thread-local DirectComposition and DirectWrite caches on the calling
/// thread before COM uninitialization or process loader teardown (`LdrShutdownProcess`).
/// Dropping `SHARED_DCOMP` inside a TLS destructor tears down `ID3D11Device` ->
/// `CDXGIFactory::FinalRelease` under the loader lock and raises non-continuable
/// exception `0x0000087a` (`DXGI_ERROR_INVALID_CALL`).
pub(crate) fn release_thread_resources() {
    clear_shared_text_caches();
    let _ = CUSTOM_TEXT_FORMATS.try_with(|slot| {
        if let Ok(mut cache) = slot.try_borrow_mut() {
            cache.clear();
        }
    });
    let _ = SHARED_TEXT.try_with(|slot| {
        if let Ok(mut shared) = slot.try_borrow_mut() {
            *shared = None;
        }
    });
    let _ = SHARED_DCOMP.try_with(|slot| {
        if let Ok(mut device) = slot.try_borrow_mut() {
            *device = None;
        }
    });
}

impl DcompEngine {
    /// Read back a static chip only when a settings tile first becomes visible.
    pub(crate) fn preview_pixels(
        &self,
        width: u32,
        height: u32,
        paint: &mut dyn FnMut(&ID2D1DeviceContext) -> Result<()>,
    ) -> Result<image::RgbaImage> {
        use windows::Win32::Graphics::Direct2D::{
            D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_CPU_READ,
            D2D1_BITMAP_OPTIONS_TARGET, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_MAP_OPTIONS_READ,
            D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
        };
        if !(1..=4096).contains(&width) || !(1..=1024).contains(&height) {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        #[cfg(test)]
        let _drawing = DEVICE_CREATION
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let size = D2D_SIZE_U { width, height };
        let mut props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
            ..Default::default()
        };
        // SAFETY: Both bitmaps belong to this context. EndDraw runs even on paint
        // errors. The mapped BGRA rows are copied before Unmap releases the pointer.
        unsafe {
            let dc = self
                ._d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let target = dc.CreateBitmap(size, None, 0, &raw const props)?;
            dc.SetTarget(&target);
            dc.SetDpi(96.0, 96.0);
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.BeginDraw();
            dc.Clear(None);
            // Always EndDraw before propagating an error so the surface is not
            // left locked; both failures are classified for recovery.
            design::d2d::with_surface_draw(
                || {
                    paint(&dc).inspect_err(|err| {
                        self.note_failure(err);
                    })
                },
                || {
                    dc.EndDraw(None, None).inspect_err(|err| {
                        self.note_failure(err);
                    })
                },
            )?;
            dc.SetTarget(None);
            props.bitmapOptions = D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW;
            let staging = dc.CreateBitmap(size, None, 0, &raw const props)?;
            staging.CopyFromBitmap(None, &target, None)?;
            let mut pixels = image::RgbaImage::new(width, height);
            let mapped = staging.Map(D2D1_MAP_OPTIONS_READ)?;
            for (y, row) in pixels
                .as_flat_samples_mut()
                .samples
                .chunks_exact_mut(width as usize * 4)
                .enumerate()
            {
                let src = mapped.bits.add(y * mapped.pitch as usize);
                row.copy_from_slice(std::slice::from_raw_parts(src, row.len()));
            }
            staging.Unmap()?;
            // GPUI expects straight-alpha BGRA, while Direct2D premultiplies.
            for pixel in pixels.pixels_mut() {
                let alpha = u32::from(pixel[3]);
                if alpha > 0 && alpha < 255 {
                    for c in &mut pixel.0[..3] {
                        *c = ((u32::from(*c) * 255 + alpha / 2) / alpha).min(255) as u8;
                    }
                }
            }
            Ok(pixels)
        }
    }

    pub fn new(hwnd: usize) -> Result<Self> {
        Self::build(Some(hwnd))
    }

    pub(crate) fn for_previews() -> Result<Self> {
        Self::build(None)
    }

    fn build(hwnd: Option<usize>) -> Result<Self> {
        let d3d_device = design::spatial_glass::shared_d3d11_device()?;
        // Stroke styles and device contexts must use the shared device's factory or EndDraw can
        // fail with D2DERR_WRONG_FACTORY.
        let (d2d_factory, d2d_device) = design::spatial_glass::shared_d2d_resources()?;

        // One DirectWrite factory, tooltip/fallback format pair and tabular
        // numerals shared by every engine on this thread; the key rebuilds them
        // when the UI font, scale or language direction changes.
        let shared = shared_text()?;
        let dwrite_factory = shared.factory.clone();
        let tooltip_format = RefCell::new(shared.tooltip.clone());
        let fallback_format = RefCell::new(shared.fallback.clone());
        let tnum_typo = shared.tnum.clone();
        let stroke_props = D2D1_STROKE_STYLE_PROPERTIES1 {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            ..Default::default()
        };
        let round_stroke: ID2D1StrokeStyle =
            unsafe { d2d_factory.CreateStrokeStyle(&stroke_props, None)?.into() };

        let dcomp_device = shared_dcomp_device(&d2d_device)?;
        let target = hwnd
            .map(|hwnd| {
                // SAFETY: Only a live dock window supplies a handle. Previews have no HWND target.
                unsafe {
                    dcomp_device.CreateTargetForHwnd(HWND(hwnd as *mut core::ffi::c_void), true)
                }
            })
            .transpose()?;
        let root = unsafe { dcomp_device.CreateVisual()? };
        unsafe {
            root.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
            root.SetBorderMode(DCOMPOSITION_BORDER_MODE_SOFT)?;
            if let Some(target) = &target {
                target.SetRoot(&root)?;
            }
        }

        Ok(Self {
            dirty: Rc::new(Cell::new(true)),
            root_alpha: Cell::new(None),
            root_x: Cell::new(None),
            root_y: Cell::new(None),
            _d3d_device: d3d_device,
            d2d_factory,
            _d2d_device: d2d_device,
            dwrite_factory,
            tooltip_format,
            fallback_format,
            chip_text_layouts: RefCell::default(),
            tooltip_layouts: RefCell::default(),
            tnum_typo,
            widget_icon_bitmaps: RefCell::default(),
            round_stroke,
            dcomp_device,
            generation: design::spatial_glass::graphics_generation(),
            _target: target,
            root,
        })
    }

    pub fn create_node(&self) -> Result<VisualNode> {
        unsafe {
            let visual = self.dcomp_device.CreateVisual()?;
            visual.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
            visual.SetBorderMode(DCOMPOSITION_BORDER_MODE_SOFT)?;
            let transform = self.dcomp_device.CreateMatrixTransform()?;
            visual.SetTransform(&transform)?;
            let opacity = visual.cast().ok();
            record(Counter::VisualNodeCreated);
            Ok(VisualNode {
                visual,
                transform,
                opacity,
                state: Rc::default(),
                dirty: self.dirty.clone(),
            })
        }
    }

    pub fn create_rect_clip(&self) -> Result<IDCompositionRectangleClip> {
        let clip = unsafe { self.dcomp_device.CreateRectangleClip()? };
        CLIPS.with_borrow_mut(|clips| {
            // Dead clips cannot be identified from their address alone, and
            // keeping every entry until the engine dies made the map (and this
            // scan) grow for the whole session. Clear the bounded cache instead;
            // live clips re-register on their next update.
            if clips.len() >= CLIP_CACHE_MAX {
                clips.clear();
            }
            clips.insert(
                clip.as_raw() as usize,
                ClipState {
                    dirty: Rc::downgrade(&self.dirty),
                    bounds: [None; 4],
                    radii: [None; 8],
                },
            );
        });
        record(Counter::ClipCreated);
        Ok(clip)
    }

    pub fn update_clip_rect(
        clip: &IDCompositionRectangleClip,
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
    ) {
        CLIPS.with_borrow_mut(|clips| {
            let mut state = clips.get_mut(&(clip.as_raw() as usize));
            unsafe {
                update_clip_value(&mut state, |s| &mut s.bounds[0], left, |v| clip.SetLeft2(v));
                update_clip_value(&mut state, |s| &mut s.bounds[1], top, |v| clip.SetTop2(v));
                update_clip_value(
                    &mut state,
                    |s| &mut s.bounds[2],
                    right.max(left),
                    |v| clip.SetRight2(v),
                );
                update_clip_value(
                    &mut state,
                    |s| &mut s.bounds[3],
                    bottom.max(top),
                    |v| clip.SetBottom2(v),
                );
            }
        });
    }

    /// Updates a DirectComposition clip to a rounded capsule matching the dock pill inner edge
    /// so scrolled widgets and controls never bleed outside the rounded corners.
    #[allow(clippy::too_many_arguments)]
    pub fn update_rounded_clip_rect(
        clip: &IDCompositionRectangleClip,
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
        top_radius: f32,
        bottom_radius: f32,
    ) {
        let w = (right - left).max(0.0);
        let h = (bottom - top).max(0.0);
        let max_r = (w * 0.5).min(h * 0.5);
        let tr = top_radius.clamp(0.0, max_r);
        let br = bottom_radius.clamp(0.0, max_r);
        Self::update_clip_rect(clip, left, top, right, bottom);
        CLIPS.with_borrow_mut(|clips| {
            let mut state = clips.get_mut(&(clip.as_raw() as usize));
            unsafe {
                update_clip_value(
                    &mut state,
                    |s| &mut s.radii[0],
                    tr,
                    |v| clip.SetTopLeftRadiusX2(v),
                );
                update_clip_value(
                    &mut state,
                    |s| &mut s.radii[1],
                    tr,
                    |v| clip.SetTopLeftRadiusY2(v),
                );
                update_clip_value(
                    &mut state,
                    |s| &mut s.radii[2],
                    tr,
                    |v| clip.SetTopRightRadiusX2(v),
                );
                update_clip_value(
                    &mut state,
                    |s| &mut s.radii[3],
                    tr,
                    |v| clip.SetTopRightRadiusY2(v),
                );
                update_clip_value(
                    &mut state,
                    |s| &mut s.radii[4],
                    br,
                    |v| clip.SetBottomLeftRadiusX2(v),
                );
                update_clip_value(
                    &mut state,
                    |s| &mut s.radii[5],
                    br,
                    |v| clip.SetBottomLeftRadiusY2(v),
                );
                update_clip_value(
                    &mut state,
                    |s| &mut s.radii[6],
                    br,
                    |v| clip.SetBottomRightRadiusX2(v),
                );
                update_clip_value(
                    &mut state,
                    |s| &mut s.radii[7],
                    br,
                    |v| clip.SetBottomRightRadiusY2(v),
                );
            }
        });
    }

    /// Creates a directional edge-fade scrim + crisp Fluent chevron button for overflowing dock scroll.
    #[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
    pub fn create_scroll_edge_surface(
        &self,
        is_left: bool,
        width_px: u32,
        height_px: u32,
        radius_px: f32,
        pill_rgb: Rgb,
        show_scrim: bool,
        is_dark: bool,
        hovered: bool,
        dpi: f32,
    ) -> Result<IDCompositionSurface> {
        self.draw_surface(width_px, height_px, |dc, w, h| {
            self.paint_scroll_edge(
                dc, w, h, is_left, radius_px, pill_rgb, show_scrim, is_dark, hovered, dpi,
            )
        })
    }

    /// Draws one scroll-edge scrim + chevron into any compatible surface.
    #[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
    pub(crate) fn paint_scroll_edge(
        &self,
        dc: &ID2D1DeviceContext,
        w: f32,
        h: f32,
        is_left: bool,
        radius_px: f32,
        pill_rgb: Rgb,
        show_scrim: bool,
        is_dark: bool,
        hovered: bool,
        dpi: f32,
    ) -> Result<()> {
        let pal = design::active_palette(is_dark);
        // SAFETY: the caller supplies a live D2D device context for this surface.
        unsafe {
            if show_scrim {
                let (start_x, end_x) = if is_left { (0.0, w) } else { (w, 0.0) };
                let grad = linear_grad_brush(
                    dc,
                    (start_x, 0.0),
                    (end_x, 0.0),
                    &[
                        (0.0, color_rgba(pill_rgb.0, pill_rgb.1, pill_rgb.2, 0.94)),
                        (0.55, color_rgba(pill_rgb.0, pill_rgb.1, pill_rgb.2, 0.72)),
                        (1.0, color_rgba(pill_rgb.0, pill_rgb.1, pill_rgb.2, 0.0)),
                    ],
                )?;

                let pad_v = (1.0 * dpi).max(1.0);
                let r = (radius_px - dpi).clamp(0.0, ((h - pad_v * 2.0) * 0.5).max(0.0));
                // Clip a wider rounded rect to keep both left (`19,0,0,19`) and right (`0,19,19,0`)
                // scroll overlays flush with the outer rounded corners of the dock pill (exact reference parity).
                dc.PushAxisAlignedClip(
                    &rect(0.0, pad_v, w, h - pad_v),
                    windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                let (rl, rr_x) = if is_left {
                    (0.0, w + r * 2.0)
                } else {
                    (-(r * 2.0), w)
                };
                dc.FillRoundedRectangle(&rrect(rl, pad_v, rr_x, h - pad_v, r), &grad);
                dc.PopAxisAlignedClip();
            }

            // Crisp hover highlight pill behind the chevron
            let pill_sz = (22.0 * dpi).min(h - 8.0 * dpi).max(14.0);
            let cx = if is_left { w * 0.40 } else { w * 0.60 };
            let cy = h * 0.5;
            let pill_rc = rect(
                cx - pill_sz * 0.5,
                cy - pill_sz * 0.5,
                cx + pill_sz * 0.5,
                cy + pill_sz * 0.5,
            );
            if hovered {
                let hb = dc.CreateSolidColorBrush(
                    &if is_dark {
                        color_rgba(0xff, 0xff, 0xff, 0.14)
                    } else {
                        color_rgba(0x18, 0x18, 0x1b, 0.10)
                    },
                    None,
                )?;
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: pill_rc,
                        radiusX: 7.0 * dpi,
                        radiusY: 7.0 * dpi,
                    },
                    &hb,
                );
            }

            let glyph = icons::glyph_for_icon(if is_left {
                AppIcon::ChevronLeft
            } else {
                AppIcon::ChevronRight
            });
            let ink = if hovered {
                pal.accent
            } else {
                pal.text_primary
            };
            draw_fluent_str_d2d(
                self,
                dc,
                glyph,
                pill_rc,
                13.0 * dpi,
                ink,
                if hovered { 1.0 } else { 0.88 },
            )?;
        }
        Ok(())
    }

    /// Appends `child` on top of `parent`'s children. Returns false on a COM failure.
    pub fn add_child(&self, parent: &IDCompositionVisual, child: &VisualNode) -> bool {
        unsafe {
            if parent.AddVisual(&child.visual, false, None).is_ok() {
                record(Counter::AddVisual);
                self.dirty.set(true);
                return true;
            }
        }
        false
    }

    /// Inserts `child` directly above `reference`; returns false on a COM failure.
    fn insert_child_above(
        &self,
        parent: &IDCompositionVisual,
        child: &VisualNode,
        reference: &VisualNode,
    ) -> bool {
        unsafe {
            match parent.AddVisual(&child.visual, true, Some(&reference.visual)) {
                Ok(()) => {
                    record(Counter::AddVisual);
                    self.dirty.set(true);
                    return true;
                }
                Err(error) => log_graphics_error("DComp insert_child_above failed", &error),
            }
        }
        false
    }

    /// Inserts `child` directly below `reference`; returns false on a COM failure.
    fn insert_child_below(
        &self,
        parent: &IDCompositionVisual,
        child: &VisualNode,
        reference: &VisualNode,
    ) -> bool {
        unsafe {
            match parent.AddVisual(&child.visual, false, Some(&reference.visual)) {
                Ok(()) => {
                    record(Counter::AddVisual);
                    self.dirty.set(true);
                    return true;
                }
                Err(error) => log_graphics_error("DComp insert_child_below failed", &error),
            }
        }
        false
    }

    /// Detaches one child; returns false on a COM failure.
    fn remove_child(&self, parent: &IDCompositionVisual, child: &VisualNode) -> bool {
        unsafe {
            match parent.RemoveVisual(&child.visual) {
                Ok(()) => {
                    record(Counter::RemoveVisual);
                    self.dirty.set(true);
                    return true;
                }
                Err(error) => log_graphics_error("DComp remove_child failed", &error),
            }
        }
        false
    }

    pub fn remove_all_children(&self, parent: &IDCompositionVisual) {
        unsafe {
            match parent.RemoveAllVisuals() {
                Ok(()) => {
                    record(Counter::RemoveAllVisuals);
                    self.dirty.set(true);
                }
                Err(error) => log_graphics_error("DComp remove_all_children failed", &error),
            }
        }
    }

    pub fn mark_dirty(&mut self) {
        self.dirty.set(true);
    }
    pub fn commit_if_dirty(&mut self) -> bool {
        if !self.dirty.get() {
            return false;
        }
        self.commit();
        !self.dirty.get()
    }
    pub fn commit(&self) {
        if recovery::suppressed() {
            // Keep the frame dirty so it is committed after recovery; do not
            // touch a device whose recovery is already in progress.
            self.dirty.set(true);
            return;
        }
        if self.generation != design::spatial_glass::graphics_generation() {
            // The shared device was replaced: every GPU object owned by this
            // engine belongs to an obsolete generation and must not be used.
            self.dirty.set(true);
            recovery::report(recovery::Fault::DeviceLost);
            return;
        }
        let injected = recovery::injected_fault();
        if injected != recovery::Fault::Healthy {
            // Diagnostic build only (`OPENTASKBAR_FAULT_INJECT`): exercises
            // the recovery path without a real driver reset.
            record(Counter::DcompCommit);
            self.dirty.set(true);
            recovery::report(injected);
            return;
        }
        let error = unsafe { self.dcomp_device.Commit() }.err();
        record(Counter::DcompCommit);
        match error {
            Some(error) => {
                // Keep the dirty flag so the next frame retries, but classify
                // the failure: a lost device must not retry forever.
                log_graphics_error("DirectComposition Commit failed", &error);
                self.dirty.set(true);
                self.note_failure(&error);
            }
            None => self.dirty.set(false),
        }
    }

    /// Classifies a failed graphics call and reports it to the dock. The
    /// device's removed reason is read only after a call already failed.
    pub(crate) fn note_failure(&self, error: &windows::core::Error) {
        // SAFETY: the device is owned by this engine and used on its UI thread.
        let device_removed = unsafe { self._d3d_device.GetDeviceRemovedReason() }.is_err();
        recovery::report(recovery::classify_failure(error.code(), device_removed));
    }

    /// Detaches the visual tree from its HWND target and commits, so DWM drops the
    /// server-side surface and target references before a short-lived popup window
    /// (and this engine) is torn down.
    pub fn detach_target(&self) {
        unsafe {
            let _ = self.root.RemoveAllVisuals();
            if let Some(target) = &self._target {
                let _ = target.SetRoot(None);
            }
            let _ = self.dcomp_device.Commit();
        }
    }

    /// Reattaches the visual tree to the existing HWND target after a previous
    /// session detached it. The target object itself stays alive for the window's
    /// lifetime, so no second `CreateTargetForHwnd` is ever issued for one HWND.
    pub fn rebind_target(&self) -> Result<()> {
        if let Some(target) = &self._target {
            // SAFETY: target and root belong to this device and live on this thread.
            unsafe {
                target.SetRoot(&self.root)?;
                self.dcomp_device.Commit()?;
            }
        }
        Ok(())
    }

    pub fn set_root_offset_y(&self, offset_y_px: f32) {
        unsafe {
            let v = offset_y_px;
            if v.is_finite() && self.root_y.get() != Some(v) && self.root.SetOffsetY2(v).is_ok() {
                self.root_y.set(Some(v));
                self.dirty.set(true);
            }
        }
    }

    /// Drops every cached chip/island text format so `ui_font_family`, `ui_font_size` and
    /// `InterfaceFont` changes apply on the next redraw instead of after a restart.
    pub fn clear_text_format_cache(&self) {
        clear_shared_text_caches();
        CUSTOM_TEXT_FORMATS.with_borrow_mut(TextCache::clear);
        if let Ok(mut widths) = CUSTOM_CHIP_TEXT_WIDTHS.lock() {
            widths.clear();
        }
        self.chip_text_layouts.borrow_mut().clear();
        self.tooltip_layouts.borrow_mut().clear();
        // Refresh cached DirectWrite formats so runtime font family, size and
        // locale direction changes apply immediately to tooltips and fallbacks.
        if let Ok(shared) = shared_text() {
            *self.tooltip_format.borrow_mut() = shared.tooltip.clone();
            *self.fallback_format.borrow_mut() = shared.fallback.clone();
        }
        let reading = if opentaskbar_core::i18n::direction().is_rtl() {
            windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
        } else {
            windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
        };
        // SAFETY: both formats are owned by this engine and only mutated on the
        // UI thread between draws.
        unsafe {
            let _ = self.tooltip_format.borrow().SetReadingDirection(reading);
            let _ = self.fallback_format.borrow().SetReadingDirection(reading);
        }
    }

    /// Fades the whole DComp tree to `to`. A DirectComposition animation runs on the
    /// compositor (zero UI-thread frames); falls back to an instant opacity set.
    pub fn animate_root_opacity(&self, from: f32, to: f32, duration_secs: f32) {
        let Ok(visual) = self.root.cast::<IDCompositionVisual3>() else {
            return;
        };
        if ![from, to, duration_secs].iter().all(|v| v.is_finite()) {
            return;
        }
        let from = from.clamp(0.0, 1.0);
        let to = to.clamp(0.0, 1.0);
        if (duration_secs <= 0.001 || (to - from).abs() <= 0.001)
            && self.root_alpha.get() == Some(to)
        {
            return;
        }
        if self.try_animate_opacity(&visual, from, to, duration_secs) {
            self.root_alpha.set(None);
            return;
        }
        // SAFETY: the root visual is a live COM object owned by the UI thread.
        if unsafe { visual.SetOpacity2(to) }.is_ok() {
            self.root_alpha.set(Some(to));
            self.dirty.set(true);
        }
    }

    /// Builds one DirectComposition animation curve for `a + b * curve`.
    fn curve_animation(
        &self,
        curve: &Curve,
        a: f32,
        b: f32,
    ) -> Option<windows::Win32::Graphics::DirectComposition::IDCompositionAnimation> {
        let curve = curve.affine(a, b);
        // SAFETY: `dcomp_device` is a live UI-thread COM object owned by this engine.
        unsafe {
            let anim = self.dcomp_device.CreateAnimation().ok()?;
            for seg in curve.segments() {
                anim.AddCubic(f64::from(seg.begin), seg.c0, seg.c1, seg.c2, seg.c3)
                    .ok()?;
            }
            anim.End(f64::from(curve.end.max(0.0)), curve.value).ok()?;
            Some(anim)
        }
    }

    /// Binds the auto-hide slide of the dock root to one compositor progress
    /// flight: `offset_x/y` follow `a + b·progress` (the signed hide amplitude
    /// plus the burn-in nudge) and the root opacity follows its own affine map
    /// of the same progress. The compositor plays the curves; the UI thread
    /// only commits once and arms one settle timer (zero per-frame work, no
    /// D2D surface is re-rasterized). Returns `false` when an offset curve
    /// could not be bound, so the caller steps the same spring on the CPU.
    pub(crate) fn bind_hide_slide(
        &self,
        progress: &Curve,
        (ax, bx): (f32, f32),
        (ay, by): (f32, f32),
        (ao, bo): (f32, f32),
    ) -> bool {
        let (Some(offset_x), Some(offset_y)) = (
            self.curve_animation(progress, ax, bx),
            self.curve_animation(progress, ay, by),
        ) else {
            return false;
        };
        // SAFETY: the root visual and the animation objects belong to this
        // device on the UI thread.
        unsafe {
            if self.root.SetOffsetX(&offset_x).is_err() {
                return false;
            }
            if self.root.SetOffsetY(&offset_y).is_err() {
                return false;
            }
        }
        self.root_x.set(None);
        self.root_y.set(None);
        self.dirty.set(true);
        if let Ok(root3) = self.root.cast::<IDCompositionVisual3>()
            && let Some(alpha) = self.curve_animation(progress, ao, bo)
            // SAFETY: cast checked above; the animation belongs to this device.
            && unsafe { root3.SetOpacity(&alpha) }.is_ok()
        {
            self.root_alpha.set(None);
        }
        // Offsets bound: the flight can run. The opacity simply holds its
        // current value until the settle handler writes the final alpha when
        // the visual could not take an opacity curve.
        true
    }

    /// Pre-renders a small (`96x96` px) soft radial gradient blob used as one layer of the
    /// Media widget's compositor-driven Adaptive Ambient Background mesh gradient.
    pub(crate) fn create_ambient_blob_surface(&self, color: Rgb) -> Result<IDCompositionSurface> {
        let edge = crate::widgets::media_ambient::AMBIENT_BLOB_EDGE_PX;
        self.draw_surface(edge, edge, |dc, w, h| unsafe {
            let wf = w;
            let hf = h;
            let center = Vector2 {
                X: wf * 0.5,
                Y: hf * 0.5,
            };
            let stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: color_rgba(color.0, color.1, color.2, 0.90),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.42,
                    color: color_rgba(color.0, color.1, color.2, 0.54),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.76,
                    color: color_rgba(color.0, color.1, color.2, 0.16),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: color_rgba(color.0, color.1, color.2, 0.0),
                },
            ];
            let collection = dc.CreateGradientStopCollection(
                &stops,
                D2D1_COLOR_SPACE_SRGB,
                D2D1_COLOR_SPACE_SRGB,
                D2D1_BUFFER_PRECISION_8BPC_UNORM,
                D2D1_EXTEND_MODE_CLAMP,
                D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
            )?;
            let props = windows::Win32::Graphics::Direct2D::D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center,
                gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                radiusX: wf * 0.5,
                radiusY: hf * 0.5,
            };
            let brush = dc.CreateRadialGradientBrush(&props, None, &collection)?;
            dc.FillRectangle(&rect(0.0, 0.0, wf, hf), &brush);
            Ok(())
        })
    }

    /// Drives one ambient gradient blob either statically or with an infinite, zero-CPU
    /// DirectComposition sinusoidal compositor animation on `M31`/`M32` translation.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn apply_ambient_blob_motion(
        &self,
        node: &VisualNode,
        base_x: f32,
        base_y: f32,
        amp_x: f32,
        amp_y: f32,
        scale_x: f32,
        scale_y: f32,
        cycle_secs: Option<f32>,
        phase_x_deg: f32,
        phase_y_deg: f32,
    ) {
        let Some(period) = cycle_secs.filter(|p| p.is_finite() && *p > 0.1) else {
            node.set_transform(scale_x, scale_y, base_x, base_y);
            return;
        };
        let freq = 1.0 / period;
        // SAFETY: `node.transform` and `self.dcomp_device` are live UI-thread COM objects.
        unsafe {
            let mat = Matrix3x2 {
                M11: scale_x.max(0.01),
                M12: 0.0,
                M21: 0.0,
                M22: scale_y.max(0.01),
                M31: base_x,
                M32: base_y,
            };
            if node.transform.SetMatrix(&mat).is_err() {
                return;
            }
            // Invalidate cached static matrix before binding element animations so a partial
            // failure (e.g. X succeeds, Y fails) always restores the clean static matrix.
            node.state.matrix.set(None);
            if let (Ok(anim_x), Ok(anim_y)) = (
                self.dcomp_device.CreateAnimation(),
                self.dcomp_device.CreateAnimation(),
            ) && anim_x
                .AddSinusoidal(0.0, base_x, amp_x, freq, phase_x_deg)
                .is_ok()
                && anim_x
                    .AddRepeat(f64::from(period), f64::from(period))
                    .is_ok()
                && anim_y
                    .AddSinusoidal(0.0, base_y, amp_y, freq, phase_y_deg)
                    .is_ok()
                && anim_y
                    .AddRepeat(f64::from(period), f64::from(period))
                    .is_ok()
                && node.transform.SetMatrixElement(2, 0, &anim_x).is_ok()
                && node.transform.SetMatrixElement(2, 1, &anim_y).is_ok()
            {
                self.dirty.set(true);
            } else {
                // Unconditionally overwrite the matrix to clear any partially bound X animation.
                let _ = node.transform.SetMatrix(&mat);
                node.state.matrix.set(Some([
                    scale_x.max(0.01),
                    scale_y.max(0.01),
                    base_x,
                    base_y,
                    0.0,
                    0.0,
                    0.0,
                ]));
                self.dirty.set(true);
            }
        }
    }

    /// Loops `node`'s opacity between `low` and 1.0 on the compositor clock,
    /// starting fully opaque. The next static `set_opacity` replaces it.
    pub(crate) fn pulse_node_opacity(&self, node: &VisualNode, low: f32, period_secs: f32) {
        let Some(visual) = &node.opacity else {
            return;
        };
        let amplitude = (1.0 - low.clamp(0.0, 1.0)) * 0.5;
        let period = f64::from(period_secs.max(0.1));
        // SAFETY: the visual and device are live COM objects owned by the UI thread.
        unsafe {
            if let Ok(animation) = self.dcomp_device.CreateAnimation()
                && animation
                    .AddSinusoidal(
                        0.0,
                        1.0 - amplitude,
                        amplitude,
                        1.0 / period_secs.max(0.1),
                        90.0,
                    )
                    .is_ok()
                && animation.AddRepeat(period, period).is_ok()
                && visual.SetOpacity(&animation).is_ok()
            {
                node.state.alpha.set(None);
                self.dirty.set(true);
            }
        }
    }

    pub(crate) fn animate_node_opacity(
        &self,
        node: &VisualNode,
        from: f32,
        to: f32,
        duration_secs: f32,
    ) {
        if let Some(visual) = &node.opacity
            && self.try_animate_opacity(visual, from, to, duration_secs)
        {
            node.state.alpha.set(None);
            return;
        }
        node.set_opacity(to);
    }

    fn try_animate_opacity(
        &self,
        visual: &IDCompositionVisual3,
        from: f32,
        to: f32,
        duration_secs: f32,
    ) -> bool {
        // SAFETY: the visual and device are live COM objects owned by the UI thread.
        unsafe {
            if duration_secs > 0.001
                && (to - from).abs() > 0.001
                && let Ok(animation) = self.dcomp_device.CreateAnimation()
                && animation
                    .AddCubic(0.0, from, (to - from) / duration_secs, 0.0, 0.0)
                    .is_ok()
                && animation.End(f64::from(duration_secs), to).is_ok()
                && visual.SetOpacity(&animation).is_ok()
            {
                self.dirty.set(true);
                return true;
            }
        }
        false
    }

    /// Returns a cached chip text format; only the first request per (size, weight, alignment)
    /// creates COM objects, later redraws just AddRef the existing format.
    pub(crate) fn cached_text_format(
        &self,
        size: f32,
        bold: bool,
        align: u8,
    ) -> Result<IDWriteTextFormat> {
        self.cached_text_format_with_mono(size, bold, false, align)
    }

    /// Returns a cached chip text format using `family` when it is installed on the
    /// system, falling back to the app UI font when `family` is `None` or missing.
    pub(crate) fn cached_text_format_for_family(
        &self,
        size: f32,
        bold: bool,
        align: u8,
        family: Option<&str>,
    ) -> Result<IDWriteTextFormat> {
        let Some(family) = family.map(str::trim).filter(|f| !f.is_empty()) else {
            return self.cached_text_format(size, bold, align);
        };
        let locale = opentaskbar_core::i18n::language();
        let key = (
            (size * 16.0).round() as u16,
            bold,
            align,
            locale,
            family.to_owned(),
        );
        if let Some(cached) =
            CUSTOM_TEXT_FORMATS.with_borrow_mut(|cache| cache.get_mut(&key).cloned())
        {
            return Ok(cached);
        }
        let fmt = if self.font_family_installed(family) {
            self.create_chip_text_format(family, size, bold, align, locale)?
        } else {
            self.cached_text_format(size, bold, align)?
        };
        CUSTOM_TEXT_FORMATS.with_borrow_mut(|cache| cache.insert(key, fmt.clone()));
        Ok(fmt)
    }

    /// Cached chip text width measurement keyed by optional custom font `family`.
    pub(crate) fn measure_cached_chip_text_for_family(
        &self,
        text: &str,
        size: f32,
        bold: bool,
        family: Option<&str>,
        height: f32,
    ) -> Option<f32> {
        let Some(family) = family.map(str::trim).filter(|f| !f.is_empty()) else {
            return self.measure_cached_chip_text(text, size, bold, height);
        };
        if text.is_empty() {
            return Some(0.0);
        }
        let bucket_key = (
            (size * 16.0).round() as u16,
            bold,
            height.max(16.0).round() as u16,
            opentaskbar_design::fonts::font_revision(),
            opentaskbar_core::i18n::language(),
            opentaskbar_core::i18n::direction().is_rtl(),
            family.to_owned(),
        );
        if let Some(width) = CUSTOM_CHIP_TEXT_WIDTHS.lock().ok().and_then(|mut cache| {
            cache
                .get_mut(&bucket_key)
                .and_then(|bucket| bucket.get_mut(text))
                .copied()
        }) {
            return Some(width);
        }
        let fmt = self
            .cached_text_format_for_family(size, bold, 1, Some(family))
            .ok()?;
        let width = self.measure_chip_text(text, &fmt, height);
        if text.len() > 256 {
            return Some(width);
        }
        if let Ok(mut cache) = CUSTOM_CHIP_TEXT_WIDTHS.lock() {
            if let Some(bucket) = cache.get_mut(&bucket_key) {
                bucket.insert(text.to_owned(), width);
            } else {
                let mut bucket = TextCache::default();
                bucket.insert(text.to_owned(), width);
                cache.insert(bucket_key, bucket);
            }
        }
        Some(width)
    }

    fn font_family_installed(&self, family: &str) -> bool {
        // SAFETY: `self.dwrite_factory` is a live DirectWrite factory on this thread.
        unsafe {
            let mut collection: Option<
                windows::Win32::Graphics::DirectWrite::IDWriteFontCollection,
            > = None;
            if self
                .dwrite_factory
                .GetSystemFontCollection(&mut collection, false)
                .is_err()
            {
                return false;
            }
            let Some(collection) = collection else {
                return false;
            };
            let mut index = 0u32;
            let mut exists = windows::core::BOOL(0);
            collection
                .FindFamilyName(&HSTRING::from(family), &mut index, &mut exists)
                .is_ok()
                && exists.as_bool()
        }
    }

    fn create_chip_text_format(
        &self,
        family: &str,
        size: f32,
        bold: bool,
        align: u8,
        locale: &'static str,
    ) -> Result<IDWriteTextFormat> {
        // SAFETY: `self.dwrite_factory` is a live DirectWrite factory on this thread.
        unsafe {
            let fmt = self.dwrite_factory.CreateTextFormat(
                &HSTRING::from(family),
                None,
                if bold {
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_MEDIUM
                },
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                &HSTRING::from(locale),
            )?;
            let al = match align {
                1 => windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_LEADING,
                2 => windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_TRAILING,
                _ => DWRITE_TEXT_ALIGNMENT_CENTER,
            };
            fmt.SetTextAlignment(al)?;
            fmt.SetReadingDirection(if opentaskbar_core::i18n::direction_for(locale).is_rtl() {
                windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            } else {
                windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            })?;
            fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            fmt.SetWordWrapping(
                windows::Win32::Graphics::DirectWrite::DWRITE_WORD_WRAPPING_NO_WRAP,
            )?;
            let trim = windows::Win32::Graphics::DirectWrite::DWRITE_TRIMMING {
                granularity:
                    windows::Win32::Graphics::DirectWrite::DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            if let Ok(ellipsis) = self.dwrite_factory.CreateEllipsisTrimmingSign(&fmt) {
                let _ = fmt.SetTrimming(&trim, &ellipsis);
            }
            Ok(fmt)
        }
    }

    /// Returns a cached monospace chip text format (Cascadia Mono SemiBold, leading aligned).
    pub(crate) fn cached_mono_text_format(&self, size: f32) -> Result<IDWriteTextFormat> {
        self.cached_text_format_with_mono(size, true, true, 1)
    }

    pub(crate) fn cached_text_format_with_mono(
        &self,
        size: f32,
        bold: bool,
        mono: bool,
        align: u8,
    ) -> Result<IDWriteTextFormat> {
        let locale = opentaskbar_core::i18n::language();
        let key = ((size * 16.0).round() as u16, bold, mono, align, locale);
        if let Some(cached) = with_text_formats(|cache| cache.get_mut(&key).cloned()) {
            return Ok(cached);
        }
        let family = if mono {
            std::borrow::Cow::Borrowed("Cascadia Mono")
        } else {
            std::borrow::Cow::Owned(design::fonts::dwrite_ui_family_for_weight(if bold {
                600
            } else {
                500
            }))
        };
        unsafe {
            let fmt = self.dwrite_factory.CreateTextFormat(
                &HSTRING::from(family.as_ref()),
                design::fonts::collection_for(&family).as_ref(),
                if bold {
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_MEDIUM
                },
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                &HSTRING::from(locale),
            )?;
            let al = match align {
                1 => windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_LEADING,
                2 => windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_TRAILING,
                _ => DWRITE_TEXT_ALIGNMENT_CENTER,
            };
            fmt.SetTextAlignment(al)?;
            fmt.SetReadingDirection(if opentaskbar_core::i18n::direction_for(locale).is_rtl() {
                windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            } else {
                windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            })?;
            fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            fmt.SetWordWrapping(
                windows::Win32::Graphics::DirectWrite::DWRITE_WORD_WRAPPING_NO_WRAP,
            )?;
            let trim = windows::Win32::Graphics::DirectWrite::DWRITE_TRIMMING {
                granularity:
                    windows::Win32::Graphics::DirectWrite::DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            if let Ok(ellipsis) = self.dwrite_factory.CreateEllipsisTrimmingSign(&fmt) {
                let _ = fmt.SetTrimming(&trim, &ellipsis);
            }
            with_text_formats(|cache| cache.insert(key, fmt.clone()));
            Ok(fmt)
        }
    }

    /// Horizontal auto-hide slide for left/right docks.
    pub fn set_root_offset_x(&self, offset_x_px: f32) {
        unsafe {
            let v = offset_x_px;
            if v.is_finite() && self.root_x.get() != Some(v) && self.root.SetOffsetX2(v).is_ok() {
                self.root_x.set(Some(v));
                self.dirty.set(true);
            }
        }
    }
}

/// Capsule border width snapped to whole pixels (at least one), `0` for no border.
fn border_px(width_dips: f32, dpi: f32) -> f32 {
    if width_dips > 0.0 {
        (width_dips.min(8.0) * dpi).round().max(1.0)
    } else {
        0.0
    }
}

/// Pixels the sky and ambient clips stay inside the capsule so its border remains on top;
/// `0` when the chrome draws no border.
pub(crate) fn capsule_clip_inset_px(
    width_dips: f32,
    dpi: f32,
    background: SurfaceBackground,
    glass_host_active: bool,
) -> f32 {
    let hidden = matches!(
        background,
        SurfaceBackground::None | SurfaceBackground::TrueBlack
    ) || (glass_host_active && background == SurfaceBackground::Glass);
    if hidden {
        0.0
    } else {
        border_px(width_dips, dpi)
    }
}

impl DcompEngine {
    /// Draws the Dynamic Island capsule (Notch: top-flush with rounded bottom corners,
    /// Floating: fully rounded pill), border, symmetric `‹`/`›` navigation, clickable page
    /// dots, the compact expand chevron and the Strip layout hairline dividers.
    /// Draws the capsule into a long-lived slot, reusing its texture while the
    /// size stays inside the same capacity step. Returns whether a new surface
    /// was allocated (the caller must then set it as the visual's content).
    pub(crate) fn create_island_chrome_surface_into(
        &self,
        slot: &mut Option<OwnedSurface>,
        r: &IslandChromeRender<'_>,
    ) -> Result<bool> {
        self.with_island_chrome_paint(r, |width, height, paint| {
            OwnedSurface::draw_into_context(slot, self, width, height, |dc| paint(dc))
        })
    }

    /// Share the production capsule painter with offscreen contrast checks.
    pub(crate) fn with_island_chrome_paint<T>(
        &self,
        r: &IslandChromeRender<'_>,
        draw: impl FnOnce(u32, u32, &mut dyn FnMut(&ID2D1DeviceContext) -> Result<()>) -> Result<T>,
    ) -> Result<T> {
        let pal = design::active_palette(r.is_dark);
        let dpi = r.dpi.max(0.5);
        let (w_px, h_px) = if let Some(shape) = r.attached {
            let (tw, th) = shape.total_size();
            (surface_px(tw, dpi), surface_px(th, dpi))
        } else {
            (
                surface_px(r.width_dips, dpi),
                surface_px(r.height_dips, dpi),
            )
        };
        let ink = r.system_colors.map_or(
            if r.is_dark {
                (0xff_u8, 0xff_u8, 0xff_u8)
            } else {
                (0x18_u8, 0x18_u8, 0x1b_u8)
            },
            |(text, _)| text,
        );
        let primary = r.system_colors.map_or(pal.text_primary, |(text, _)| text);
        let secondary = r.system_colors.map_or(pal.text_secondary, |(text, _)| text);
        let fmt_line = match r.lyric_pill {
            Some(_) if r.minimal => {
                Some(self.cached_text_format(design::fonts::scaled_size(11.5), true, 0)?)
            }
            _ => None,
        };

        draw(w_px, h_px, &mut |dc| unsafe {
            let prev = set_dpi_transform(dc, dpi);
            // Edges and border on whole pixels, so fractional scales keep all four sides even.
            let w = w_px as f32 / dpi;
            let h = h_px as f32 / dpi;
            let stroke = if r.system_colors.is_some() {
                border_px(r.border_width_dips.max(1.0), dpi) / dpi
            } else {
                border_px(r.border_width_dips, dpi) / dpi
            };
            let radius = r.radius_dips.clamp(0.0, (h * 0.5).min(w * 0.5));
            let fill_rgb = if let Some((_, background)) = r.system_colors {
                background
            } else if r.background == SurfaceBackground::TrueBlack {
                (0_u8, 0_u8, 0_u8)
            } else {
                r.fill_rgb
            };
            let fill_alpha = if r.system_colors.is_some() {
                1.0
            } else {
                match r.background {
                    SurfaceBackground::None => 0.0,
                    // General opacity: Solid/TrueBlack capsules honour the island
                    // opacity instead of forcing an opaque fill.
                    SurfaceBackground::Solid | SurfaceBackground::TrueBlack => {
                        r.opacity.clamp(0.1, 1.0)
                    }
                    SurfaceBackground::Glass | SurfaceBackground::Unknown
                        if r.glass_host_active =>
                    {
                        0.0
                    }
                    SurfaceBackground::Glass | SurfaceBackground::Unknown => {
                        r.opacity.clamp(0.1, 1.0)
                    }
                }
            };
            let inset = stroke * 0.5;
            if let Some(shape) = r.attached {
                let fill_geo = design::attached_island::build_attached_geometry(
                    &self.d2d_factory,
                    shape,
                    0.0,
                    (0.0, 0.0),
                    true,
                )?;
                if fill_alpha > 0.0 {
                    let bg = dc.CreateSolidColorBrush(
                        &color_rgba(fill_rgb.0, fill_rgb.1, fill_rgb.2, fill_alpha),
                        None,
                    )?;
                    dc.FillGeometry(&fill_geo, &bg, None);
                }
                if stroke > 0.0
                    && (r.system_colors.is_some()
                        || (r.background != SurfaceBackground::None
                            && r.background != SurfaceBackground::TrueBlack
                            && !(r.glass_host_active && r.background == SurfaceBackground::Glass)))
                {
                    let (border, bd_alpha) = if r.system_colors.is_some() {
                        (ink, 1.0)
                    } else {
                        (r.border_rgb, if r.is_dark { 0.14 } else { 0.12 })
                    };
                    let bd = dc.CreateSolidColorBrush(
                        &color_rgba(border.0, border.1, border.2, bd_alpha),
                        None,
                    )?;
                    // Open contour leaves the attached taskbar/screen edge completely borderless.
                    let border_geo = design::attached_island::build_attached_geometry(
                        &self.d2d_factory,
                        shape,
                        inset,
                        (0.0, 0.0),
                        false,
                    )?;
                    dc.DrawGeometry(&border_geo, &bd, stroke, None);
                }
                if !shape.edge.is_vertical() {
                    let mut body_tx = Matrix3x2::default();
                    dc.GetTransform(&mut body_tx);
                    body_tx.M31 += shape.shoulder_radius_dips * dpi;
                    dc.SetTransform(&body_tx);
                }
            } else {
                // Notch: extend the rounded rect above the surface so only the bottom
                // corners are rounded and the top edge stays razor-flat at y = 0.
                let capsule = D2D1_ROUNDED_RECT {
                    rect: opentaskbar_design::d2d::d2d_rect(
                        inset,
                        if r.top_flush { -radius } else { inset },
                        w - inset,
                        h - inset,
                    ),
                    radiusX: radius,
                    radiusY: radius,
                };
                if fill_alpha > 0.0 {
                    let bg = dc.CreateSolidColorBrush(
                        &color_rgba(fill_rgb.0, fill_rgb.1, fill_rgb.2, fill_alpha),
                        None,
                    )?;
                    dc.FillRoundedRectangle(&capsule, &bg);
                }
                if stroke > 0.0
                    && (r.system_colors.is_some()
                        || (r.background != SurfaceBackground::None
                            && r.background != SurfaceBackground::TrueBlack
                            && !(r.glass_host_active && r.background == SurfaceBackground::Glass)))
                {
                    let (border, bd_alpha) = if r.system_colors.is_some() {
                        (ink, 1.0)
                    } else {
                        (r.border_rgb, if r.is_dark { 0.14 } else { 0.12 })
                    };
                    let bd = dc.CreateSolidColorBrush(
                        &color_rgba(border.0, border.1, border.2, bd_alpha),
                        None,
                    )?;
                    dc.DrawRoundedRectangle(&capsule, &bd, stroke, None);
                }
            }

            let show_nav = !r.minimal && !r.bare && r.controls_visible;
            // Strip layout: one physical-pixel hairlines between packed widgets.
            // Strip dividers belong to the widgets, not the control chrome: keep
            // them visible even while nav chevrons/dots are hover-hidden.
            if !r.minimal && !r.bare && !r.dividers_dips.is_empty() {
                let header = r.layout.chip_top + r.layout.chip_h;
                let div = dc.CreateSolidColorBrush(
                    &color_rgba(
                        ink.0,
                        ink.1,
                        ink.2,
                        if r.system_colors.is_some() {
                            1.0
                        } else if r.is_dark {
                            0.16
                        } else {
                            0.14
                        },
                    ),
                    None,
                )?;
                for x in r.dividers_dips {
                    let (left, right) = hairline_bounds_dips(*x, dpi);
                    dc.FillRectangle(
                        &opentaskbar_design::d2d::d2d_rect(
                            left,
                            r.layout.chip_top + 8.0,
                            right,
                            (header - 8.0).max(r.layout.chip_top + 9.0),
                        ),
                        &div,
                    );
                }
            }

            let draw_btn =
                |btn: IslandButton, rect: (f32, f32, f32, f32), glyph: &str| -> Result<()> {
                    let is_pressed = r.pressed_btn == Some(btn);
                    let is_hovered = r.hovered_btn == Some(btn);
                    let (l, t, rr, b) = rect;
                    if is_pressed || is_hovered {
                        let alpha = if r.system_colors.is_some() {
                            1.0
                        } else if is_pressed {
                            0.16
                        } else if r.is_dark {
                            0.10
                        } else {
                            0.08
                        };
                        let hb = dc
                            .CreateSolidColorBrush(&color_rgba(ink.0, ink.1, ink.2, alpha), None)?;
                        let br = island_geo::BUTTON_RADIUS_DIPS.max(6.0);
                        dc.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: opentaskbar_design::d2d::d2d_rect(l, t, rr, b),
                                radiusX: br,
                                radiusY: br,
                            },
                            &hb,
                        );
                    }
                    draw_fluent_str_d2d(
                        self,
                        dc,
                        glyph,
                        opentaskbar_design::d2d::d2d_rect(l, t, rr, b),
                        12.0,
                        r.system_colors
                            .filter(|_| is_hovered || is_pressed)
                            .map_or(primary, |(_, background)| background),
                        if r.system_colors.is_some() {
                            1.0
                        } else if is_hovered || is_pressed {
                            0.98
                        } else {
                            0.78
                        },
                    )
                };

            if show_nav && let Some(rect) = r.layout.prev {
                draw_btn(
                    IslandButton::Prev,
                    rect,
                    icons::glyph_for_icon(AppIcon::ChevronLeft),
                )?;
            }
            if show_nav && let Some(rect) = r.layout.next {
                draw_btn(
                    IslandButton::Next,
                    rect,
                    icons::glyph_for_icon(AppIcon::ChevronRight),
                )?;
            }
            if show_nav
                && r.show_pin
                && let Some(rect) = r.layout.pin
            {
                // Pin (E718) / pinned fill (E841).
                let glyph = if r.pinned { "\u{E841}" } else { "\u{E718}" };
                draw_btn(IslandButton::Pin, rect, glyph)?;
            }
            if show_nav && let Some(rect) = r.layout.expand {
                // Segoe Fluent / MDL2: U+E70E = ChevronUp (collapse), U+E70D = ChevronDown (expand).
                let glyph = if r.expanded { "\u{E70E}" } else { "\u{E70D}" };
                draw_btn(IslandButton::Expand, rect, glyph)?;
            }
            if show_nav && let Some(rect) = r.layout.maximize {
                // Segoe Fluent / MDL2 ChromeMaximize and ChromeRestore.
                let glyph = if r.maximized { "\u{E923}" } else { "\u{E922}" };
                draw_btn(IslandButton::Maximize, rect, glyph)?;
            }

            // Page indicator: 6 DIP dots, the active page a 14×6 DIP pill.
            let dots = if show_nav {
                r.layout.dots.as_slice()
            } else {
                &[]
            };
            for (page, (l, t, rr, b)) in dots {
                let active = *page == r.current_page;
                let hovered = r.hovered_btn == Some(IslandButton::Dot(*page as u8));
                if let Some((text, background)) = r.system_colors
                    && hovered
                {
                    let outer = D2D1_ROUNDED_RECT {
                        rect: opentaskbar_design::d2d::d2d_rect(
                            l - 2.0,
                            t - 2.0,
                            rr + 2.0,
                            b + 2.0,
                        ),
                        radiusX: (b - t) * 0.5 + 2.0,
                        radiusY: (b - t) * 0.5 + 2.0,
                    };
                    let inner = D2D1_ROUNDED_RECT {
                        rect: opentaskbar_design::d2d::d2d_rect(*l, *t, *rr, *b),
                        radiusX: (b - t) * 0.5,
                        radiusY: (b - t) * 0.5,
                    };
                    let ink =
                        dc.CreateSolidColorBrush(&color_rgba(text.0, text.1, text.2, 1.0), None)?;
                    let fill = dc.CreateSolidColorBrush(
                        &color_rgba(background.0, background.1, background.2, 1.0),
                        None,
                    )?;
                    dc.FillRoundedRectangle(&outer, &ink);
                    dc.FillRoundedRectangle(&inner, &fill);
                    continue;
                }
                let (color, alpha) = if active {
                    (primary, 0.92)
                } else if hovered {
                    (primary, 0.62)
                } else {
                    (secondary, 0.38)
                };
                let alpha = if r.system_colors.is_some() {
                    1.0
                } else {
                    alpha
                };
                let brush =
                    dc.CreateSolidColorBrush(&color_rgba(color.0, color.1, color.2, alpha), None)?;
                let dot_r = (b - t) * 0.5;
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: opentaskbar_design::d2d::d2d_rect(*l, *t, *rr, *b),
                        radiusX: dot_r,
                        radiusY: dot_r,
                    },
                    &brush,
                );
            }

            let wave_on = r.waveform_active;
            if r.minimal {
                // Slim resting capsule: `line [waveform]`, symmetric side reserves.
                let pad = (radius * 0.55).clamp(10.0, 16.0);
                let side: f32 = if wave_on { 22.0 } else { 0.0 };
                if let (Some(text), Some(fmt)) = (r.lyric_pill, fmt_line.as_ref())
                    && !text.is_empty()
                {
                    let left = pad + side + if side > 0.0 { 4.0 } else { 0.0 };
                    let right = (w - left).max(left + 1.0);
                    let wtxt: Vec<u16> = text.encode_utf16().collect();
                    if let Ok(text_layout) =
                        self.dwrite_factory
                            .CreateTextLayout(&wtxt, fmt, right - left, h.max(1.0))
                    {
                        let brush = dc.CreateSolidColorBrush(
                            &color_rgba(
                                primary.0,
                                primary.1,
                                primary.2,
                                if r.system_colors.is_some() { 1.0 } else { 0.94 },
                            ),
                            None,
                        )?;
                        dc.DrawTextLayout(
                            Vector2 { X: left, Y: 0.0 },
                            &text_layout,
                            &brush,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                }
            }
            dc.SetTransform(&prev);
            Ok(())
        })
    }

    /// Transient Dynamic Island overlay drawn into the single lazily allocated overlay node:
    /// N1 system HUD pill (icon, title and a smooth
    /// progress bar or badge) and O5 notification pill (app badge, title, one-line body, `×`).
    /// The capsule background comes from the chrome surface underneath.
    pub fn create_island_overlay_surface(
        &self,
        r: &IslandOverlayRender<'_>,
    ) -> Result<IDCompositionSurface> {
        let pal = design::active_palette(r.is_dark);
        let dpi = r.dpi.max(0.5);
        let layout = r.layout;
        let w_px = surface_px(layout.width, dpi);
        let h_px = surface_px(layout.height, dpi);
        let ink = if r.is_dark {
            (0xff_u8, 0xff_u8, 0xff_u8)
        } else {
            (0x00_u8, 0x00_u8, 0x00_u8)
        };
        let fmt_small = self.cached_text_format(design::fonts::scaled_size(10.5), false, 1)?;
        let fmt_title = self.cached_text_format(
            design::fonts::scaled_role_size(design::tokens::TypeRole::SectionHeader),
            true,
            1,
        )?;
        let fmt_body = self.cached_text_format(design::fonts::scaled_size(11.0), false, 1)?;
        let fmt_value = self.cached_text_format(design::fonts::scaled_size(11.0), true, 2)?;
        let fmt_button = self.cached_text_format(design::fonts::scaled_size(11.0), true, 0)?;
        let fmt_badge = self.cached_text_format(design::fonts::scaled_size(14.0), true, 0)?;
        let accent = pal.widget_accent;

        self.draw_surface(w_px, h_px, |dc, _w, _h| unsafe {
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
            let rect = |rc: (f32, f32, f32, f32)| {
                opentaskbar_design::d2d::d2d_rect(rc.0, rc.1, rc.2, rc.3)
            };
            let rounded = |rc: D2D_RECT_F, radius: f32| D2D1_ROUNDED_RECT {
                rect: rc,
                radiusX: radius,
                radiusY: radius,
            };
            let p_brush = dc.CreateSolidColorBrush(
                &color_rgba(
                    pal.text_primary.0,
                    pal.text_primary.1,
                    pal.text_primary.2,
                    0.98,
                ),
                None,
            )?;
            let s_brush = dc.CreateSolidColorBrush(
                &color_rgba(
                    pal.text_secondary.0,
                    pal.text_secondary.1,
                    pal.text_secondary.2,
                    0.92,
                ),
                None,
            )?;
            let accent_fg = design::tokens::Rgba::from_rgb(accent.0, accent.1, accent.2)
                .best_foreground(design::active_accent_text(), 4.5);
            let accent_fg_brush = dc.CreateSolidColorBrush(
                &color_rgba(accent_fg.r, accent_fg.g, accent_fg.b, 0.98),
                None,
            )?;
            let draw_text =
                |text: &str,
                 fmt: &IDWriteTextFormat,
                 rc: D2D_RECT_F,
                 brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush| {
                    if text.is_empty() {
                        return;
                    }
                    let wtxt: Vec<u16> = text.encode_utf16().collect();
                    if let Ok(text_layout) = self.dwrite_factory.CreateTextLayout(
                        &wtxt,
                        fmt,
                        (rc.right - rc.left).max(1.0),
                        (rc.bottom - rc.top).max(1.0),
                    ) {
                        dc.DrawTextLayout(
                            Vector2 {
                                X: rc.left,
                                Y: rc.top,
                            },
                            &text_layout,
                            brush,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                };
            // Tinted disc behind the leading icon / badge.
            let icon_disc = |tint: Rgb, alpha: f32| -> Result<()> {
                let (l, t, rr, b) = layout.icon;
                let radius = ((rr - l).min(b - t) * 0.5).max(1.0);
                let brush =
                    dc.CreateSolidColorBrush(&color_rgba(tint.0, tint.1, tint.2, alpha), None)?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: (l + rr) * 0.5,
                            Y: (t + b) * 0.5,
                        },
                        radiusX: radius,
                        radiusY: radius,
                    },
                    &brush,
                );
                Ok(())
            };

            match &r.content {
                IslandOverlayContent::Hud {
                    icon,
                    title,
                    subtitle,
                    progress,
                    accent_rgb,
                } => {
                    let tint = accent_rgb.unwrap_or(accent);
                    icon_disc(tint, if r.is_dark { 0.22 } else { 0.16 })?;
                    draw_fluent_str_d2d(self, dc, icon, rect(layout.icon), 15.0, tint, 0.98)?;
                    draw_text(title, &fmt_title, rect(layout.title), &p_brush);
                    match (progress.filter(|p| p.is_finite()), layout.progress) {
                        (Some(level), Some(bar)) => {
                            draw_text(subtitle, &fmt_value, rect(layout.subtitle), &s_brush);
                            let bar = rect(bar);
                            let radius = ((bar.bottom - bar.top) * 0.5).max(1.0);
                            let track = dc.CreateSolidColorBrush(
                                &color_rgba(
                                    ink.0,
                                    ink.1,
                                    ink.2,
                                    if r.is_dark { 0.16 } else { 0.10 },
                                ),
                                None,
                            )?;
                            dc.FillRoundedRectangle(&rounded(bar, radius), &track);
                            let fill_w = (bar.right - bar.left) * level.clamp(0.0, 1.0);
                            if fill_w >= 1.0 {
                                let fill = dc.CreateSolidColorBrush(
                                    &color_rgba(tint.0, tint.1, tint.2, 0.96),
                                    None,
                                )?;
                                dc.FillRoundedRectangle(
                                    &rounded(
                                        opentaskbar_design::d2d::d2d_rect(
                                            bar.left,
                                            bar.top,
                                            bar.left + fill_w.max(radius * 2.0),
                                            bar.bottom,
                                        ),
                                        radius,
                                    ),
                                    &fill,
                                );
                            }
                        }
                        _ if !subtitle.is_empty() => {
                            // Badge pill (Caps Lock, keyboard layout, network, Bluetooth).
                            let mut badge = rect(layout.subtitle);
                            let text_w = subtitle.chars().count() as f32 * 6.4 + 16.0;
                            badge.left = (badge.right - text_w).max(badge.left);
                            let badge_brush = dc.CreateSolidColorBrush(
                                &color_rgba(
                                    tint.0,
                                    tint.1,
                                    tint.2,
                                    if r.is_dark { 0.24 } else { 0.16 },
                                ),
                                None,
                            )?;
                            let radius = ((badge.bottom - badge.top) * 0.5).max(1.0);
                            dc.FillRoundedRectangle(&rounded(badge, radius), &badge_brush);
                            draw_text(subtitle, &fmt_button, badge, &p_brush);
                        }
                        _ => {}
                    }
                }
                IslandOverlayContent::Notification {
                    app_name,
                    title,
                    body,
                } => {
                    icon_disc(accent, 0.92)?;
                    let initial: String = app_name
                        .chars()
                        .find(|c| c.is_alphanumeric())
                        .map(|c| c.to_uppercase().collect())
                        .unwrap_or_else(|| "\u{2022}".to_owned());
                    draw_text(&initial, &fmt_badge, rect(layout.icon), &accent_fg_brush);
                    draw_text(app_name, &fmt_small, rect(layout.subtitle), &s_brush);
                    draw_text(title, &fmt_title, rect(layout.title), &p_brush);
                    draw_text(body, &fmt_body, rect(layout.body), &s_brush);
                }
            }

            for (button, rc) in &layout.buttons {
                let hovered = r.hovered == Some(*button);
                let pressed = r.pressed == Some(*button);
                let rc = rect(*rc);
                if hovered || pressed {
                    let alpha = if pressed { 0.18 } else { 0.10 };
                    let hb =
                        dc.CreateSolidColorBrush(&color_rgba(ink.0, ink.1, ink.2, alpha), None)?;
                    let radius = ((rc.right - rc.left).min(rc.bottom - rc.top) * 0.5).max(1.0);
                    dc.FillRoundedRectangle(&rounded(rc, radius), &hb);
                }
                draw_text(&button.label(), &fmt_button, rc, &p_brush);
            }
            dc.SetTransform(&prev);
            Ok(())
        })
    }

    /// Rich expanded Dynamic Island card: localized title, bold headline metric, subtitle,
    /// up to four stat rows with rounded progress bars and up to three quick actions plus
    /// an "open full flyout" button. Geometry comes from `IslandDetailLayout` so the
    /// island's hit testing always matches what is drawn.
    /// Draws the expanded detail card into a long-lived slot, reusing its
    /// texture while the size stays inside the same capacity step.
    pub(crate) fn create_island_detail_surface_into(
        &self,
        slot: &mut Option<OwnedSurface>,
        r: &IslandDetailRender<'_>,
    ) -> Result<bool> {
        self.with_island_detail_paint(r, |width, height, paint| {
            OwnedSurface::draw_into_context(slot, self, width, height, |dc| paint(dc))
        })
    }

    /// Shares the detail painter between composition surfaces and offscreen verification.
    pub(crate) fn with_island_detail_paint<T>(
        &self,
        r: &IslandDetailRender<'_>,
        draw: impl FnOnce(u32, u32, &mut dyn FnMut(&ID2D1DeviceContext) -> Result<()>) -> Result<T>,
    ) -> Result<T> {
        let mut pal = design::active_palette(r.is_dark);
        if let Some((text, background)) = r.system_colors {
            pal.text_primary = text;
            pal.text_secondary = text;
            pal.surface = background;
            pal.elevated = background;
            pal.hover = background;
            pal.border_rgb = text;
            pal.sep_rgb = text;
            pal.accent = text;
            pal.widget_accent = text;
            pal.widget_blue = text;
            pal.selected_fill = text;
            pal.selected_stroke = text;
            pal.selected_fg = background;
            pal.success = text;
            pal.warning = text;
            pal.danger = text;
            pal.danger_fg = text;
        }
        let dpi = r.dpi.max(0.5);
        let layout = r.layout;
        let (pl, pt, pr, pb) = layout.panel;
        let panel_w = (pr - pl).max(1.0);
        let panel_h = (pb - pt).max(1.0);
        let w_px = surface_px(panel_w, dpi);
        let h_px = surface_px(panel_h, dpi);
        let ink = r.system_colors.map_or(
            if r.is_dark {
                (0xff, 0xff, 0xff)
            } else {
                (0, 0, 0)
            },
            |(text, _)| text,
        );
        let fmt_title = self.cached_text_format(design::fonts::scaled_size(11.0), true, 1)?;
        let fmt_sub = self.cached_text_format(design::fonts::scaled_size(11.0), false, 1)?;
        let fmt_label = self.cached_text_format(design::fonts::scaled_size(11.0), false, 1)?;
        let fmt_value = self.cached_text_format(design::fonts::scaled_size(11.0), true, 2)?;
        let fmt_button = self.cached_text_format(design::fonts::scaled_size(12.0), true, 0)?;
        let accent = pal.widget_accent;
        let accent_text = r.system_colors.map_or_else(
            || {
                design::tokens::Rgba::from_rgb(accent.0, accent.1, accent.2)
                    .best_foreground(design::active_accent_text(), 4.5)
            },
            |(_, background)| {
                design::tokens::Rgba::from_rgb(background.0, background.1, background.2)
            },
        );

        self.draw_island_detail(draw, w_px, h_px, |dc| unsafe {
            let prev = set_dpi_transform(dc, dpi);
            // Island-local rect -> panel-local rect.
            let local = |rect: (f32, f32, f32, f32)| opentaskbar_design::d2d::d2d_rect(rect.0 - pl, rect.1 - pt, rect.2 - pl, rect.3 - pt);
            let rounded = |rect: D2D_RECT_F, radius: f32| D2D1_ROUNDED_RECT {
                rect,
                radiusX: radius,
                radiusY: radius,
            };
            let p_brush = dc.CreateSolidColorBrush(
                &color_rgba(
                    pal.text_primary.0,
                    pal.text_primary.1,
                    pal.text_primary.2,
                    if r.system_colors.is_some() { 1.0 } else { 0.98 },
                ),
                None,
            )?;
            let s_brush = dc.CreateSolidColorBrush(
                &color_rgba(
                    pal.text_secondary.0,
                    pal.text_secondary.1,
                    pal.text_secondary.2,
                    if r.system_colors.is_some() { 1.0 } else { 0.92 },
                ),
                None,
            )?;
            let draw_text =
                |text: &str,
                 fmt: &IDWriteTextFormat,
                 rect: D2D_RECT_F,
                 brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush| {
                    if text.is_empty() {
                        return;
                    }
                    let wtxt: Vec<u16> = text.encode_utf16().collect();
                    if let Ok(text_layout) = self.dwrite_factory.CreateTextLayout(
                        &wtxt,
                        fmt,
                        (rect.right - rect.left).max(1.0),
                        (rect.bottom - rect.top).max(1.0),
                    ) {
                        dc.DrawTextLayout(
                            Vector2 {
                                X: rect.left,
                                Y: rect.top,
                            },
                            &text_layout,
                            brush,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                };

            // Recolored per shape instead of allocating a brush for each one.
            let scratch = dc.CreateSolidColorBrush(&color_rgba(0, 0, 0, 0.0), None)?;
            let draw_action_button =
                |idx: usize, rc: D2D_RECT_F, label: &str, primary: bool| -> Result<()> {
                    let hovered = r.hovered_button == Some(idx);
                    let pressed = r.pressed_button == Some(idx);
                    let (fill, text_color) = if r.system_colors.is_some() && (primary || hovered || pressed) {
                        (color_rgba(ink.0, ink.1, ink.2, 1.0),
                         Some(color_rgba(accent_text.r, accent_text.g, accent_text.b, 1.0)))
                    } else if primary {
                        let alpha = if pressed {
                            0.78
                        } else if hovered {
                            1.0
                        } else {
                            0.90
                        };
                        let text = color_rgba(accent_text.r, accent_text.g, accent_text.b, 0.98);
                        (color_rgba(accent.0, accent.1, accent.2, alpha), Some(text))
                    } else {
                        let alpha = match (pressed, hovered, r.is_dark) {
                            (true, _, true) => 0.20,
                            (true, _, false) => 0.15,
                            (false, true, true) => 0.14,
                            (false, true, false) => 0.10,
                            (false, false, true) => 0.08,
                            (false, false, false) => 0.06,
                        };
                        (color_rgba(ink.0, ink.1, ink.2, alpha), None)
                    };
                    scratch.SetColor(&fill);
                    dc.FillRoundedRectangle(&rounded(rc, 8.0), &scratch);
                    let border = if r.system_colors.is_some() {
                        color_rgba(ink.0, ink.1, ink.2, 1.0)
                    } else if primary {
                        color_rgba(0xff, 0xff, 0xff, if hovered { 0.24 } else { 0.14 })
                    } else {
                        color_rgba(ink.0, ink.1, ink.2, if r.is_dark { 0.14 } else { 0.12 })
                    };
                    let stroke_rc = opentaskbar_design::d2d::d2d_rect(rc.left + 0.5, rc.top + 0.5, rc.right - 0.5, rc.bottom - 0.5);
                    scratch.SetColor(&border);
                    dc.DrawRoundedRectangle(&rounded(stroke_rc, 7.5), &scratch, 1.0, None);
                    if r.system_colors.is_some() && (hovered || pressed) {
                        // The inset outline distinguishes interaction states even when
                        // Windows supplies only a foreground and background colour.
                        let inset = if pressed { 3.5 } else { 2.0 };
                        if rc.right - rc.left > inset * 2.0 && rc.bottom - rc.top > inset * 2.0 {
                            let inner = opentaskbar_design::d2d::d2d_rect(
                                rc.left + inset,
                                rc.top + inset,
                                rc.right - inset,
                                rc.bottom - inset,
                            );
                            scratch.SetColor(&color_rgba(accent_text.r, accent_text.g, accent_text.b, 1.0));
                            dc.DrawRoundedRectangle(&rounded(inner, 5.0), &scratch, 1.0, None);
                        }
                    }
                    let text_brush = match text_color {
                        Some(color) => {
                            scratch.SetColor(&color);
                            &scratch
                        }
                        None => &p_brush,
                    };
                    let pad_x = 12.0_f32.min((rc.right - rc.left - 8.0).max(0.0) * 0.5);
                    draw_text(
                        label,
                        &fmt_button,
                        opentaskbar_design::d2d::d2d_rect(rc.left + pad_x, rc.top, rc.right - pad_x, rc.bottom),
                        text_brush,
                    );
                    Ok(())
                };

            let compact_quotes = r
                .quotes
                .filter(|_| matches!(r.spec.widget_id.as_str(), "crypto" | "currency"));
            if r.spec.empty.is_some() || compact_quotes.is_some() {
                let mut paint = Ink::new(self, dc, (pl, pt), r.is_dark)?;
                paint.pal = pal;
                if let Some(empty) = &r.spec.empty {
                    paint.empty_card(&r.spec.title, empty, layout)?;
                } else if let Some(quotes) = compact_quotes {
                    paint.compact_quote_card(r.spec, quotes, layout)?;
                }
                for (idx, rect) in layout.buttons.iter().enumerate() {
                    match r.spec.actions.get(idx) {
                        Some(action) if action.id == "unit" => {
                            let label = format!("{} \u{25BE}", action.label);
                            draw_action_button(idx, local(*rect), &label, false)?;
                        }
                        Some(action) => draw_action_button(
                            idx,
                            local(*rect),
                            &action.label,
                            action.primary,
                        )?,
                        None => {
                            draw_action_button(idx, local(*rect), r.open_full_label, false)?;
                        }
                    }
                }
                dc.SetTransform(&prev);
                return Ok(());
            }

            if let Some(detail) = r.spec.productivity.as_ref() {
                self.draw_productivity_detail(
                    dc,
                    detail,
                    &r.spec.title,
                    layout,
                    r.hovered_button,
                    r.pressed_button,
                    r.is_dark,
                )?;
                // Buttons after the card's own targets are the spec's actions, such as the
                // setup button of a paused Clipboard History.
                let first = detail.targets().len();
                for (idx, rect) in layout.buttons.iter().enumerate().skip(first) {
                    if let Some(action) = r.spec.actions.get(idx - first) {
                        draw_action_button(idx, local(*rect), &action.label, action.primary)?;
                    }
                }
                dc.SetTransform(&prev);
                return Ok(());
            }

            if let (Some(pack7), Some(p7)) = (r.pack7, layout.pack7.as_ref()) {
                use crate::dock::dcomp::IslandPack7Detail;

                let fmt_hd = self.cached_text_format(design::fonts::scaled_size(12.5), true, 1)?;
                let fmt_meta_r = self.cached_text_format(design::fonts::scaled_size(11.0), false, 2)?;
                let fmt_row_b = self.cached_text_format(design::fonts::scaled_size(12.0), true, 1)?;
                let fmt_row = self.cached_text_format(design::fonts::scaled_size(11.5), false, 1)?;
                let fmt_small = self.cached_text_format(design::fonts::scaled_size(10.5), false, 1)?;
                let fmt_small_c = self.cached_text_format(design::fonts::scaled_size(10.5), false, 0)?;
                let fmt_badge_c = self.cached_text_format(design::fonts::scaled_size(10.0), true, 0)?;
                let fmt_btn_c = self.cached_text_format(design::fonts::scaled_size(11.0), true, 0)?;
                let fill_brush = dc.CreateSolidColorBrush(
                    &color_rgba(ink.0, ink.1, ink.2, if r.is_dark { 0.06 } else { 0.05 }),
                    None,
                )?;
                let fill2_brush = dc.CreateSolidColorBrush(
                    &color_rgba(ink.0, ink.1, ink.2, if r.is_dark { 0.11 } else { 0.09 }),
                    None,
                )?;
                let hair_brush = dc.CreateSolidColorBrush(
                    &color_rgba(ink.0, ink.1, ink.2, 0.08),
                    None,
                )?;
                let muted_brush = dc.CreateSolidColorBrush(
                    &color_rgba(
                        pal.text_secondary.0,
                        pal.text_secondary.1,
                        pal.text_secondary.2,
                        0.72,
                    ),
                    None,
                )?;
                let accent_brush = dc.CreateSolidColorBrush(
                    &color_rgba(accent.0, accent.1, accent.2, 0.98),
                    None,
                )?;
                let accent_soft = dc.CreateSolidColorBrush(
                    &color_rgba(accent.0, accent.1, accent.2, 0.14),
                    None,
                )?;
                let accent_fg_brush = dc.CreateSolidColorBrush(
                    &color_rgba(accent_text.r, accent_text.g, accent_text.b, 0.98),
                    None,
                )?;
                let hd = local(p7.header);

                match pack7 {
                    IslandPack7Detail::Email(email) => {
                        let logo_x = hd.left + 9.0;
                        let hd_cy = (hd.top + hd.bottom) * 0.5;
                        let title_l = if !email.signed_out
                            || email.provider != crate::widgets::telemetry::EmailProvider::Generic
                        {
                            let _ = crate::dock::dcomp::draw_email_provider_mark(
                                dc,
                                logo_x,
                                hd_cy,
                                16.0,
                                email.provider,
                                pal.text_secondary,
                            );
                            hd.left + 24.0
                        } else {
                            hd.left
                        };
                        let name_w = (email.provider_name.chars().count() as f32 * 7.2 + 8.0)
                            .clamp(42.0, 96.0);
                        draw_text(
                            &email.provider_name,
                            &fmt_hd,
                            opentaskbar_design::d2d::d2d_rect(title_l, hd.top, (title_l + name_w).min(hd.right - 30.0), hd.bottom),
                            &p_brush,
                        );
                        let badge_r = hd.right;
                        let acct_r = if !email.signed_out {
                            // An unknown count must not read as a confirmed empty inbox.
                            let count = email.unread_count.unwrap_or(0);
                            let txt = email
                                .unread_count
                                .map_or_else(|| "–".to_owned(), |count| count.to_string());
                            let bw = (txt.chars().count() as f32 * 6.5 + 12.0).clamp(20.0, 36.0);
                            let bl = (badge_r - bw).max(title_l + name_w + 4.0);
                            let br = opentaskbar_design::d2d::d2d_rect(bl, hd_cy - 9.0, badge_r, hd_cy + 9.0);
                            dc.FillRoundedRectangle(
                                &rounded(br, 9.0),
                                if count > 0 { &accent_brush } else { &fill2_brush },
                            );
                            draw_text(
                                &txt,
                                &fmt_badge_c,
                                br,
                                if count > 0 { &accent_fg_brush } else { &muted_brush },
                            );
                            bl - 8.0
                        } else {
                            hd.right
                        };
                        let acct_l = title_l + name_w + 4.0;
                        if acct_r - acct_l > 24.0 {
                            draw_text(
                                &email.address,
                                &fmt_small,
                                opentaskbar_design::d2d::d2d_rect(acct_l, hd.top, acct_r, hd.bottom),
                                &muted_brush,
                            );
                        }

                        if email.signed_out {
                            if let Some(&icon_r) = p7.extra.first() {
                                let ir = local(icon_r);
                                dc.FillRoundedRectangle(&rounded(ir, 10.0), &fill_brush);
                                let _ = crate::dock::dcomp::draw_email_provider_mark(
                                    dc,
                                    (ir.left + ir.right) * 0.5,
                                    (ir.top + ir.bottom) * 0.5,
                                    18.0,
                                    crate::widgets::telemetry::EmailProvider::Generic,
                                    pal.text_secondary,
                                );
                                let text_l = ir.right + 12.0;
                                draw_text(
                                    &email.setup_title,
                                    &fmt_row_b,
                                    opentaskbar_design::d2d::d2d_rect(text_l, ir.top, hd.right, ir.top + 18.0),
                                    &p_brush,
                                );
                                draw_text(
                                    &email.setup_message,
                                    &fmt_small,
                                    opentaskbar_design::d2d::d2d_rect(text_l, ir.top + 18.0, hd.right, ir.top + 46.0),
                                    &s_brush,
                                );
                            }
                            if let Some(&btn_r) = layout.buttons.first() {
                                let br = local(btn_r);
                                let hovered = r.hovered_button == Some(0);
                                let pressed = r.pressed_button == Some(0);
                                let alpha = if pressed {
                                    0.85
                                } else if hovered {
                                    1.0
                                } else {
                                    0.94
                                };
                                let b = dc.CreateSolidColorBrush(
                                    &color_rgba(accent.0, accent.1, accent.2, alpha),
                                    None,
                                )?;
                                dc.FillRoundedRectangle(&rounded(br, 8.0), &b);
                                draw_text(&email.setup_button, &fmt_btn_c, br, &accent_fg_brush);
                            }
                        } else {
                            for (i, (row_data, &row_rect)) in
                                email.rows.iter().zip(&layout.rows).enumerate()
                            {
                                let rr = local(row_rect);
                                if i > 0 {
                                    dc.DrawLine(
                                        Vector2 { X: rr.left + 4.0, Y: rr.top },
                                        Vector2 { X: rr.right - 4.0, Y: rr.top },
                                        &hair_brush,
                                        1.0,
                                        None,
                                    );
                                }
                                let rcy = (rr.top + rr.bottom) * 0.5;
                                let av_cx = rr.left + 14.0;
                                let av_r = 13.0_f32;
                                let (ar, ag, ab) = row_data.avatar_rgb;
                                let av_bg = dc.CreateSolidColorBrush(
                                    &color_rgba(ar, ag, ab, 0.18),
                                    None,
                                )?;
                                let av_ring = dc.CreateSolidColorBrush(
                                    &color_rgba(ar, ag, ab, 0.28),
                                    None,
                                )?;
                                let av_txt = dc.CreateSolidColorBrush(
                                    &color_rgba(ar, ag, ab, 0.96),
                                    None,
                                )?;
                                let ell = D2D1_ELLIPSE {
                                    point: Vector2 { X: av_cx, Y: rcy },
                                    radiusX: av_r,
                                    radiusY: av_r,
                                };
                                dc.FillEllipse(&ell, &av_bg);
                                dc.DrawEllipse(&ell, &av_ring, 1.0, None);
                                draw_text(
                                    &row_data.initials,
                                    &fmt_badge_c,
                                    opentaskbar_design::d2d::d2d_rect(av_cx - av_r, rcy - av_r, av_cx + av_r, rcy + av_r),
                                    &av_txt,
                                );
                                let text_l = rr.left + 36.0;
                                let time_l = (rr.right - 74.0).max(text_l + 40.0);
                                draw_text(
                                    &row_data.sender,
                                    if row_data.unread { &fmt_row_b } else { &fmt_row },
                                    opentaskbar_design::d2d::d2d_rect(text_l, rr.top + 2.0, time_l - 6.0, rcy + 1.0),
                                    if row_data.unread { &p_brush } else { &s_brush },
                                );
                                draw_text(
                                    &row_data.subject,
                                    &fmt_small,
                                    opentaskbar_design::d2d::d2d_rect(text_l, rcy, time_l - 6.0, rr.bottom - 1.0),
                                    if row_data.unread { &s_brush } else { &muted_brush },
                                );
                                draw_text(
                                    &row_data.time_label,
                                    &fmt_meta_r,
                                    opentaskbar_design::d2d::d2d_rect(time_l, rr.top + 2.0, rr.right - 2.0, rcy + 2.0),
                                    &muted_brush,
                                );
                                if row_data.unread {
                                    dc.FillEllipse(
                                        &D2D1_ELLIPSE {
                                            point: Vector2 {
                                                X: rr.right - 5.0,
                                                Y: rcy + 7.0,
                                            },
                                            radiusX: 3.0,
                                            radiusY: 3.0,
                                        },
                                        &accent_brush,
                                    );
                                }
                            }
                            if let Some(foot_r) = p7.footer {
                                let fr = local(foot_r);
                                dc.DrawLine(
                                    Vector2 { X: fr.left, Y: fr.top },
                                    Vector2 { X: fr.right, Y: fr.top },
                                    &hair_brush,
                                    1.0,
                                    None,
                                );
                                draw_text(
                                    &email.folder_label,
                                    &fmt_small,
                                    opentaskbar_design::d2d::d2d_rect(fr.left, fr.top, (fr.left + 120.0).min(fr.right), fr.bottom),
                                    &muted_brush,
                                );
                                for (idx, (label, &br_raw)) in [
                                    email.open_inbox_label.as_str(),
                                    email.refresh_label.as_str(),
                                ]
                                .iter()
                                .zip(&layout.buttons)
                                .enumerate()
                                {
                                    let br = local(br_raw);
                                    if r.hovered_button == Some(idx)
                                        || r.pressed_button == Some(idx)
                                    {
                                        dc.FillRoundedRectangle(&rounded(br, 6.0), &fill_brush);
                                    }
                                    draw_text(label, &fmt_small_c, br, &s_brush);
                                }
                            }
                        }
                    }
                    IslandPack7Detail::Todo(todo) => {
                        draw_text(&todo.title, &fmt_hd, hd, &p_brush);
                        draw_text(&todo.remaining_label, &fmt_meta_r, hd, &muted_brush);
                        if todo.tasks.is_empty() {
                            draw_text(
                                &todo.empty_label,
                                &fmt_small_c,
                                local(p7.body),
                                &muted_brush,
                            );
                        } else {
                            for (i, (task, &rr_raw)) in
                                todo.tasks.iter().zip(&layout.rows).enumerate()
                            {
                                let rr = local(rr_raw);
                                let hovered = r.hovered_button == Some(i);
                                if hovered {
                                    dc.FillRoundedRectangle(&rounded(rr, 8.0), &fill_brush);
                                } else if i > 0 {
                                    dc.DrawLine(
                                        Vector2 { X: rr.left + 4.0, Y: rr.top },
                                        Vector2 { X: rr.right - 4.0, Y: rr.top },
                                        &hair_brush,
                                        1.0,
                                        None,
                                    );
                                }
                                let rcy = (rr.top + rr.bottom) * 0.5;
                                let ck = opentaskbar_design::d2d::d2d_rect(rr.left + 4.0, rcy - 8.0, rr.left + 20.0, rcy + 8.0);
                                if task.completed {
                                    dc.FillRoundedRectangle(&rounded(ck, 4.5), &accent_brush);
                                    dc.DrawLine(
                                        Vector2 { X: ck.left + 4.0, Y: rcy + 0.5 },
                                        Vector2 { X: ck.left + 7.0, Y: rcy + 3.5 },
                                        &accent_fg_brush,
                                        1.8,
                                        None,
                                    );
                                    dc.DrawLine(
                                        Vector2 { X: ck.left + 7.0, Y: rcy + 3.5 },
                                        Vector2 { X: ck.right - 3.5, Y: rcy - 3.5 },
                                        &accent_fg_brush,
                                        1.8,
                                        None,
                                    );
                                } else {
                                    dc.DrawRoundedRectangle(
                                        &rounded(ck, 4.5),
                                        &muted_brush,
                                        1.4,
                                        None,
                                    );
                                }
                                let txt_r = opentaskbar_design::d2d::d2d_rect(ck.right + 10.0, rr.top, rr.right - 6.0, rr.bottom);
                                draw_text(
                                    &task.title,
                                    &fmt_row,
                                    txt_r,
                                    if task.completed { &muted_brush } else { &p_brush },
                                );
                                if task.completed {
                                    let strike_w = (task.title.chars().count() as f32 * 6.2)
                                        .min((txt_r.right - txt_r.left).max(0.0));
                                    dc.DrawLine(
                                        Vector2 { X: txt_r.left, Y: rcy },
                                        Vector2 { X: txt_r.left + strike_w, Y: rcy },
                                        &muted_brush,
                                        1.0,
                                        None,
                                    );
                                }
                            }
                        }
                        if let Some(compose_raw) = p7.footer {
                            let cr = local(compose_raw);
                            let compose_idx = todo.tasks.len();
                            let hovered = r.hovered_button == Some(compose_idx);
                            dc.FillRoundedRectangle(
                                &rounded(cr, 10.0),
                                if hovered { &fill2_brush } else { &fill_brush },
                            );
                            let send_w = (todo.submit_label.chars().count() as f32 * 6.8 + 20.0)
                                .clamp(58.0, 96.0);
                            let send_r = opentaskbar_design::d2d::d2d_rect((cr.right - 4.0 - send_w).max(cr.left + 60.0), cr.top + 4.0, cr.right - 4.0, cr.bottom - 4.0);
                            draw_text(
                                &todo.placeholder,
                                &fmt_row,
                                opentaskbar_design::d2d::d2d_rect(cr.left + 10.0, cr.top, send_r.left - 8.0, cr.bottom),
                                &muted_brush,
                            );
                            dc.FillRoundedRectangle(&rounded(send_r, 7.0), &accent_brush);
                            draw_text(&todo.submit_label, &fmt_btn_c, send_r, &accent_fg_brush);
                        }
                    }
                    IslandPack7Detail::FileDrop(fd) => {
                        let title_w = (fd.title.chars().count() as f32 * 7.2 + 8.0).clamp(52.0, 110.0);
                        draw_text(
                            fd.title,
                            &fmt_hd,
                            opentaskbar_design::d2d::d2d_rect(hd.left, hd.top, (hd.left + title_w).min(hd.right - 64.0), hd.bottom),
                            &p_brush,
                        );
                        draw_text(
                            &fd.count_label,
                            &fmt_small,
                            opentaskbar_design::d2d::d2d_rect(hd.left + title_w + 4.0, hd.top, (hd.right - 64.0).max(hd.left + title_w + 10.0), hd.bottom),
                            &muted_brush,
                        );
                        if let Some(&clear_raw) = layout.buttons.first() {
                            let cr = local(clear_raw);
                            if !fd.files.is_empty() && r.hovered_button == Some(0) {
                                dc.FillRoundedRectangle(&rounded(cr, 6.0), &fill_brush);
                            }
                            draw_text(
                                fd.clear_label,
                                &fmt_meta_r,
                                cr,
                                if fd.files.is_empty() {
                                    &muted_brush
                                } else {
                                    &s_brush
                                },
                            );
                        }
                        if let Some(&drop_raw) = p7.extra.first() {
                            let dr = local(drop_raw);
                            let over = r.hovered_button == Some(1);
                            if over {
                                dc.FillRoundedRectangle(&rounded(dr, 10.0), &accent_soft);
                            }
                            let stroke_b = if over { &accent_brush } else { &muted_brush };
                            dc.DrawRoundedRectangle(&rounded(dr, 10.0), stroke_b, 1.0, None);
                            draw_text(
                                fd.drop_hint,
                                &fmt_small_c,
                                dr,
                                if over { &accent_brush } else { &muted_brush },
                            );
                        }
                        if fd.files.is_empty() {
                            let empty_t = p7.extra.first().map_or(p7.body.1, |r| r.3 + 8.0);
                            draw_text(
                                fd.empty_label,
                                &fmt_small_c,
                                local((p7.body.0, empty_t, p7.body.2, p7.body.3)),
                                &muted_brush,
                            );
                        } else {
                            for (i, (tile, &tr_raw)) in
                                fd.files.iter().zip(&layout.rows).enumerate()
                            {
                                let tr = local(tr_raw);
                                let rm_idx = 2 + i * 2;
                                let tile_idx = rm_idx + 1;
                                let hovered_tile = r.hovered_button == Some(tile_idx)
                                    || r.hovered_button == Some(rm_idx);
                                dc.FillRoundedRectangle(
                                    &rounded(tr, 10.0),
                                    if hovered_tile {
                                        &fill2_brush
                                    } else {
                                        &fill_brush
                                    },
                                );
                                // Document icon with colored extension badge
                                let tcx = (tr.left + tr.right) * 0.5;
                                let doc_t = tr.top + 8.0;
                                let doc_r = opentaskbar_design::d2d::d2d_rect(tcx - 11.0, doc_t, tcx + 11.0, doc_t + 26.0);
                                let preview = opentaskbar_design::d2d::d2d_rect(tcx - 17.0, doc_t, tcx + 17.0, doc_r.bottom);
                                if !tile.thumbnail.as_ref().is_some_and(|thumb| {
                                    self.draw_live_thumbnail(dc, rounded(preview, 4.0), thumb.pixels()).unwrap_or(false)
                                }) {
                                    dc.FillRoundedRectangle(&rounded(doc_r, 3.0), &fill2_brush);
                                    let (br, bg, bb) = tile.badge_rgb;
                                    let badge_b = dc.CreateSolidColorBrush(
                                        &color_rgba(br, bg, bb, 0.96),
                                        None,
                                    )?;
                                    let badge_r = opentaskbar_design::d2d::d2d_rect(doc_r.left + 2.0, doc_r.top + 13.0, doc_r.right - 2.0, doc_r.bottom - 3.0);
                                    dc.FillRoundedRectangle(&rounded(badge_r, 2.0), &badge_b);
                                    let badge_fg =
                                        design::tokens::Rgba::from_rgb(br, bg, bb)
                                            .best_foreground(None, 4.5);
                                    let badge_fg_b = dc.CreateSolidColorBrush(
                                        &color_rgba(badge_fg.r, badge_fg.g, badge_fg.b, 1.0),
                                        None,
                                    )?;
                                    draw_text(&tile.ext_badge, &fmt_badge_c, badge_r, &badge_fg_b);
                                }
                                draw_text(
                                    &tile.name,
                                    &fmt_small_c,
                                    opentaskbar_design::d2d::d2d_rect(tr.left + 5.0, doc_r.bottom + 4.0, tr.right - 5.0, (doc_r.bottom + 20.0).min(tr.bottom)),
                                    &p_brush,
                                );
                                if hovered_tile
                                    && let Some(&rm_raw) = layout.buttons.get(rm_idx)
                                {
                                    let xr = local(rm_raw);
                                    if r.hovered_button == Some(rm_idx) {
                                        dc.FillRoundedRectangle(&rounded(xr, 5.0), &fill2_brush);
                                    }
                                    draw_text("×", &fmt_small_c, xr, &s_brush);
                                }
                            }
                        }
                    }
                    IslandPack7Detail::Keyboard(kb) => {
                        // Zero badges/status clutter: clean header + vertical selectable rows.
                        draw_text(&kb.title, &fmt_hd, hd, &p_brush);
                        for (i, (row_data, &rr_raw)) in kb.rows.iter().zip(&layout.rows).enumerate()
                        {
                            let rr = local(rr_raw);
                            let hovered = r.hovered_button == Some(i);
                            if row_data.active {
                                dc.FillRoundedRectangle(&rounded(rr, 9.0), &fill2_brush);
                            } else if hovered {
                                dc.FillRoundedRectangle(&rounded(rr, 9.0), &fill_brush);
                            }
                            let code_r = opentaskbar_design::d2d::d2d_rect(rr.left + 8.0, rr.top, (rr.left + 62.0).min(rr.right - 24.0), rr.bottom);
                            draw_text(&row_data.code, &fmt_row_b, code_r, &p_brush);
                            draw_text(
                                &row_data.display_name,
                                &fmt_row,
                                opentaskbar_design::d2d::d2d_rect(code_r.right + 4.0, rr.top, (rr.right - 24.0).max(code_r.right + 8.0), rr.bottom),
                                if row_data.active || hovered {
                                    &p_brush
                                } else {
                                    &s_brush
                                },
                            );
                            if row_data.active {
                                let rcy = (rr.top + rr.bottom) * 0.5;
                                let cx = rr.right - 14.0;
                                dc.DrawLine(
                                    Vector2 { X: cx - 4.0, Y: rcy + 0.5 },
                                    Vector2 { X: cx - 1.0, Y: rcy + 3.5 },
                                    &accent_brush,
                                    1.9,
                                    None,
                                );
                                dc.DrawLine(
                                    Vector2 { X: cx - 1.0, Y: rcy + 3.5 },
                                    Vector2 { X: cx + 4.5, Y: rcy - 3.5 },
                                    &accent_brush,
                                    1.9,
                                    None,
                                );
                            }
                        }
                    }
                    IslandPack7Detail::Screenshot(shot) => {
                        // No delay row, no "SON ÇEKİM" label, no Win+Shift+S shortcut badge.
                        draw_text(shot.title, &fmt_hd, hd, &p_brush);
                        let glyphs = ["\u{E7A8}", "\u{E737}", "\u{E7F4}"];
                        for (i, glyph) in glyphs.iter().enumerate() {
                            if let Some(&mr_raw) = layout.buttons.get(i) {
                                let mr = local(mr_raw);
                                let hovered = r.hovered_button == Some(i);
                                let pressed = r.pressed_button == Some(i);
                                dc.FillRoundedRectangle(
                                    &rounded(mr, 11.0),
                                    if pressed {
                                        &accent_soft
                                    } else if hovered {
                                        &fill2_brush
                                    } else {
                                        &fill_brush
                                    },
                                );
                                let mcy = (mr.top + mr.bottom) * 0.5;
                                let icon_rc = opentaskbar_design::d2d::d2d_rect(mr.left, mr.top + 8.0, mr.right, mcy + 4.0);
                                let _ = draw_fluent_str_d2d(
                                    self,
                                    dc,
                                    glyph,
                                    icon_rc,
                                    18.0,
                                    if pressed {
                                        accent
                                    } else if hovered {
                                        pal.text_primary
                                    } else {
                                        pal.text_secondary
                                    },
                                    0.95,
                                );
                                draw_text(
                                    shot.modes[i],
                                    &fmt_small_c,
                                    opentaskbar_design::d2d::d2d_rect(mr.left, mcy + 5.0, mr.right, mr.bottom - 6.0),
                                    if pressed {
                                        &accent_brush
                                    } else if hovered {
                                        &p_brush
                                    } else {
                                        &s_brush
                                    },
                                );
                            }
                        }
                        if let Some(foot_raw) = p7.footer {
                            let fr = local(foot_raw);
                            dc.DrawLine(
                                Vector2 { X: fr.left, Y: fr.top },
                                Vector2 { X: fr.right, Y: fr.top },
                                &hair_brush,
                                1.0,
                                None,
                            );
                            if let Some(&thumb_raw) = p7.extra.first() {
                                let th = local(thumb_raw);
                                dc.FillRoundedRectangle(&rounded(th, 5.0), &fill2_brush);
                                dc.FillRoundedRectangle(
                                    &rounded(
                                        opentaskbar_design::d2d::d2d_rect(th.left + 5.0, th.top + 5.0, th.right - 5.0, th.bottom - 5.0),
                                        2.5,
                                    ),
                                    &fill_brush,
                                );
                                dc.FillRoundedRectangle(
                                    &rounded(
                                        opentaskbar_design::d2d::d2d_rect(th.right - 16.0, th.top + 11.0, th.right - 8.0, th.bottom - 8.0),
                                        2.0,
                                    ),
                                    &accent_soft,
                                );
                                let name_r_limit = layout
                                    .buttons
                                    .get(3)
                                    .map_or(fr.right, |b| local(*b).left - 8.0);
                                let filename = shot
                                    .last_filename
                                    .as_deref()
                                    .unwrap_or("–");
                                draw_text(
                                    filename,
                                    &fmt_small,
                                    opentaskbar_design::d2d::d2d_rect(th.right + 10.0, fr.top + 2.0, name_r_limit.max(th.right + 20.0), fr.bottom),
                                    &s_brush,
                                );
                            }
                            for (offset, label) in
                                [shot.copy_label, shot.folder_label].iter().enumerate()
                            {
                                let idx = 3 + offset;
                                if let Some(&br_raw) = layout.buttons.get(idx) {
                                    let br = local(br_raw);
                                    if r.hovered_button == Some(idx)
                                        || r.pressed_button == Some(idx)
                                    {
                                        dc.FillRoundedRectangle(&rounded(br, 6.0), &fill2_brush);
                                    }
                                    draw_text(label, &fmt_small_c, br, &s_brush);
                                }
                            }
                        }
                    }
                }
                dc.SetTransform(&prev);
                return Ok(());
            }

            if let (Some(stats), Some(stats_layout)) = (r.stats, layout.notch_stats.as_ref()) {
                let fmt_metric_label =
                    self.cached_text_format(design::fonts::scaled_size(12.0), false, 1)?;
                let fmt_metric_value =
                    self.cached_text_format(design::fonts::scaled_size(22.0), true, 1)?;
                let fmt_process_name =
                    self.cached_text_format(design::fonts::scaled_size(13.0), false, 1)?;
                let fmt_process_value =
                    self.cached_text_format(design::fonts::scaled_size(12.0), true, 2)?;
                let tile_brush = dc.CreateSolidColorBrush(
                    &color_rgba(pal.elevated.0, pal.elevated.1, pal.elevated.2, 0.96),
                    None,
                )?;
                let track_brush = dc.CreateSolidColorBrush(
                    &color_rgba(pal.hover.0, pal.hover.1, pal.hover.2, 0.92),
                    None,
                )?;

                for (metric, metric_layout) in stats.metrics.iter().zip(&stats_layout.metrics) {
                    let tile = local(metric_layout.tile);
                    dc.FillRoundedRectangle(&rounded(tile, 8.0), &tile_brush);
                    draw_text(
                        &metric.label,
                        &fmt_metric_label,
                        local(metric_layout.label),
                        &s_brush,
                    );
                    draw_text(
                        &metric.value,
                        &fmt_metric_value,
                        local(metric_layout.value),
                        &p_brush,
                    );
                    if let Some(bar_rect) = metric_layout.bar {
                        let bar = local(bar_rect);
                        let radius = ((bar.bottom - bar.top) * 0.5).max(1.0);
                        dc.FillRoundedRectangle(&rounded(bar, radius), &track_brush);
                        if let Some(ratio) = metric.ratio.filter(|value| value.is_finite()) {
                            let color = match metric.kind {
                                crate::widgets::IslandStatsMetricKind::Cpu
                                | crate::widgets::IslandStatsMetricKind::Gpu => pal.widget_blue,
                                crate::widgets::IslandStatsMetricKind::Memory => pal.widget_accent,
                                crate::widgets::IslandStatsMetricKind::GpuTemperature => {
                                    pal.widget_accent
                                }
                            };
                            let fill_width = (bar.right - bar.left) * ratio.clamp(0.0, 1.0);
                            if fill_width >= 1.0 {
                                let fill = dc.CreateSolidColorBrush(
                                    &color_rgba(color.0, color.1, color.2, 0.96),
                                    None,
                                )?;
                                dc.FillRoundedRectangle(
                                    &rounded(
                                        opentaskbar_design::d2d::d2d_rect(bar.left, bar.top, (bar.left + fill_width).min(bar.right), bar.bottom),
                                        radius,
                                    ),
                                    &fill,
                                );
                            }
                        }
                    }
                }

                draw_text(
                    &stats.processes_title,
                    &fmt_metric_label,
                    local(stats_layout.processes_title),
                    &s_brush,
                );
                draw_text(
                    &stats.process_memory_label,
                    &fmt_metric_label,
                    local(stats_layout.process_memory_label),
                    &s_brush,
                );
                if let crate::widgets::IslandStatsProcesses::Ready(processes) = &stats.processes {
                    for (process, process_layout) in
                        processes.iter().zip(&stats_layout.processes)
                    {
                        draw_text(
                            &process.name,
                            &fmt_process_name,
                            local(process_layout.name),
                            &p_brush,
                        );
                        draw_text(
                            &process.value,
                            &fmt_process_value,
                            local(process_layout.value),
                            &p_brush,
                        );
                        let bar = local(process_layout.bar);
                        let radius = ((bar.bottom - bar.top) * 0.5).max(1.0);
                        dc.FillRoundedRectangle(&rounded(bar, radius), &track_brush);
                        if let Some(ratio) = process.ratio.filter(|value| value.is_finite()) {
                            let fill_width = (bar.right - bar.left) * ratio.clamp(0.0, 1.0);
                            if fill_width >= 1.0 {
                                let fill = dc.CreateSolidColorBrush(
                                    &color_rgba(pal.widget_blue.0, pal.widget_blue.1, pal.widget_blue.2, 0.96),
                                    None,
                                )?;
                                dc.FillRoundedRectangle(
                                    &rounded(
                                        opentaskbar_design::d2d::d2d_rect(bar.left, bar.top, (bar.left + fill_width).min(bar.right), bar.bottom),
                                        radius,
                                    ),
                                    &fill,
                                );
                            }
                        }
                    }
                } else if let Some(message) = stats.process_status_message.as_deref() {
                    draw_text(
                        message,
                        &fmt_process_name,
                        local(stats_layout.empty_message),
                        &s_brush,
                    );
                }

                if let Some(thumb) = stats_layout.scroll_thumb {
                    let thumb = local(thumb);
                    let brush = dc.CreateSolidColorBrush(
                        &color_rgba(pal.border_rgb.0, pal.border_rgb.1, pal.border_rgb.2, 0.92),
                        None,
                    )?;
                    dc.FillRoundedRectangle(&rounded(thumb, 1.5), &brush);
                }
                dc.SetTransform(&prev);
                return Ok(());
            }

            if let (Some(live), Some(live_layout)) = (r.live, layout.live.as_ref()) {
                self.paint_island_live_card(
                    dc,
                    live,
                    layout,
                    live_layout,
                    &r.spec.actions,
                    r.is_dark,
                    r.hovered_button,
                    r.pressed_button,
                )?;
                dc.SetTransform(&prev);
                return Ok(());
            }

            if let (Some(media), Some(media_layout)) = (r.media, layout.media.as_ref()) {
                // 1. Left rounded album artwork (SMTC cover pixels or cached art file).
                let art_rc = local(media_layout.artwork);
                let art_rr = rounded(art_rc, 12.0);
                let decoded_cover = media.cover_pixels.clone().or_else(|| {
                    media.cover_path.as_ref().and_then(|path| {
                        crate::widgets::widget_icons::load_bgra(std::path::Path::new(path))
                    })
                });
                let mut drew_cover = false;
                if let Some(decoded) = decoded_cover {
                    let (bw, bh, pixels) = &*decoded;
                    let props = D2D1_BITMAP_PROPERTIES1 {
                        pixelFormat: D2D1_PIXEL_FORMAT {
                            format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                        },
                        dpiX: 96.0,
                        dpiY: 96.0,
                        ..Default::default()
                    };
                    if let Some(pitch) = bgra_upload_pitch(*bw, *bh, pixels.len())
                        && let Ok(bitmap) = dc.CreateBitmap(
                            D2D_SIZE_U {
                                width: *bw,
                                height: *bh,
                            },
                            Some(pixels.as_ptr().cast()),
                            pitch,
                            &props,
                        )
                    {
                        let mask: windows::Win32::Graphics::Direct2D::ID2D1Geometry = self
                            .d2d_factory
                            .CreateRoundedRectangleGeometry(&art_rr)?
                            .into();
                        let lp = windows::Win32::Graphics::Direct2D::D2D1_LAYER_PARAMETERS1 {
                            contentBounds: art_rc,
                            geometricMask: std::mem::ManuallyDrop::new(Some(mask)),
                            maskAntialiasMode:
                                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            maskTransform: Matrix3x2::identity(),
                            opacity: 1.0,
                            opacityBrush: std::mem::ManuallyDrop::new(None),
                            layerOptions:
                                windows::Win32::Graphics::Direct2D::D2D1_LAYER_OPTIONS1_NONE,
                        };
                        let _layer = DrawingLayer::push(dc, lp);
                        dc.DrawBitmap(
                            &bitmap,
                            Some(&art_rc),
                            1.0,
                            D2D1_INTERPOLATION_MODE_LINEAR,
                            None,
                            None,
                        );
                        drop(_layer);
                        drew_cover = true;
                    }
                }
                if !drew_cover {
                    let fallback = dc.CreateSolidColorBrush(
                        &color_rgba(ink.0, ink.1, ink.2, if r.is_dark { 0.10 } else { 0.08 }),
                        None,
                    )?;
                    dc.FillRoundedRectangle(&art_rr, &fallback);
                    draw_fluent_str_d2d(
                        self,
                        dc,
                        "\u{E8D6}",
                        art_rc,
                        28.0,
                        pal.text_secondary,
                        if r.system_colors.is_some() { 1.0 } else { 0.85 },
                    )?;
                }

                // 2. Right-side track title and artist.
                let fmt_media_title =
                    self.cached_text_format(design::fonts::scaled_size(14.5), true, 1)?;
                let fmt_media_sub =
                    self.cached_text_format(design::fonts::scaled_size(11.5), false, 1)?;
                draw_text(
                    &r.spec.headline,
                    &fmt_media_title,
                    local(layout.headline),
                    &p_brush,
                );
                draw_text(
                    &r.spec.subtitle,
                    &fmt_media_sub,
                    local(layout.subtitle),
                    &s_brush,
                );

                // 3. Right-side flat icon transport controls (Prev / Play-Pause / Next).
                for (idx, rect) in layout.buttons.iter().enumerate() {
                    let hovered = r.hovered_button == Some(idx);
                    let pressed = r.pressed_button == Some(idx);
                    let rc = local(*rect);
                    let is_play = idx == 1;
                    let glyph = match idx {
                        0 => "\u{E892}",
                        1 if media.playing => "\u{E769}",
                        1 => "\u{E768}",
                        _ => "\u{E893}",
                    };
                    let btn_radius = ((rc.bottom - rc.top) * 0.5).max(8.0);
                    let (fill_alpha, glyph_color, glyph_alpha, glyph_size) = if is_play {
                        let a = if pressed {
                            0.78
                        } else if hovered {
                            1.0
                        } else {
                            0.90
                        };
                        let (colour, alpha) = r.system_colors.map_or(
                            ((0xff_u8, 0xff_u8, 0xff_u8), 0.98),
                            |(_, background)| (background, 1.0),
                        );
                        (a, colour, alpha, 16.0)
                    } else {
                        let a = match (pressed, hovered, r.is_dark) {
                            (true, _, true) => 0.24,
                            (true, _, false) => 0.17,
                            (false, true, true) => 0.16,
                            (false, true, false) => 0.11,
                            (false, false, true) => 0.08,
                            (false, false, false) => 0.06,
                        };
                        (
                            a,
                            r.system_colors
                                .filter(|_| hovered || pressed)
                                .map_or(pal.text_primary, |(_, background)| background),
                            if r.system_colors.is_some() || hovered || pressed { 1.0 } else { 0.90 },
                            15.5,
                        )
                    };
                    if fill_alpha > 0.0 {
                        let fill_color = if is_play {
                            color_rgba(accent.0, accent.1, accent.2, if r.system_colors.is_some() { 1.0 } else { fill_alpha })
                        } else {
                            color_rgba(ink.0, ink.1, ink.2, if r.system_colors.is_some() && (hovered || pressed) { 1.0 } else { fill_alpha })
                        };
                        let fill_brush = dc.CreateSolidColorBrush(&fill_color, None)?;
                        dc.FillRoundedRectangle(&rounded(rc, btn_radius), &fill_brush);
                        if let Some((_, background)) = r.system_colors
                            && (hovered || pressed)
                        {
                            let inset = if pressed { 3.5 } else { 2.0 };
                            let inner = opentaskbar_design::d2d::d2d_rect(
                                rc.left + inset, rc.top + inset, rc.right - inset, rc.bottom - inset,
                            );
                            let outline = dc.CreateSolidColorBrush(
                                &color_rgba(background.0, background.1, background.2, 1.0), None,
                            )?;
                            dc.DrawRoundedRectangle(&rounded(inner, (btn_radius - inset).max(1.0)), &outline, 1.0, None);
                        }
                    }
                    // Optically center the play triangle inside its circular button.
                    let glyph_rc = if is_play && !media.playing {
                        opentaskbar_design::d2d::d2d_rect(rc.left + 1.5, rc.top, rc.right + 1.5, rc.bottom)
                    } else {
                        rc
                    };
                    draw_fluent_str_d2d(
                        self,
                        dc,
                        glyph,
                        glyph_rc,
                        glyph_size,
                        glyph_color,
                        glyph_alpha,
                    )?;
                }

                // 4. Bottom full-width timeline with elapsed and total times.
                let fmt_time_l =
                    self.cached_text_format(design::fonts::scaled_size(11.0), false, 1)?;
                let fmt_time_r =
                    self.cached_text_format(design::fonts::scaled_size(11.0), false, 2)?;
                draw_text(
                    &media.position_text,
                    &fmt_time_l,
                    local(media_layout.position_label),
                    &s_brush,
                );
                draw_text(
                    &media.duration_text,
                    &fmt_time_r,
                    local(media_layout.duration_label),
                    &s_brush,
                );
                let track = dc.CreateSolidColorBrush(
                    &color_rgba(ink.0, ink.1, ink.2, if r.is_dark { 0.16 } else { 0.12 }),
                    None,
                )?;
                let bar = local(media_layout.progress_bar);
                let bar_r = ((bar.bottom - bar.top) * 0.5).max(1.5);
                dc.FillRoundedRectangle(&rounded(bar, bar_r), &track);
                if r.system_colors.is_some() {
                    let outline = dc.CreateSolidColorBrush(&color_rgba(ink.0, ink.1, ink.2, 1.0), None)?;
                    dc.DrawRoundedRectangle(&rounded(bar, bar_r), &outline, 1.0, None);
                }
                if let Some(progress) = media.progress.filter(|p| p.is_finite()) {
                    use crate::widgets::media_ext::{
                        island_slider_thumb_radius, island_slider_thumb_x,
                    };
                    let ratio = progress.clamp(0.0, 1.0);
                    // The thumb travels the resting-radius range hit testing inverts; hover
                    // only grows it. The fill ends under the thumb.
                    let thumb_x = island_slider_thumb_x(
                        ratio,
                        bar.right - bar.left,
                        island_slider_thumb_radius(0.0),
                    );
                    let fill_w = if ratio > 0.0 { thumb_x } else { 0.0 };
                    if fill_w >= 1.0 {
                        let fill = dc.CreateSolidColorBrush(
                            &color_rgba(accent.0, accent.1, accent.2, if r.system_colors.is_some() { 1.0 } else { 0.95 }),
                            None,
                        )?;
                        dc.FillRoundedRectangle(
                            &rounded(
                                opentaskbar_design::d2d::d2d_rect(bar.left, bar.top, (bar.left + fill_w.max(bar_r * 2.0)).min(bar.right), bar.bottom),
                                bar_r,
                            ),
                            &fill,
                        );
                    }
                    let radius = island_slider_thumb_radius(if media.hovered { 1.0 } else { 0.0 });
                    let thumb_cx = bar.left + thumb_x;
                    let thumb_cy = (bar.top + bar.bottom) * 0.5;
                    if media.can_seek || media.hovered {
                        if media.hovered {
                            let halo = dc.CreateSolidColorBrush(
                                &color_rgba(accent.0, accent.1, accent.2, 0.24),
                                None,
                            )?;
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 {
                                        X: thumb_cx,
                                        Y: thumb_cy,
                                    },
                                    radiusX: radius + 3.0,
                                    radiusY: radius + 3.0,
                                },
                                &halo,
                            );
                        }
                        if let Some((_, background)) = r.system_colors {
                            let ring = dc.CreateSolidColorBrush(
                                &color_rgba(background.0, background.1, background.2, 1.0), None,
                            )?;
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 { X: thumb_cx, Y: thumb_cy },
                                    radiusX: radius + 1.5,
                                    radiusY: radius + 1.5,
                                },
                                &ring,
                            );
                        }
                        let core = dc.CreateSolidColorBrush(
                            &color_rgba(accent.0, accent.1, accent.2, 1.0),
                            None,
                        )?;
                        dc.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 {
                                    X: thumb_cx,
                                    Y: thumb_cy,
                                },
                                radiusX: radius,
                                radiusY: radius,
                            },
                            &core,
                        );
                    }
                }
                dc.SetTransform(&prev);
                return Ok(());
            }

            if let (Some(prayer), Some(cols)) = (r.prayer, layout.clock.as_ref()) {
                let ink_v = if r.is_dark { 255 } else { 18 };
                let prayer_ink = r.system_colors.map_or((ink_v, ink_v, ink_v), |(text, _)| text);
                let prayer_accent = r.system_colors.map_or(prayer.accent, |(text, _)| text);
                let fg = dc.CreateSolidColorBrush(&color_rgba(prayer_ink.0, prayer_ink.1, prayer_ink.2, 1.0), None)?;
                let l = pl + 10.0;
                let c = cols.time_rect.2;
                let q = cols.cal_header.0;
                let right = pr - 10.0;
                let t = pt + 4.0;
                let b = pb - 6.0;
                let measure_w = |text: &str, fmt: &IDWriteTextFormat, h: f32| -> f32 {
                    if text.is_empty() {
                        return 0.0;
                    }
                    let wtxt: Vec<u16> = text.encode_utf16().collect();
                    if let Ok(tl) =
                        self.dwrite_factory
                            .CreateTextLayout(&wtxt, fmt, 400.0, h.max(12.0))
                    {
                        let mut metrics = DWRITE_TEXT_METRICS::default();
                        if tl.GetMetrics(&mut metrics).is_ok() {
                            return metrics.widthIncludingTrailingWhitespace.ceil();
                        }
                    }
                    0.0
                };

                // 1. Left column: next event, dynamic-size local time, countdown pill, city,
                // compact refresh/choose-city action button, current period & accent progress.
                let fmt_next = self.cached_text_format(
                    design::fonts::scaled_size(12.5).min(15.0),
                    true,
                    1,
                )?;
                let time_pt = match r.spec.headline.chars().count() {
                    0..=5 => 25.0,
                    6..=8 => 20.5,
                    _ => 17.5,
                };
                let fmt_time = self.cached_text_format(
                    design::fonts::scaled_size(time_pt).min(27.0),
                    true,
                    1,
                )?;
                let fmt_cd = self.cached_text_format(
                    design::fonts::scaled_size(9.5).min(13.0),
                    true,
                    0,
                )?;
                let fmt_city = self.cached_text_format(
                    design::fonts::scaled_size(11.5).min(14.5),
                    false,
                    1,
                )?;
                let fmt_cur = self.cached_text_format(
                    design::fonts::scaled_size(10.0).min(12.5),
                    false,
                    1,
                )?;

                draw_text(&r.spec.subtitle, &fmt_next, local((l, t + 3.0, c, t + 23.0)), &fg);
                draw_text(&r.spec.headline, &fmt_time, local((l, t + 24.0, c, t + 59.0)), &fg);

                let pill_fill = dc.CreateSolidColorBrush(
                    &color_rgba(prayer_ink.0, prayer_ink.1, prayer_ink.2, if r.is_dark { 0.08 } else { 0.06 }),
                    None,
                )?;
                if !prayer.countdown.is_empty() {
                    let cd_w = (measure_w(&prayer.countdown, &fmt_cd, 18.0) + 12.0)
                        .min((c - l).max(24.0));
                    let cd_rc = local((l, t + 63.0, l + cd_w, t + 81.0));
                    dc.FillRoundedRectangle(&rounded(cd_rc, 6.0), &pill_fill);
                    draw_text(&prayer.countdown, &fmt_cd, cd_rc, &fg);
                }

                let city_bottom = (t + 105.0).min(b - 53.0);
                if city_bottom > t + 88.0 {
                    draw_text(
                        &prayer.city,
                        &fmt_city,
                        local((l, t + 86.0, c, city_bottom)),
                        &fg,
                    );
                }

                if let Some(&btn_rect) = layout.buttons.first() {
                    let brc = local(btn_rect);
                    let hovered = r.hovered_button == Some(0);
                    let pressed = r.pressed_button == Some(0);
                    let bg_alpha = if pressed {
                        if r.is_dark { 0.22 } else { 0.16 }
                    } else if hovered {
                        if r.is_dark { 0.14 } else { 0.10 }
                    } else if r.is_dark {
                        0.07
                    } else {
                        0.06
                    };
                    let btn_bg = dc.CreateSolidColorBrush(
                        &color_rgba(prayer_ink.0, prayer_ink.1, prayer_ink.2, bg_alpha),
                        None,
                    )?;
                    let btn_r = ((brc.right - brc.left).min(brc.bottom - brc.top) * 0.5).max(4.0);
                    dc.FillRoundedRectangle(&rounded(brc, btn_r), &btn_bg);
                    let glyph = if prayer.configured {
                        "\u{E72C}"
                    } else {
                        "\u{E713}"
                    };
                    draw_fluent_str_d2d(
                        self,
                        dc,
                        glyph,
                        brc,
                        11.5,
                        prayer_ink,
                        1.0,
                    )?;
                }

                draw_text(&prayer.current, &fmt_cur, local(cols.progress_label), &fg);
                if let Some(ratio) = prayer.progress {
                    let track = dc.CreateSolidColorBrush(
                        &color_rgba(prayer_ink.0, prayer_ink.1, prayer_ink.2, if r.is_dark { 0.16 } else { 0.12 }),
                        None,
                    )?;
                    let bar = local(cols.progress_bar);
                    let bar_r = ((bar.bottom - bar.top) * 0.5).max(1.5);
                    dc.FillRoundedRectangle(&rounded(bar, bar_r), &track);
                    let fill_w = (bar.right - bar.left) * ratio.clamp(0.0, 1.0);
                    if fill_w >= 1.0 {
                        let fill = dc.CreateSolidColorBrush(
                            &color_rgba(prayer_accent.0, prayer_accent.1, prayer_accent.2, if r.system_colors.is_some() { 1.0 } else { 0.95 }),
                            None,
                        )?;
                        dc.PushAxisAlignedClip(
                            &bar,
                            windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        );
                        dc.FillRoundedRectangle(
                            &rounded(
                                opentaskbar_design::d2d::d2d_rect(bar.left, bar.top, (bar.left + fill_w.max(bar_r * 2.0)).min(bar.right), bar.bottom),
                                bar_r,
                            ),
                            &fill,
                        );
                        dc.PopAxisAlignedClip();
                    }
                }

                // 2. Vertical separator and right column six-event schedule.
                if !r.spec.rows.is_empty() {
                    let div_brush = dc.CreateSolidColorBrush(
                        &color_rgba(prayer_ink.0, prayer_ink.1, prayer_ink.2, if r.is_dark { 0.10 } else { 0.08 }),
                        None,
                    )?;
                    let dx = cols.divider_x - pl;
                    dc.DrawLine(
                        Vector2 {
                            X: dx,
                            Y: (t + 6.0) - pt,
                        },
                        Vector2 {
                            X: dx,
                            Y: (b - 4.0).max(t + 16.0) - pt,
                        },
                        &div_brush,
                        1.0,
                        None,
                    );

                    let fmt_hdr = self.cached_text_format(
                        design::fonts::scaled_size(11.0).min(14.0),
                        true,
                        1,
                    )?;
                    draw_text(&prayer.day, &fmt_hdr, local((q, t + 1.0, right, t + 25.0)), &fg);
                    let rule_y = (t + 26.0) - pt;
                    dc.DrawLine(
                        Vector2 { X: q - pl, Y: rule_y },
                        Vector2 { X: right - pl, Y: rule_y },
                        &div_brush,
                        1.0,
                        None,
                    );

                    let pitch = ((b - t - 29.0) / 6.0).max(12.0);
                    let name_em = design::fonts::scaled_size(11.5)
                        .min(((pitch - 4.0) / 1.35).max(8.0));
                    let time_em = design::fonts::scaled_size(10.5)
                        .min(((pitch - 4.0) / 1.35).max(8.0));
                    let fmt_name = self.cached_text_format(name_em, false, 1)?;
                    let fmt_val = self.cached_text_format(time_em, false, 2)?;
                    let fmt_val_b = self.cached_text_format(time_em, true, 2)?;
                    let widest_time = r
                        .spec
                        .rows
                        .iter()
                        .map(|row| measure_w(&row.value, &fmt_val_b, pitch))
                        .fold(0.0f32, f32::max);
                    let time_col_left = (right - 6.0 - widest_time).max(q + 36.0);
                    let name_col_right = (time_col_left - 8.0).max(q + 18.0);
                    let cur_tick_brush = dc.CreateSolidColorBrush(
                        &color_rgba(prayer_accent.0, prayer_accent.1, prayer_accent.2, if r.system_colors.is_some() { 1.0 } else { 0.95 }),
                        None,
                    )?;

                    for (i, row) in r.spec.rows.iter().take(6).enumerate() {
                        let y = t + 29.0 + i as f32 * pitch;
                        if prayer.next_row == Some(i) {
                            dc.FillRoundedRectangle(
                                &rounded(local((q, y, right, y + pitch)), 5.0),
                                &pill_fill,
                            );
                        }
                        if prayer.current_row == Some(i) {
                            let tick_top = y + (pitch - 8.0).max(2.0) * 0.5;
                            let tick_h = 8.0f32.min((pitch - 2.0).max(2.0));
                            dc.FillRoundedRectangle(
                                &rounded(local((q + 1.5, tick_top, q + 3.5, tick_top + tick_h)), 1.0),
                                &cur_tick_brush,
                            );
                        }
                        draw_text(
                            &row.label,
                            &fmt_name,
                            local((q + 6.0, y, name_col_right, y + pitch)),
                            &fg,
                        );
                        let val_fmt = if prayer.next_row == Some(i) {
                            &fmt_val_b
                        } else {
                            &fmt_val
                        };
                        draw_text(
                            &row.value,
                            val_fmt,
                            local((time_col_left, y, right - 6.0, y + pitch)),
                            &fg,
                        );
                    }
                }
                dc.SetTransform(&prev);
                return Ok(());
            }
            if let (Some(clock), Some(clock_layout)) = (r.clock, layout.clock.as_ref()) {
                // 1. Left column: large tabular time, full weekday, full date, timezone +
                // compact settings icon button, and slim day-progress bar.
                let time_pt = match clock.time_text.chars().count() {
                    0..=5 => 25.0,
                    6..=8 => 20.5,
                    _ => 17.5,
                };
                let fmt_time =
                    self.cached_text_format(design::fonts::scaled_size(time_pt), true, 1)?;
                let fmt_weekday =
                    self.cached_text_format(design::fonts::scaled_size(12.5), true, 1)?;
                let fmt_date =
                    self.cached_text_format(design::fonts::scaled_size(11.5), false, 1)?;
                let fmt_meta =
                    self.cached_text_format(design::fonts::scaled_size(10.0), false, 1)?;
                let fmt_meta_b =
                    self.cached_text_format(design::fonts::scaled_size(10.0), true, 1)?;

                draw_text(&clock.time_text, &fmt_time, local(clock_layout.time_rect), &p_brush);
                draw_text(
                    &clock.weekday_text,
                    &fmt_weekday,
                    local(clock_layout.weekday_rect),
                    &p_brush,
                );
                draw_text(&clock.date_text, &fmt_date, local(clock_layout.date_rect), &s_brush);
                draw_text(&clock.tz_label, &fmt_meta_b, local(clock_layout.tz_rect), &s_brush);

                if let Some(&btn_rect) = layout.buttons.first() {
                    let brc = local(btn_rect);
                    let hovered = r.hovered_button == Some(0);
                    let pressed = r.pressed_button == Some(0);
                    let bg_alpha = if pressed {
                        if r.is_dark { 0.22 } else { 0.16 }
                    } else if hovered {
                        if r.is_dark { 0.14 } else { 0.10 }
                    } else if r.is_dark {
                        0.06
                    } else {
                        0.05
                    };
                    let btn_bg = dc.CreateSolidColorBrush(
                        &color_rgba(ink.0, ink.1, ink.2, bg_alpha),
                        None,
                    )?;
                    let btn_r = ((brc.right - brc.left).min(brc.bottom - brc.top) * 0.5).max(4.0);
                    dc.FillRoundedRectangle(&rounded(brc, btn_r), &btn_bg);
                    draw_fluent_str_d2d(
                        self,
                        dc,
                        "\u{E713}",
                        brc,
                        11.5,
                        if hovered || pressed {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        },
                        if hovered || pressed { 0.96 } else { 0.82 },
                    )?;
                }

                draw_text(
                    &clock.day_progress_text,
                    &fmt_meta,
                    local(clock_layout.progress_label),
                    &s_brush,
                );
                let track = dc.CreateSolidColorBrush(
                    &color_rgba(ink.0, ink.1, ink.2, if r.is_dark { 0.16 } else { 0.12 }),
                    None,
                )?;
                let bar = local(clock_layout.progress_bar);
                let bar_r = ((bar.bottom - bar.top) * 0.5).max(1.5);
                dc.FillRoundedRectangle(&rounded(bar, bar_r), &track);
                let ratio = clock.day_progress.clamp(0.0, 1.0);
                let fill_w = (bar.right - bar.left) * ratio;
                if fill_w >= 1.0 {
                    let fill = dc.CreateSolidColorBrush(
                        &color_rgba(accent.0, accent.1, accent.2, 0.95),
                        None,
                    )?;
                    let clamped_w = fill_w.max(bar_r * 2.0).min(bar.right - bar.left);
                    let fill_rect = if opentaskbar_ui::direction::direction().is_rtl() {
                        opentaskbar_design::d2d::d2d_rect(
                            bar.right - clamped_w,
                            bar.top,
                            bar.right,
                            bar.bottom,
                        )
                    } else {
                        opentaskbar_design::d2d::d2d_rect(
                            bar.left,
                            bar.top,
                            bar.left + clamped_w,
                            bar.bottom,
                        )
                    };
                    dc.FillRoundedRectangle(&rounded(fill_rect, bar_r), &fill);
                }

                // 2. Subtle vertical separator between clock summary and mini calendar.
                let div_brush = dc.CreateSolidColorBrush(
                    &color_rgba(ink.0, ink.1, ink.2, if r.is_dark { 0.10 } else { 0.08 }),
                    None,
                )?;
                let dx = clock_layout.divider_x - pl;
                dc.DrawLine(
                    Vector2 {
                        X: dx,
                        Y: clock_layout.divider_top - pt,
                    },
                    Vector2 {
                        X: dx,
                        Y: clock_layout.divider_bottom - pt,
                    },
                    &div_brush,
                    1.0,
                    None,
                );

                // 3. Right column: compact monthly mini calendar.
                let fmt_cal_hdr =
                    self.cached_text_format(design::fonts::scaled_size(11.5), true, 1)?;
                let fmt_cal_dow =
                    self.cached_text_format(design::fonts::scaled_size(9.5), true, 0)?;
                let fmt_cal_day =
                    self.cached_text_format(design::fonts::scaled_size(10.0), false, 0)?;
                let fmt_cal_today =
                    self.cached_text_format(design::fonts::scaled_size(10.0), true, 0)?;

                draw_text(
                    &clock.month_year_label,
                    &fmt_cal_hdr,
                    local(clock_layout.cal_header),
                    &p_brush,
                );

                let dow_rc = local(clock_layout.cal_weekdays);
                let calendar_rtl = opentaskbar_ui::direction::direction().is_rtl();
                let cell_w = ((dow_rc.right - dow_rc.left) / 7.0).max(1.0);
                let dow_brush = dc.CreateSolidColorBrush(
                    &color_rgba(
                        pal.text_secondary.0,
                        pal.text_secondary.1,
                        pal.text_secondary.2,
                        if r.system_colors.is_some() { 1.0 } else { 0.72 },
                    ),
                    None,
                )?;
                for (col, label) in clock.weekday_headers.iter().enumerate() {
                    let col = crate::dock::dynamic_island::clock_calendar_column(col as u32, calendar_rtl);
                    let cl = dow_rc.left + col as f32 * cell_w;
                    draw_text(
                        label,
                        &fmt_cal_dow,
                        opentaskbar_design::d2d::d2d_rect(cl, dow_rc.top, cl + cell_w, dow_rc.bottom),
                        &dow_brush,
                    );
                }

                let grid_rc = local(clock_layout.cal_grid);
                let grid = crate::widgets::telemetry::CalendarGridInfo::new(
                    clock.year,
                    clock.month,
                    clock.first_day_of_week,
                );
                let week_rows = grid.week_rows as i32;
                let cell_h = ((grid_rc.bottom - grid_rc.top) / week_rows as f32).max(1.0);

                let in_month_brush = dc.CreateSolidColorBrush(
                    &color_rgba(
                        pal.text_primary.0,
                        pal.text_primary.1,
                        pal.text_primary.2,
                        if r.system_colors.is_some() { 1.0 } else { 0.90 },
                    ),
                    None,
                )?;
                let out_month_brush = dc.CreateSolidColorBrush(
                    &color_rgba(
                        pal.text_secondary.0,
                        pal.text_secondary.1,
                        pal.text_secondary.2,
                        if r.system_colors.is_some() { 1.0 } else { 0.32 },
                    ),
                    None,
                )?;
                let accent_brush = dc.CreateSolidColorBrush(
                    &color_rgba(accent.0, accent.1, accent.2, if r.system_colors.is_some() { 1.0 } else { 0.96 }),
                    None,
                )?;
                let accent_lum =
                    (0.299 * f32::from(accent.0) + 0.587 * f32::from(accent.1) + 0.114 * f32::from(accent.2))
                        / 255.0;
                let today_fg = if let Some((_, background)) = r.system_colors {
                    background
                } else if accent_lum >= 0.62 {
                    (0x10_u8, 0x10_u8, 0x12_u8)
                } else {
                    (0xff_u8, 0xff_u8, 0xff_u8)
                };
                let today_text_brush = dc.CreateSolidColorBrush(
                    &color_rgba(today_fg.0, today_fg.1, today_fg.2, if r.system_colors.is_some() { 1.0 } else { 0.98 }),
                    None,
                )?;

                let note_dot_brush = dc.CreateSolidColorBrush(
                    &if r.system_colors.is_some() {
                        color_rgba(ink.0, ink.1, ink.2, 1.0)
                    } else {
                        color_rgba(
                            if r.is_dark { 0xfb } else { 0xd9 },
                            if r.is_dark { 0xbf } else { 0x77 },
                            if r.is_dark { 0x24 } else { 0x06 },
                            0.96,
                        )
                    },
                    None,
                )?;
                let selected_bg_brush = dc.CreateSolidColorBrush(
                    &if r.system_colors.is_some() {
                        color_rgba(ink.0, ink.1, ink.2, 1.0)
                    } else {
                        color_rgba(
                            if r.is_dark { 0xff } else { 0x18 },
                            if r.is_dark { 0xff } else { 0x18 },
                            if r.is_dark { 0xff } else { 0x1b },
                            if r.is_dark { 0.90 } else { 0.92 },
                        )
                    },
                    None,
                )?;
                let selected_fg_brush = dc.CreateSolidColorBrush(
                    &if let Some((_, background)) = r.system_colors {
                        color_rgba(background.0, background.1, background.2, 1.0)
                    } else {
                        color_rgba(
                            if r.is_dark { 0x10 } else { 0xff },
                            if r.is_dark { 0x10 } else { 0xff },
                            if r.is_dark { 0x12 } else { 0xff },
                            0.98,
                        )
                    },
                    None,
                )?;
                let hover_day_brush = dc.CreateSolidColorBrush(
                    &color_rgba(ink.0, ink.1, ink.2, if r.is_dark { 0.14 } else { 0.09 }),
                    None,
                )?;

                for cell in 0..(week_rows * 7) {
                    let row = cell / 7;
                    let col = cell % 7;
                    let ((_, _, day_u32), in_month) =
                        grid.cell_date(clock.year, clock.month, cell);
                    let day_num = day_u32 as i32;
                    let col = crate::dock::dynamic_island::clock_calendar_column(col as u32, calendar_rtl);
                    let cl = grid_rc.left + col as f32 * cell_w;
                    let ct = grid_rc.top + row as f32 * cell_h;
                    let cell_rect = opentaskbar_design::d2d::d2d_rect(cl, ct, cl + cell_w, ct + cell_h);
                    let is_today = in_month && day_u32 == clock.today_day;
                    let is_selected = in_month
                        && clock.selected_day == Some((clock.year, clock.month, day_u32));
                    let is_hovered = in_month && clock.hovered_day == Some(day_u32);
                    let has_note = in_month
                        && (1..=31).contains(&day_u32)
                        && (clock.noted_days_mask & (1u32 << (day_u32 - 1))) != 0;

                    let pill_sz = cell_w.min(cell_h).clamp(14.0, 20.0);
                    let cx = (cell_rect.left + cell_rect.right) * 0.5;
                    let cy = (cell_rect.top + cell_rect.bottom) * 0.5;
                    let pill = opentaskbar_design::d2d::d2d_rect(cx - pill_sz * 0.5, cy - pill_sz * 0.5, cx + pill_sz * 0.5, cy + pill_sz * 0.5);
                    if is_selected {
                        dc.FillRoundedRectangle(&rounded(pill, pill_sz * 0.5), &selected_bg_brush);
                        if is_today {
                            if r.system_colors.is_some() {
                                let inner = opentaskbar_design::d2d::d2d_rect(
                                    pill.left + 2.0, pill.top + 2.0, pill.right - 2.0, pill.bottom - 2.0,
                                );
                                dc.DrawRoundedRectangle(&rounded(inner, pill_sz * 0.5 - 2.0), &selected_fg_brush, 1.0, None);
                            } else {
                                dc.DrawRoundedRectangle(&rounded(pill, pill_sz * 0.5), &accent_brush, 1.5, None);
                            }
                        }
                        draw_text(
                            &day_num.to_string(),
                            &fmt_cal_today,
                            cell_rect,
                            &selected_fg_brush,
                        );
                    } else if is_today {
                        if r.system_colors.is_some() {
                            dc.DrawRoundedRectangle(&rounded(pill, pill_sz * 0.5), &accent_brush, 1.5, None);
                        } else {
                            dc.FillRoundedRectangle(&rounded(pill, pill_sz * 0.5), &accent_brush);
                        }
                        draw_text(
                            &day_num.to_string(),
                            &fmt_cal_today,
                            cell_rect,
                            if r.system_colors.is_some() { &p_brush } else { &today_text_brush },
                        );
                    } else {
                        if is_hovered {
                            dc.FillRoundedRectangle(
                                &rounded(pill, pill_sz * 0.5),
                                &hover_day_brush,
                            );
                            if r.system_colors.is_some() {
                                dc.DrawRoundedRectangle(&rounded(pill, pill_sz * 0.5), &accent_brush, 1.0, None);
                            }
                        }
                        draw_text(
                            &day_num.to_string(),
                            &fmt_cal_day,
                            cell_rect,
                            if in_month {
                                &in_month_brush
                            } else {
                                &out_month_brush
                            },
                        );
                    }
                    if has_note {
                        let dot_r = 1.6_f32;
                        let dot_y = (cell_rect.bottom - 2.2).min(pill.bottom - 1.5);
                        dc.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { X: cx, Y: dot_y },
                                radiusX: dot_r,
                                radiusY: dot_r,
                            },
                            if is_selected && r.system_colors.is_some() { &selected_fg_brush } else { &note_dot_brush },
                        );
                    }
                    if in_month && clock.focused_day == Some(day_u32) {
                        let focus = opentaskbar_design::d2d::d2d_rect(
                            cell_rect.left + 0.75,
                            cell_rect.top + 0.75,
                            cell_rect.right - 0.75,
                            cell_rect.bottom - 0.75,
                        );
                        dc.DrawRoundedRectangle(&rounded(focus, 3.0), &p_brush, 1.5, None);
                    }
                }

                // 4. Optional bottom expandable day-notes drawer (Option B).
                if let Some(ref drawer) = clock_layout.notes_drawer {
                    let sep_y = drawer.divider_y - pt;
                    dc.DrawLine(
                        Vector2 {
                            X: drawer.heading_rect.0 - pl,
                            Y: sep_y,
                        },
                        Vector2 {
                            X: drawer.close_btn.2 - pl,
                            Y: sep_y,
                        },
                        &div_brush,
                        1.0,
                        None,
                    );

                    let fmt_drawer_hdr =
                        self.cached_text_format(design::fonts::scaled_size(11.0), true, 1)?;
                    let fmt_drawer_chip =
                        self.cached_text_format(design::fonts::scaled_size(10.5), false, 1)?;
                    let fmt_drawer_btn =
                        self.cached_text_format(design::fonts::scaled_size(10.5), true, 0)?;

                    draw_text(
                        &clock.selected_day_heading,
                        &fmt_drawer_hdr,
                        local(drawer.heading_rect),
                        &p_brush,
                    );

                    let close_rc = local(drawer.close_btn);
                    if clock.hovered_close {
                        dc.FillRoundedRectangle(&rounded(close_rc, 5.0), &hover_day_brush);
                    }
                    draw_text(
                        "×",
                        &fmt_drawer_btn,
                        close_rc,
                        if clock.hovered_close {
                            &p_brush
                        } else {
                            &s_brush
                        },
                    );

                    let chip_bg = dc.CreateSolidColorBrush(
                        &color_rgba(0xff, 0xff, 0xff, if r.is_dark { 0.10 } else { 0.72 }),
                        None,
                    )?;
                    let chip_border = dc.CreateSolidColorBrush(
                        &color_rgba(ink.0, ink.1, ink.2, if r.is_dark { 0.14 } else { 0.10 }),
                        None,
                    )?;

                    if clock.selected_day_notes.is_empty() {
                        draw_text(
                            &clock.note_empty_label,
                            &fmt_drawer_chip,
                            local(drawer.empty_rect),
                            &s_brush,
                        );
                    } else {
                        for (idx, (chip_r, del_r)) in drawer.note_chips.iter().enumerate() {
                            let Some(entry) = clock.selected_day_notes.get(idx) else {
                                break;
                            };
                            let crc = local(*chip_r);
                            let drc = local(*del_r);
                            let radius = ((crc.bottom - crc.top) * 0.5).min(11.0);
                            dc.FillRoundedRectangle(&rounded(crc, radius), &chip_bg);
                            dc.DrawRoundedRectangle(&rounded(crc, radius), &chip_border, 0.8, None);
                            let dot_x = crc.left + 8.0;
                            let dot_y = (crc.top + crc.bottom) * 0.5;
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 { X: dot_x, Y: dot_y },
                                    radiusX: 2.2,
                                    radiusY: 2.2,
                                },
                                if entry.is_reminder {
                                    &accent_brush
                                } else {
                                    &note_dot_brush
                                },
                            );
                            let text_rc = opentaskbar_design::d2d::d2d_rect(crc.left + 14.0, crc.top, (drc.left - 2.0).max(crc.left + 18.0), crc.bottom);
                            draw_text(&entry.text, &fmt_drawer_chip, text_rc, &p_brush);
                            let del_hov = clock.hovered_delete_note == Some(idx);
                            if del_hov {
                                dc.FillRoundedRectangle(&rounded(drc, radius), &hover_day_brush);
                            }
                            draw_text(
                                "×",
                                &fmt_drawer_btn,
                                drc,
                                if del_hov { &p_brush } else { &s_brush },
                            );
                        }
                    }

                    let in_rc = local(drawer.input_rect);
                    let in_bg = dc.CreateSolidColorBrush(
                        &color_rgba(
                            0xff,
                            0xff,
                            0xff,
                            if clock.note_input_focused {
                                if r.is_dark { 0.14 } else { 0.92 }
                            } else if clock.hovered_input {
                                if r.is_dark { 0.11 } else { 0.82 }
                            } else if r.is_dark {
                                0.08
                            } else {
                                0.72
                            },
                        ),
                        None,
                    )?;
                    dc.FillRoundedRectangle(&rounded(in_rc, 8.0), &in_bg);
                    dc.DrawRoundedRectangle(
                        &rounded(in_rc, 8.0),
                        if clock.note_input_focused {
                            &accent_brush
                        } else {
                            &chip_border
                        },
                        if clock.note_input_focused { 1.3 } else { 0.9 },
                        None,
                    );
                    let in_text_rc = opentaskbar_design::d2d::d2d_rect(in_rc.left + 8.0, in_rc.top, (in_rc.right - 6.0).max(in_rc.left + 16.0), in_rc.bottom);
                    if clock.note_draft.is_empty() && !clock.note_input_focused {
                        draw_text(&clock.note_placeholder, &fmt_drawer_chip, in_text_rc, &s_brush);
                    } else {
                        let shown = if clock.note_input_focused {
                            format!("{}|", clock.note_draft)
                        } else {
                            clock.note_draft.clone()
                        };
                        draw_text(&shown, &fmt_drawer_chip, in_text_rc, &p_brush);
                    }

                    let add_rc = local(drawer.add_btn);
                    let can_save = !clock.note_draft.trim().is_empty();
                    let add_bg = if can_save {
                        dc.CreateSolidColorBrush(
                            &color_rgba(
                                accent.0,
                                accent.1,
                                accent.2,
                                if clock.hovered_add { 1.0 } else { 0.90 },
                            ),
                            None,
                        )?
                    } else {
                        dc.CreateSolidColorBrush(
                            &color_rgba(
                                ink.0,
                                ink.1,
                                ink.2,
                                if clock.hovered_add {
                                    if r.is_dark { 0.18 } else { 0.14 }
                                } else if r.is_dark {
                                    0.12
                                } else {
                                    0.08
                                },
                            ),
                            None,
                        )?
                    };
                    dc.FillRoundedRectangle(&rounded(add_rc, 8.0), &add_bg);
                    draw_text(
                        &clock.note_add_label,
                        &fmt_drawer_btn,
                        add_rc,
                        if can_save {
                            &today_text_brush
                        } else {
                            &s_brush
                        },
                    );
                }

                dc.SetTransform(&prev);
                return Ok(());
            }

            if let (Some(weather), Some(w_layout)) = (r.weather, layout.weather.as_ref()) {
                let weather_visual = |kind: crate::widgets::WeatherKind| -> (&'static str, Rgb) {
                    match kind {
                        crate::widgets::WeatherKind::Clear => ("\u{E706}", (0xfb, 0xbf, 0x24)),
                        crate::widgets::WeatherKind::Cloudy => ("\u{E753}", (0xcb, 0xd5, 0xe1)),
                        crate::widgets::WeatherKind::Rain => ("\u{EB42}", (0x38, 0xbd, 0xf8)),
                        crate::widgets::WeatherKind::Snow => ("\u{E9C8}", (0xba, 0xe6, 0xfd)),
                        crate::widgets::WeatherKind::Storm => ("\u{E945}", (0xa5, 0xb4, 0xfc)),
                    }
                };
                let bar_endpoints = |kind: crate::widgets::WeatherKind| -> (Rgb, Rgb) {
                    match kind {
                        crate::widgets::WeatherKind::Clear => ((0xfb, 0xbf, 0x24), (0xf9, 0x73, 0x16)),
                        crate::widgets::WeatherKind::Cloudy => ((0x94, 0xa3, 0xb8), (0xcb, 0xd5, 0xe1)),
                        crate::widgets::WeatherKind::Rain => ((0x38, 0xbd, 0xf8), (0x81, 0x8c, 0xf8)),
                        crate::widgets::WeatherKind::Snow => ((0xba, 0xe6, 0xfd), (0x60, 0xa5, 0xfa)),
                        crate::widgets::WeatherKind::Storm => ((0x81, 0x8c, 0xf8), (0xc0, 0x84, 0xfc)),
                    }
                };

                // 1. Left column: hero icon + temperature, city, condition, metric pills, refresh icon.
                let (hero_glyph, hero_col) = weather_visual(weather.kind);
                draw_fluent_str_d2d(
                    self,
                    dc,
                    hero_glyph,
                    local(w_layout.hero_icon),
                    28.0,
                    if weather.available {
                        hero_col
                    } else {
                        pal.text_secondary
                    },
                    if weather.available { 0.98 } else { 0.72 },
                )?;
                let fmt_temp =
                    self.cached_text_format(design::fonts::scaled_size(27.0), true, 1)?;
                let fmt_city =
                    self.cached_text_format(design::fonts::scaled_size(13.0), true, 1)?;
                let fmt_cond =
                    self.cached_text_format(design::fonts::scaled_size(11.5), false, 1)?;
                let fmt_pill =
                    self.cached_text_format(design::fonts::scaled_size(9.5), true, 0)?;

                draw_text(
                    &weather.temp_text,
                    &fmt_temp,
                    local(w_layout.hero_temp),
                    &p_brush,
                );
                draw_text(
                    &weather.city_text,
                    &fmt_city,
                    local(w_layout.city_rect),
                    &p_brush,
                );
                draw_text(
                    &weather.condition_text,
                    &fmt_cond,
                    local(w_layout.cond_rect),
                    &s_brush,
                );

                // Compact rounded metric pills (up to 3 pills wrapped cleanly in 2 rows).
                let pills = [
                    weather.feels_like_pill.as_str(),
                    weather.humidity_pill.as_str(),
                    weather.wind_pill.as_str(),
                ];
                let pills_rc = local(w_layout.pills_rect);
                let pill_bg = dc.CreateSolidColorBrush(
                    &color_rgba(ink.0, ink.1, ink.2, if r.is_dark { 0.08 } else { 0.06 }),
                    None,
                )?;
                let pill_h = 18.0_f32;
                let pill_gap = 5.0_f32;
                let mut pill_offset = 0.0;
                let mut py = pills_rc.top;
                for text in pills {
                    if text.is_empty() {
                        continue;
                    }
                    let wtxt: Vec<u16> = text.encode_utf16().collect();
                    let text_w = self
                        .dwrite_factory
                        .CreateTextLayout(&wtxt, &fmt_pill, 160.0, pill_h)
                        .ok()
                        .and_then(|tl| {
                            let mut metrics = DWRITE_TEXT_METRICS::default();
                            tl.GetMetrics(&mut metrics).ok().map(|()| metrics.width)
                        })
                        .unwrap_or(44.0);
                    let pw = (text_w + 12.0).min(pills_rc.right - pills_rc.left);
                    if pill_offset > 0.0 && pill_offset + pw > pills_rc.right - pills_rc.left + 0.5 {
                        pill_offset = 0.0;
                        py += pill_h + 4.0;
                    }
                    if py + pill_h > pills_rc.bottom + 2.0 {
                        break;
                    }
                    let px = pills_rc.left + opentaskbar_ui::direction::inline_offset(
                        w_layout.direction, pills_rc.right - pills_rc.left, pw, pill_offset,
                    );
                    let prc = opentaskbar_design::d2d::d2d_rect(px, py, (px + pw).min(pills_rc.right), py + pill_h);
                    dc.FillRoundedRectangle(&rounded(prc, 6.0), &pill_bg);
                    draw_text(text, &fmt_pill, prc, &s_brush);
                    pill_offset += pw + pill_gap;
                }

                // Circular refresh button (`buttons[0]` -> ("weather", "refresh")).
                if let Some(&btn_rect) = layout.buttons.first() {
                    let brc = local(btn_rect);
                    let hovered = r.hovered_button == Some(0);
                    let pressed = r.pressed_button == Some(0);
                    let bg_alpha = if pressed {
                        if r.is_dark { 0.22 } else { 0.16 }
                    } else if hovered {
                        if r.is_dark { 0.14 } else { 0.10 }
                    } else if r.is_dark {
                        0.07
                    } else {
                        0.06
                    };
                    let btn_bg = dc.CreateSolidColorBrush(
                        &color_rgba(ink.0, ink.1, ink.2, bg_alpha),
                        None,
                    )?;
                    let btn_r = ((brc.right - brc.left).min(brc.bottom - brc.top) * 0.5).max(4.0);
                    dc.FillRoundedRectangle(&rounded(brc, btn_r), &btn_bg);
                    draw_fluent_str_d2d(
                        self,
                        dc,
                        "\u{E72C}",
                        brc,
                        11.5,
                        if hovered || pressed {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        },
                        if hovered || pressed { 0.96 } else { 0.84 },
                    )?;
                }

                // 2. Vertical separator.
                let div_brush = dc.CreateSolidColorBrush(
                    &color_rgba(ink.0, ink.1, ink.2, if r.is_dark { 0.10 } else { 0.08 }),
                    None,
                )?;
                let dx = w_layout.divider_x - pl;
                dc.DrawLine(
                    Vector2 {
                        X: dx,
                        Y: w_layout.divider_top - pt,
                    },
                    Vector2 {
                        X: dx,
                        Y: w_layout.divider_bottom - pt,
                    },
                    &div_brush,
                    1.0,
                    None,
                );

                // 3. Right column: 3-day thermal-bar forecast.
                let fmt_hdr_l =
                    self.cached_text_format(design::fonts::scaled_size(11.0), true, 1)?;
                let fmt_hdr_r =
                    self.cached_text_format(design::fonts::scaled_size(11.0), true, 2)?;
                let fmt_day =
                    self.cached_text_format(design::fonts::scaled_size(11.5), true, 1)?;
                let fmt_lo =
                    self.cached_text_format(design::fonts::scaled_size(10.5), false, 2)?;
                let fmt_hi =
                    self.cached_text_format(design::fonts::scaled_size(10.5), true, 1)?;

                let hdr_l = w_layout.forecast_title.0.min(w_layout.forecast_today_range.0) - pl;
                let hdr_r = w_layout.forecast_title.2.max(w_layout.forecast_today_range.2) - pl;
                let mut title_rc = local(w_layout.forecast_title);
                let mut range_rc = local(w_layout.forecast_today_range);
                if !weather.today_range_text.is_empty() {
                    let total_w = (hdr_r - hdr_l).max(40.0);
                    let hdr_gap = 6.0_f32;
                    let measure_hdr = |text: &str, fmt: &IDWriteTextFormat| -> f32 {
                        if text.is_empty() {
                            return 0.0;
                        }
                        let wtxt: Vec<u16> = text.encode_utf16().collect();
                        self.dwrite_factory
                            .CreateTextLayout(&wtxt, fmt, total_w, 24.0)
                            .ok()
                            .and_then(|tl| {
                                let mut metrics = DWRITE_TEXT_METRICS::default();
                                tl.GetMetrics(&mut metrics)
                                    .ok()
                                    .map(|()| metrics.widthIncludingTrailingWhitespace.ceil())
                            })
                            .unwrap_or(0.0)
                    };
                    let need_range = measure_hdr(&weather.today_range_text, &fmt_hdr_r) + 2.0;
                    let need_title = measure_hdr(&weather.forecast_title, &fmt_hdr_l);
                    let min_title_w = need_title.min(total_w * 0.60).max(40.0);
                    let range_w = need_range.min((total_w - hdr_gap - min_title_w).max(40.0));
                    if w_layout.direction.is_rtl() {
                        range_rc.left = hdr_l;
                        range_rc.right = (hdr_l + range_w).min(hdr_r);
                        title_rc.left = (range_rc.right + hdr_gap).min(hdr_r);
                        title_rc.right = hdr_r;
                    } else {
                        range_rc.right = hdr_r;
                        range_rc.left = (hdr_r - range_w).max(hdr_l);
                        title_rc.left = hdr_l;
                        title_rc.right = (range_rc.left - hdr_gap).max(hdr_l);
                    }
                }
                draw_text(&weather.forecast_title, &fmt_hdr_l, title_rc, &s_brush);
                draw_text(&weather.today_range_text, &fmt_hdr_r, range_rc, &s_brush);
                let sep_y = w_layout.forecast_sep_y - pt;
                dc.DrawLine(
                    Vector2 { X: hdr_l, Y: sep_y },
                    Vector2 { X: hdr_r, Y: sep_y },
                    &div_brush,
                    1.0,
                    None,
                );

                let track_brush = dc.CreateSolidColorBrush(
                    &color_rgba(ink.0, ink.1, ink.2, if r.is_dark { 0.16 } else { 0.12 }),
                    None,
                )?;
                let (bar_c0, bar_c1) = bar_endpoints(weather.kind);
                for (row, r_rect) in weather.forecast.iter().zip(w_layout.forecast_rows.iter()) {
                    let cols = crate::dock::dynamic_island::weather_forecast_columns(*r_rect, w_layout.direction);
                    let track_rc = local(cols.track);
                    let bar_l = track_rc.left;
                    let bar_r = track_rc.right;
                    let bar_cy = (track_rc.top + track_rc.bottom) * 0.5;

                    draw_text(
                        &row.day,
                        &fmt_day,
                        local(cols.day),
                        &p_brush,
                    );
                    let (fglyph, fcol) = weather_visual(row.kind);
                    draw_fluent_str_d2d(
                        self,
                        dc,
                        fglyph,
                        local(cols.icon),
                        14.0,
                        fcol,
                        0.96,
                    )?;
                    draw_text(
                        &row.low_text,
                        &fmt_lo,
                        local(cols.low),
                        &s_brush,
                    );
                    draw_text(
                        &row.high_text,
                        &fmt_hi,
                        local(cols.high),
                        &p_brush,
                    );

                    dc.FillRoundedRectangle(&rounded(track_rc, 2.5), &track_brush);

                    let span_w = (bar_r - bar_l).max(1.0);
                    let s0 = row.bar_start.clamp(0.0, 0.9);
                    let s1 = row.bar_end.clamp((s0 + 0.18).min(1.0), 1.0);
                    let fill_rc = opentaskbar_design::d2d::d2d_rect(bar_l + span_w * s0, track_rc.top, bar_l + span_w * s1, track_rc.bottom);
                    let stops = [
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: color_rgba(bar_c0.0, bar_c0.1, bar_c0.2, 0.95),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: color_rgba(bar_c1.0, bar_c1.1, bar_c1.2, 0.95),
                        },
                    ];
                    if let Ok(stop_col) = dc.CreateGradientStopCollection(
                        &stops,
                        D2D1_COLOR_SPACE_SRGB,
                        D2D1_COLOR_SPACE_SRGB,
                        D2D1_BUFFER_PRECISION_8BPC_UNORM,
                        D2D1_EXTEND_MODE_CLAMP,
                        D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
                    ) && let Ok(grad_brush) = dc.CreateLinearGradientBrush(
                        &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                            startPoint: Vector2 {
                                X: fill_rc.left,
                                Y: bar_cy,
                            },
                            endPoint: Vector2 {
                                X: fill_rc.right,
                                Y: bar_cy,
                            },
                        },
                        None,
                        &stop_col,
                    ) {
                        dc.FillRoundedRectangle(&rounded(fill_rc, 2.5), &grad_brush);
                    }
                }

                dc.SetTransform(&prev);
                return Ok(());
            }

            if let (Some(quotes), Some((viewport, max_scroll))) = (r.quotes, layout.quote_viewport) {
                use design::brand_paths::{
                    crypto_brand_color, crypto_brand_path, draw_path_data_logo, stock_brand_color,
                    stock_brand_path,
                };
                let header = self.cached_text_format(design::fonts::scaled_size(16.0), true, 1)?;
                let ticker = self.cached_text_format(design::fonts::scaled_size(13.0), true, 1)?;
                let price = self.cached_text_format(design::fonts::scaled_size(14.0), true, 2)?;
                draw_text(&r.spec.title, &header, local(layout.title), &p_brush);
                draw_text(
                    &r.spec.subtitle,
                    &fmt_value,
                    local(layout.subtitle),
                    &s_brush,
                );
                dc.PushAxisAlignedClip(
                    &local(viewport),
                    windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                let drawn = (|| -> Result<()> {
                    for (row, &rect) in quotes.iter().zip(&layout.rows) {
                        if rect.3 <= viewport.1 || rect.1 >= viewport.3 {
                            continue;
                        }
                        let rc = local(rect);
                        let (path, color) = match r.spec.widget_id.as_str() {
                            "crypto" => (
                                crypto_brand_path(&row.ticker),
                                crypto_brand_color(&row.ticker),
                            ),
                            // The Dock's Markets card lists BTC and ETH, the Island's stocks.
                            _ => (
                                stock_brand_path(&row.ticker)
                                    .or_else(|| crypto_brand_path(&row.ticker)),
                                stock_brand_color(&row.ticker)
                                    .or_else(|| crypto_brand_color(&row.ticker)),
                            ),
                        };
                        let icon = opentaskbar_design::d2d::d2d_rect(rc.left, rc.top + 12.0, rc.left + 24.0, rc.bottom - 12.0);
                        if let Some(path) = path {
                            let color = if row.ticker == "AAPL" {
                                pal.text_primary
                            } else {
                                color.unwrap_or(pal.text_primary)
                            };
                            draw_path_data_logo(&self.d2d_factory, dc, path, icon, color, 1.0)?;
                        } else {
                            let mark = if row.ticker == "GOLD" { "Au" } else { "⇄" };
                            draw_text(mark, &ticker, icon, &s_brush);
                        }
                        let split = rc.left + (rc.right - rc.left) * 0.5;
                        let label = opentaskbar_design::d2d::d2d_rect(rc.left + 36.0, rc.top, split, rc.bottom);
                        if let Some(name) = row.name() {
                            draw_text(
                                name,
                                &ticker,
                                opentaskbar_design::d2d::d2d_rect(label.left, label.top, label.right, rc.top + 28.0),
                                &p_brush,
                            );
                            draw_text(
                                &row.ticker,
                                &fmt_label,
                                opentaskbar_design::d2d::d2d_rect(label.left, rc.top + 24.0, label.right, label.bottom),
                                &s_brush,
                            );
                        } else {
                            draw_text(&row.ticker, &ticker, label, &p_brush);
                        }
                        draw_text(
                            &row.price,
                            &price,
                            opentaskbar_design::d2d::d2d_rect(split, rc.top, rc.right, if row.change.is_some() { rc.top + 28.0 } else { rc.bottom }),
                            &p_brush,
                        );
                        if let Some(change) = &row.change {
                            let color = if change.starts_with('+') {
                                pal.success
                            } else if change == "0.0%" {
                                pal.text_secondary
                            } else {
                                pal.danger
                            };
                            let brush = dc
                                .CreateSolidColorBrush(&color_rgba(color.0, color.1, color.2, 1.0), None)?;
                            draw_text(
                                change,
                                &fmt_value,
                                opentaskbar_design::d2d::d2d_rect(split, rc.top + 24.0, rc.right, rc.bottom),
                                &brush,
                            );
                        }
                    }
                    Ok(())
                })();
                dc.PopAxisAlignedClip();
                drawn?;
                if max_scroll > 0.0 && let Some(first) = layout.rows.first() {
                    let height = viewport.3 - viewport.1;
                    let thumb = height * height / (height + max_scroll);
                    let top = viewport.1 + (height - thumb) * (viewport.1 - first.1) / max_scroll;
                    let bounds = local((viewport.2 + 4.0, top, viewport.2 + 7.0, top + thumb));
                    dc.FillRoundedRectangle(&rounded(bounds, 1.5), &s_brush);
                }
} else             if let Some(dev) = r.spec.dev.as_ref() {
                use crate::widgets::{IslandDevBadgeTone, IslandDevBody, IslandDevIcon};

                let inner_l = 16.0_f32;
                let inner_r = (panel_w - 16.0).max(inner_l + 40.0);
                let inner_w = inner_r - inner_l;
                let inner_t = 12.0_f32;
                let link_count = dev.body.github_links().count();
                for (idx, &rect) in layout.buttons.iter().take(link_count).enumerate() {
                    let pressed = r.pressed_button == Some(idx);
                    if pressed || r.hovered_button == Some(idx) {
                        scratch.SetColor(&color_rgba(ink.0, ink.1, ink.2, if pressed { 0.16 } else { 0.09 }));
                        dc.FillRoundedRectangle(&rounded(local(rect), 6.0), &scratch);
                    }
                }
                let content_b = layout
                    .buttons
                    .get(link_count)
                    .map_or((panel_h - 12.0).max(inner_t + 32.0), |btn| {
                        (btn.1 - pt - 12.0).max(inner_t + 32.0)
                    });
                let divider_brush = dc.CreateSolidColorBrush(
                    &color_rgba(ink.0, ink.1, ink.2, if r.is_dark { 0.10 } else { 0.08 }),
                    None,
                )?;
                let ok_brush = dc.CreateSolidColorBrush(
                    &color_rgba(pal.success.0, pal.success.1, pal.success.2, 0.96),
                    None,
                )?;
                let fmt_dev_title =
                    self.cached_text_format(design::fonts::scaled_size(13.0), true, 1)?;
                let fmt_dev_meta =
                    self.cached_text_format(design::fonts::scaled_size(11.0), false, 2)?;
                let fmt_dev_meta_b =
                    self.cached_text_format(design::fonts::scaled_size(11.0), true, 2)?;
                let fmt_dev_item =
                    self.cached_text_format(design::fonts::scaled_size(12.0), false, 1)?;
                let fmt_dev_badge =
                    self.cached_text_format(design::fonts::scaled_size(10.0), true, 0)?;
                let fmt_dev_val =
                    self.cached_text_format(design::fonts::scaled_size(15.0), true, 1)?;
                let fmt_dev_val_c =
                    self.cached_text_format(design::fonts::scaled_size(14.0), true, 0)?;
                let fmt_dev_key =
                    self.cached_text_format(design::fonts::scaled_size(10.0), false, 1)?;
                let fmt_dev_key_c =
                    self.cached_text_format(design::fonts::scaled_size(10.0), false, 0)?;
                let fmt_stars_total =
                    self.cached_text_format(design::fonts::scaled_size(18.0), true, 1)?;

                if let IslandDevBody::StarsChart {
                    total_stars,
                    delta_text,
                    delta_positive,
                    points,
                } = &dev.body
                {
                        let star_rgb = if r.is_dark {
                            (0xff_u8, 0xd6_u8, 0x0a_u8)
                        } else {
                            (0xf5_u8, 0xb4_u8, 0x00_u8)
                        };
                        let hdr_h = 24.0_f32;
                        let hdr_cy = inner_t + hdr_h * 0.5;
                        let _ = design::brand_paths::draw_path_data_logo(
                            &self.d2d_factory,
                            dc,
                            design::brand_paths::GITHUB_STAR_PATH,
                            opentaskbar_design::d2d::d2d_rect(inner_l, hdr_cy - 8.0, inner_l + 16.0, hdr_cy + 8.0),
                            star_rgb,
                            0.98,
                        );
                        let count_l = inner_l + 24.0;
                        let count_r = (count_l + 84.0).min(inner_r);
                        draw_text(
                            total_stars,
                            &fmt_stars_total,
                            opentaskbar_design::d2d::d2d_rect(count_l, inner_t, count_r, inner_t + hdr_h),
                            &p_brush,
                        );
                        if let Some(delta) = delta_text.as_deref().filter(|s| !s.is_empty()) {
                            let delta_brush = if *delta_positive { &ok_brush } else { &s_brush };
                            draw_text(
                                delta,
                                &fmt_dev_title,
                                opentaskbar_design::d2d::d2d_rect((count_r + 4.0).min(inner_r), inner_t + 3.0, (inner_r - 56.0).max(count_r + 4.0), inner_t + hdr_h),
                                delta_brush,
                            );
                        }
                        if !dev.meta.is_empty() {
                            draw_text(
                                &dev.meta,
                                &fmt_dev_meta,
                                opentaskbar_design::d2d::d2d_rect((inner_r - 80.0).max(count_l), inner_t + 4.0, inner_r, inner_t + hdr_h),
                                &s_brush,
                            );
                        }
                        let sep_y = inner_t + hdr_h + 8.0;
                        dc.DrawLine(
                            Vector2 { X: inner_l, Y: sep_y },
                            Vector2 { X: inner_r, Y: sep_y },
                            &divider_brush,
                            1.0,
                            None,
                        );
                        // Entire bottom half dedicated to the star-growth area/line chart.
                        let chart_t = sep_y + 8.0;
                        let chart_b = content_b;
                        let chart_h = (chart_b - chart_t).max(24.0);
                        for step in [0.25_f32, 0.50, 0.75] {
                            let gy = chart_t + chart_h * step;
                            dc.DrawLine(
                                Vector2 { X: inner_l, Y: gy },
                                Vector2 { X: inner_r, Y: gy },
                                &divider_brush,
                                1.0,
                                None,
                            );
                        }
                        if !points.is_empty() {
                            let pad_y = 6.0_f32;
                            let span_h = (chart_h - pad_y * 2.0).max(8.0);
                            let pts: Vec<Vector2> = if points.len() >= 2 {
                                let last_i = (points.len() - 1) as f32;
                                points
                                    .iter()
                                    .enumerate()
                                    .map(|(i, &v)| Vector2 {
                                        X: inner_l + (i as f32 / last_i) * inner_w,
                                        Y: (chart_b - pad_y) - v.clamp(0.0, 1.0) * span_h,
                                    })
                                    .collect()
                            } else {
                                let y = (chart_b - pad_y) - points[0].clamp(0.0, 1.0) * span_h;
                                vec![
                                    Vector2 { X: inner_l, Y: y },
                                    Vector2 { X: inner_r, Y: y },
                                ]
                            };
                            let build_chart = |closed: bool| -> Result<ID2D1PathGeometry> {
                                let path = self.d2d_factory.CreatePathGeometry()?;
                                let sink = path.Open()?;
                                sink.BeginFigure(
                                    pts[0],
                                    if closed {
                                        windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_FILLED
                                    } else {
                                        D2D1_FIGURE_BEGIN_HOLLOW
                                    },
                                );
                                for pt_next in pts.iter().skip(1) {
                                    sink.AddLine(*pt_next);
                                }
                                if closed {
                                    let tip = pts.last().copied().unwrap_or(pts[0]);
                                    sink.AddLine(Vector2 {
                                        X: tip.X,
                                        Y: chart_b,
                                    });
                                    sink.AddLine(Vector2 {
                                        X: pts[0].X,
                                        Y: chart_b,
                                    });
                                    sink.EndFigure(
                                        windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_CLOSED,
                                    );
                                } else {
                                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                                }
                                sink.Close()?;
                                Ok(path.into())
                            };
                            if let Ok(area_path) = build_chart(true)
                                && let Ok(area_brush) = linear_grad_brush(
                                    dc,
                                    (inner_l, chart_t),
                                    (inner_l, chart_b),
                                    &[
                                        (0.0, color_rgba(star_rgb.0, star_rgb.1, star_rgb.2, 0.20)),
                                        (1.0, color_rgba(star_rgb.0, star_rgb.1, star_rgb.2, 0.0)),
                                    ],
                                )
                            {
                                dc.FillGeometry(&area_path, &area_brush, None);
                            }
                            if let Ok(line_path) = build_chart(false)
                                && let Ok(line_brush) = dc.CreateSolidColorBrush(
                                    &color_rgba(star_rgb.0, star_rgb.1, star_rgb.2, 0.98),
                                    None,
                                )
                            {
                                dc.DrawGeometry(&line_path, &line_brush, 2.0, None);
                                if let Some(&tip) = pts.last() {
                                    dc.FillEllipse(
                                        &D2D1_ELLIPSE {
                                            point: tip,
                                            radiusX: 3.0,
                                            radiusY: 3.0,
                                        },
                                        &line_brush,
                                    );
                                }
                            }
                    }
                } else if let IslandDevBody::GitHubColumns { columns } = &dev.body {
                    let hdr_l = 14.0_f32;
                    let hdr_r = (panel_w - 14.0).max(hdr_l + 40.0);
                    let hdr_t = 10.0_f32;
                    let hdr_h = 20.0_f32;
                    let hdr_cy = hdr_t + hdr_h * 0.5;
                    let fmt_gh_title =
                        self.cached_text_format(design::fonts::scaled_size(13.5), true, 1)?;
                    let fmt_gh_col =
                        self.cached_text_format(design::fonts::scaled_size(10.5), true, 1)?;
                    let fmt_gh_count =
                        self.cached_text_format(design::fonts::scaled_size(10.0), true, 0)?;
                    let fmt_gh_row =
                        self.cached_text_format(design::fonts::scaled_size(11.0), false, 1)?;

                    let _ = design::brand_paths::draw_path_data_logo(
                        &self.d2d_factory,
                        dc,
                        crate::dock::dcomp::island_dev_icon_path(dev.icon),
                        opentaskbar_design::d2d::d2d_rect(hdr_l, hdr_cy - 8.0, hdr_l + 16.0, hdr_cy + 8.0),
                        pal.text_primary,
                        0.96,
                    );

                    let badge_w = if dev.meta.is_empty() {
                        0.0
                    } else {
                        (self.live_text_width(&dev.meta, &fmt_dev_badge, 128.0) + 16.0)
                            .clamp(48.0, 140.0)
                    };
                    let title_r = if badge_w > 0.0 {
                        (hdr_r - badge_w - 8.0).max(hdr_l + 60.0)
                    } else {
                        hdr_r
                    };
                    draw_text(
                        &dev.title,
                        &fmt_gh_title,
                        opentaskbar_design::d2d::d2d_rect(hdr_l + 24.0, hdr_t, title_r, hdr_t + hdr_h),
                        &p_brush,
                    );
                    if !dev.meta.is_empty() {
                        let badge_rc = opentaskbar_design::d2d::d2d_rect((hdr_r - badge_w).max(hdr_l + 24.0), hdr_t + 1.0, hdr_r, hdr_t + hdr_h - 1.0);
                        let (bg_rgb, fg_rgb) = if dev.meta_positive {
                            (pal.success, pal.success)
                        } else if dev.meta == opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::GitHubActivityWorkflowFailed)
                        {
                            (pal.danger, pal.danger)
                        } else if dev.meta
                            == opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::GitHubActivityWorkflowRunning)
                        {
                            (pal.warning, pal.warning)
                        } else {
                            (ink, pal.text_secondary)
                        };
                        let bg_alpha = if r.is_dark { 0.18 } else { 0.14 };
                        scratch.SetColor(&color_rgba(bg_rgb.0, bg_rgb.1, bg_rgb.2, bg_alpha));
                        dc.FillRoundedRectangle(&rounded(badge_rc, 9.0), &scratch);
                        let badge_fg = dc.CreateSolidColorBrush(
                            &color_rgba(fg_rgb.0, fg_rgb.1, fg_rgb.2, 0.96),
                            None,
                        )?;
                        draw_text(&dev.meta, &fmt_dev_badge, badge_rc, &badge_fg);
                    }

                    let footer_top = layout
                        .buttons
                        .first()
                        .map_or(layout.panel.3 - 10.0, |btn| btn.1);
                    let geo = crate::dock::dynamic_island::island_github_columns_geometry(
                        layout.panel,
                        footer_top,
                        columns,
                    );
                    let box_fill = color_rgba(
                        ink.0,
                        ink.1,
                        ink.2,
                        if r.is_dark { 0.055 } else { 0.04 },
                    );
                    let box_stroke = color_rgba(
                        ink.0,
                        ink.1,
                        ink.2,
                        if r.is_dark { 0.11 } else { 0.09 },
                    );
                    let count_bg = color_rgba(
                        ink.0,
                        ink.1,
                        ink.2,
                        if r.is_dark { 0.11 } else { 0.08 },
                    );
                    let empty_label = opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::GitHubActivityColumnEmpty);

                    let mut btn_idx = 1usize;
                    for (col, col_geo) in columns.iter().zip(&geo.columns) {
                        let box_rc = local(col_geo.box_rect);
                        scratch.SetColor(&box_fill);
                        dc.FillRoundedRectangle(&rounded(box_rc, 10.0), &scratch);
                        scratch.SetColor(&box_stroke);
                        dc.DrawRoundedRectangle(&rounded(box_rc, 10.0), &scratch, 1.0, None);

                        let hdr_rc = local(col_geo.header_rect);
                        let count_text = col.count.to_string();
                        let count_w = (self.live_text_width(&count_text, &fmt_gh_count, 36.0)
                            + 10.0)
                            .clamp(20.0, 40.0);
                        let count_rc = opentaskbar_design::d2d::d2d_rect((hdr_rc.right - count_w).max(hdr_rc.left + 16.0), hdr_rc.top + 1.0, hdr_rc.right, hdr_rc.bottom - 1.0);
                        draw_text(
                            &col.label,
                            &fmt_gh_col,
                            opentaskbar_design::d2d::d2d_rect(hdr_rc.left, hdr_rc.top, (count_rc.left - 4.0).max(hdr_rc.left), hdr_rc.bottom),
                            &s_brush,
                        );
                        scratch.SetColor(&count_bg);
                        dc.FillRoundedRectangle(&rounded(count_rc, 7.0), &scratch);
                        draw_text(&count_text, &fmt_gh_count, count_rc, &p_brush);

                        if col.items.is_empty() {
                            draw_text(
                                empty_label,
                                &fmt_gh_row,
                                local(col_geo.empty_rect),
                                &s_brush,
                            );
                        } else {
                            for (item, &item_rect) in col.items.iter().zip(&col_geo.item_rects) {
                                let row_rc = local(item_rect);
                                let hovered = r.hovered_button == Some(btn_idx);
                                let pressed = r.pressed_button == Some(btn_idx);
                                if hovered || pressed {
                                    let alpha = match (r.is_dark, pressed) {
                                        (true, true) => 0.16,
                                        (true, false) => 0.10,
                                        (false, true) => 0.12,
                                        (false, false) => 0.07,
                                    };
                                    scratch.SetColor(&color_rgba(ink.0, ink.1, ink.2, alpha));
                                    dc.FillRoundedRectangle(&rounded(row_rc, 6.0), &scratch);
                                }
                                let row_text = format!("#{} {}", item.number, item.title);
                                draw_text(
                                    &row_text,
                                    &fmt_gh_row,
                                    opentaskbar_design::d2d::d2d_rect(row_rc.left + 4.0, row_rc.top, row_rc.right - 4.0, row_rc.bottom),
                                    &p_brush,
                                );
                                btn_idx += 1;
                            }
                        }
                    }

                    if let Some(&refresh_rect) = layout.buttons.first() {
                        let (label, primary) = r
                            .spec
                            .actions
                            .first()
                            .map_or((r.open_full_label, false), |a| (a.label.as_ref(), a.primary));
                        draw_action_button(0, local(refresh_rect), label, primary)?;
                    }
                    if let Some(&open_rect) = layout.buttons.get(btn_idx) {
                        draw_action_button(btn_idx, local(open_rect), r.open_full_label, false)?;
                    }
                    dc.SetTransform(&prev);
                    return Ok(());
                } else {
                    // Standard 8/12/16px card header: 16px vector mark + 13pt title + right meta.
                        let hdr_h = 20.0_f32;
                        let hdr_cy = inner_t + hdr_h * 0.5;
                        let icon_rgb = if dev.icon == IslandDevIcon::LeetCode {
                            if r.is_dark {
                                (0xff_u8, 0x9f_u8, 0x0a_u8)
                            } else {
                                (0xff_u8, 0x95_u8, 0x00_u8)
                            }
                        } else {
                            pal.text_primary
                        };
                        let _ = design::brand_paths::draw_path_data_logo(
                            &self.d2d_factory,
                            dc,
                            crate::dock::dcomp::island_dev_icon_path(dev.icon),
                            opentaskbar_design::d2d::d2d_rect(inner_l, hdr_cy - 8.0, inner_l + 16.0, hdr_cy + 8.0),
                            icon_rgb,
                            0.94,
                        );
                        let meta_w = if dev.meta.is_empty() { 0.0 } else { 140.0 };
                        draw_text(
                            &dev.title,
                            &fmt_dev_title,
                            opentaskbar_design::d2d::d2d_rect(inner_l + 24.0, inner_t, (inner_r - meta_w).max(inner_l + 60.0), inner_t + hdr_h),
                            &p_brush,
                        );
                        if !dev.meta.is_empty() {
                            let (m_fmt, m_brush) = if dev.meta_positive {
                                (&fmt_dev_meta_b, &ok_brush)
                            } else {
                                (&fmt_dev_meta, &s_brush)
                            };
                            let meta_top = inner_t + 2.0;
                            let meta_bottom = inner_t + hdr_h;
                            let meta_r = inner_r;
                            let meta_l = (meta_r - 160.0).max(inner_l + 24.0);
                            let streak_meta = matches!(dev.body, IslandDevBody::Heatmap { .. })
                                .then(|| dev.meta.split_once(" · "))
                                .flatten();
                            if let Some((total, days)) = streak_meta {
                                let days_w = self.live_text_width(days, m_fmt, 72.0);
                                let total_w = self.live_text_width(&format!("{total} ·"), m_fmt, 72.0);
                                let glyph_w = 13.0_f32;
                                let gap = 3.0_f32;
                                let days_l = (meta_r - days_w).max(meta_l);
                                let glyph_r = (days_l - gap).max(meta_l);
                                let glyph_l = (glyph_r - glyph_w).max(meta_l);
                                let total_r = (glyph_l - gap).max(meta_l);
                                let total_l = (total_r - total_w).max(meta_l);
                                draw_text(
                                    &format!("{total} ·"),
                                    m_fmt,
                                    opentaskbar_design::d2d::d2d_rect(total_l, meta_top, total_r, meta_bottom),
                                    m_brush,
                                );
                                // Same streak mark as the contributions flyout tile.
                                let _ = draw_fluent_str_d2d(
                                    self,
                                    dc,
                                    "\u{E945}",
                                    opentaskbar_design::d2d::d2d_rect(glyph_l, meta_top, glyph_r, meta_bottom),
                                    12.0,
                                    pal.text_secondary,
                                    0.92,
                                );
                                draw_text(
                                    days,
                                    m_fmt,
                                    opentaskbar_design::d2d::d2d_rect(days_l, meta_top, meta_r, meta_bottom),
                                    m_brush,
                                );
                            } else {
                                draw_text(
                                    &dev.meta,
                                    m_fmt,
                                    opentaskbar_design::d2d::d2d_rect(meta_l, meta_top, meta_r, meta_bottom),
                                    m_brush,
                                );
                            }
                        }
                        let body_t = inner_t + hdr_h + 12.0;
                        let body_h = (content_b - body_t).max(20.0);

                        match &dev.body {
                            IslandDevBody::GitHubList {
                                items,
                                empty_message,
                                ..
                            } => {
                                if items.is_empty() {
                                    if let Some(msg) = empty_message {
                                        draw_text(
                                            msg,
                                            &fmt_dev_item,
                                            opentaskbar_design::d2d::d2d_rect(inner_l, body_t + 8.0, inner_r, content_b),
                                            &s_brush,
                                        );
                                    }
                                } else {
                                    let badge_bg = dc.CreateSolidColorBrush(
                                        &color_rgba(
                                            ink.0,
                                            ink.1,
                                            ink.2,
                                            if r.is_dark { 0.08 } else { 0.06 },
                                        ),
                                        None,
                                    )?;
                                    for (i, (item, &rect)) in items.iter().zip(&layout.rows).enumerate() {
                                        let row = local(rect);
                                        let (rt, rb) = (row.top, row.bottom);
                                        let rcy = (rt + rb) * 0.5;
                                        if i > 0 {
                                            dc.DrawLine(
                                                Vector2 { X: inner_l, Y: rt },
                                                Vector2 { X: inner_r, Y: rt },
                                                &divider_brush,
                                                1.0,
                                                None,
                                            );
                                        }
                                        let glyph_path = if item.is_pr {
                                            design::brand_paths::GITHUB_PR_PATH
                                        } else {
                                            design::brand_paths::GITHUB_ISSUE_PATH
                                        };
                                        let glyph_rgb = match item.tone {
                                            IslandDevBadgeTone::Open => pal.success,
                                                                                                                                        };
                                        let _ = design::brand_paths::draw_path_data_logo(
                                            &self.d2d_factory,
                                            dc,
                                            glyph_path,
                                            opentaskbar_design::d2d::d2d_rect(inner_l, rcy - 7.0, inner_l + 14.0, rcy + 7.0),
                                            glyph_rgb,
                                            0.96,
                                        );
                                        let badge_w = if item.badge.is_empty() { 0.0 } else { 44.0 };
                                        let num_w = 42.0_f32;
                                        let title_r =
                                            (inner_r - badge_w - num_w - 12.0).max(inner_l + 60.0);
                                        draw_text(
                                            &item.title,
                                            &fmt_dev_item,
                                            opentaskbar_design::d2d::d2d_rect(inner_l + 22.0, rt + 3.0, title_r, rb),
                                            &p_brush,
                                        );
                                        draw_text(
                                            &item.number,
                                            &fmt_dev_meta,
                                            opentaskbar_design::d2d::d2d_rect(title_r + 4.0, rt + 4.0, (inner_r - badge_w - 6.0).max(title_r + 8.0), rb),
                                            &s_brush,
                                        );
                                        if !item.badge.is_empty() {
                                            let brc = opentaskbar_design::d2d::d2d_rect(inner_r - badge_w, rcy - 8.5, inner_r, rcy + 8.5);
                                            dc.FillRoundedRectangle(&rounded(brc, 8.5), &badge_bg);
                                            draw_text(
                                                &item.badge,
                                                &fmt_dev_badge,
                                                brc,
                                                &s_brush,
                                            );
                                        }
                                    }
                                }
                            }
                            IslandDevBody::Heatmap {
                                cells,
                                first_day,
                                summary,
                                less_label,
                                more_label,
                            } => {
                                use crate::dock::dynamic_island::{
                                    DEV_HEATMAP_GAP, DEV_HEATMAP_MONTHS_H,
                                    dev_heatmap_month_labels, dev_heatmap_metrics,
                                };
                                use crate::widgets::telemetry;
                                const ROWS: usize = 7;
                                let weeks = cells.len() / ROWS;
                                let grid = dev_heatmap_metrics(inner_w, body_h, weeks);
                                // Oldest weeks are trimmed first; the newest stays flush right.
                                let skipped = cells.len().saturating_sub(grid.cols * ROWS);
                                let grid_w = grid.cols as f32 * (grid.cell_w + grid.col_gap)
                                    - grid.col_gap;
                                let grid_l = inner_r - grid_w;
                                let col_x = |col: usize| {
                                    grid_l + col as f32 * (grid.cell_w + grid.col_gap)
                                };
                                let grid_t = if grid.months {
                                    body_t + DEV_HEATMAP_MONTHS_H
                                } else {
                                    body_t
                                };
                                let palette = design::HeatmapPalette::GitHubGreen;
                                let mut brushes = Vec::with_capacity(5);
                                for level in 0..=4u8 {
                                    let (rgb, alpha) = palette.level_rgba(level, r.is_dark);
                                    brushes.push(dc.CreateSolidColorBrush(
                                        &color_rgba(rgb.0, rgb.1, rgb.2, alpha),
                                        None,
                                    )?);
                                }
                                if grid.months {
                                    let first = first_day + skipped as i64;
                                    for (col, month) in dev_heatmap_month_labels(first, grid.cols) {
                                        let name = telemetry::short_name(telemetry::month_name(month));
                                        draw_text(
                                            &name,
                                            &fmt_dev_key,
                                            opentaskbar_design::d2d::d2d_rect(col_x(col), body_t, col_x(col) + 26.0, body_t + 11.0),
                                            &s_brush,
                                        );
                                    }
                                }
                                for col in 0..grid.cols {
                                    for row in 0..ROWS {
                                        let idx = skipped + col * ROWS + row;
                                        let level =
                                            usize::from(cells.get(idx).copied().unwrap_or(0).min(4));
                                        let x = col_x(col);
                                        let y = grid_t + row as f32 * (grid.cell_h + DEV_HEATMAP_GAP);
                                        dc.FillRoundedRectangle(
                                            &rounded(
                                                opentaskbar_design::d2d::d2d_rect(x, y, x + grid.cell_w, y + grid.cell_h),
                                                2.0,
                                            ),
                                            &brushes[level],
                                        );
                                    }
                                }
                                // One bottom row: range caption left, Less / swatches / More right.
                                let grid_h = (grid.cell_h + DEV_HEATMAP_GAP) * ROWS as f32
                                    - DEV_HEATMAP_GAP;
                                let ly = (grid_t + grid_h + 6.0).min(content_b - 12.0);
                                let text_w = |text: &str| -> Result<f32> {
                                    let wide: Vec<u16> = text.encode_utf16().collect();
                                    let layout = self.dwrite_factory.CreateTextLayout(
                                        &wide,
                                        &fmt_dev_key,
                                        inner_w,
                                        13.0,
                                    )?;
                                    let mut metrics = DWRITE_TEXT_METRICS::default();
                                    layout.GetMetrics(&mut metrics)?;
                                    Ok(metrics.widthIncludingTrailingWhitespace.ceil())
                                };
                                let row = |left: f32, width: f32| opentaskbar_design::d2d::d2d_rect(left, ly - 1.0, left + width, ly + 12.0);
                                let more_w = text_w(more_label)?;
                                let more_l = inner_r - more_w;
                                // Five 9 DIP swatches on an 11 DIP pitch.
                                let sw_x = more_l - 4.0 - 53.0;
                                let less_w = text_w(less_label)?;
                                let less_l = sw_x - 4.0 - less_w;
                                draw_text(less_label, &fmt_dev_key, row(less_l, less_w), &s_brush);
                                for (lvl, brush) in brushes.iter().enumerate() {
                                    let sx = sw_x + lvl as f32 * 11.0;
                                    dc.FillRoundedRectangle(
                                        &rounded(
                                            opentaskbar_design::d2d::d2d_rect(sx, ly + 1.0, sx + 9.0, ly + 10.0),
                                            2.0,
                                        ),
                                        brush,
                                    );
                                }
                                draw_text(more_label, &fmt_dev_key, row(more_l, more_w), &s_brush);
                                // The caption names the whole range, so it needs every week.
                                let summary_w = text_w(summary)?;
                                if grid.cols == weeks && inner_l + summary_w + 8.0 <= less_l {
                                    draw_text(
                                        summary,
                                        &fmt_dev_key,
                                        row(inner_l, summary_w),
                                        &s_brush,
                                    );
                                }
                            }
                            IslandDevBody::StatGrid {
                                columns,
                                boxed,
                                cells,
                                progress,
                                sparkline,
                            } => {
                                let cols = (*columns).max(1) as usize;
                                let gap = if *boxed { 8.0_f32 } else { 12.0_f32 };
                                let col_w =
                                    ((inner_w - gap * (cols as f32 - 1.0)) / cols as f32).max(24.0);
                                let grid_h = if *boxed { 48.0_f32 } else { 38.0_f32 };
                                let box_bg = dc.CreateSolidColorBrush(
                                    &color_rgba(
                                        ink.0,
                                        ink.1,
                                        ink.2,
                                        if r.is_dark { 0.06 } else { 0.04 },
                                    ),
                                    None,
                                )?;
                                for (i, cell) in cells.iter().take(cols).enumerate() {
                                    let x = inner_l + i as f32 * (col_w + gap);
                                    let cell_rc = opentaskbar_design::d2d::d2d_rect(x, body_t, (x + col_w).min(inner_r), (body_t + grid_h).min(content_b));
                                    let val_brush = if cell.accent_positive {
                                        &ok_brush
                                    } else {
                                        &p_brush
                                    };
                                    if *boxed {
                                        dc.FillRoundedRectangle(&rounded(cell_rc, 8.0), &box_bg);
                                        draw_text(
                                            &cell.value,
                                            &fmt_dev_val_c,
                                            opentaskbar_design::d2d::d2d_rect(cell_rc.left, cell_rc.top + 6.0, cell_rc.right, cell_rc.top + 26.0),
                                            val_brush,
                                        );
                                        draw_text(
                                            &cell.label,
                                            &fmt_dev_key_c,
                                            opentaskbar_design::d2d::d2d_rect(cell_rc.left, cell_rc.top + 27.0, cell_rc.right, cell_rc.bottom - 4.0),
                                            &s_brush,
                                        );
                                    } else {
                                        draw_text(
                                            &cell.value,
                                            &fmt_dev_val,
                                            opentaskbar_design::d2d::d2d_rect(cell_rc.left, cell_rc.top, cell_rc.right, cell_rc.top + 21.0),
                                            val_brush,
                                        );
                                        draw_text(
                                            &cell.label,
                                            &fmt_dev_key,
                                            opentaskbar_design::d2d::d2d_rect(cell_rc.left, cell_rc.top + 22.0, cell_rc.right, cell_rc.bottom),
                                            &s_brush,
                                        );
                                    }
                                }
                                let sub_t = body_t + grid_h + 12.0;
                                if let Some((ratio, label)) = progress
                                    && sub_t + 14.0 <= content_b
                                {
                                    let label_w = if label.is_empty() { 0.0 } else { 84.0 };
                                    let bar_r = (inner_r - label_w - 8.0).max(inner_l + 40.0);
                                    let bar_rc = opentaskbar_design::d2d::d2d_rect(inner_l, sub_t + 4.0, bar_r, sub_t + 10.0);
                                    let track_b = dc.CreateSolidColorBrush(
                                        &color_rgba(
                                            ink.0,
                                            ink.1,
                                            ink.2,
                                            if r.is_dark { 0.14 } else { 0.10 },
                                        ),
                                        None,
                                    )?;
                                    dc.FillRoundedRectangle(&rounded(bar_rc, 3.0), &track_b);
                                    let fw = (bar_rc.right - bar_rc.left) * ratio.clamp(0.0, 1.0);
                                    if fw > 1.0 {
                                        dc.FillRoundedRectangle(
                                            &rounded(
                                                opentaskbar_design::d2d::d2d_rect(bar_rc.left, bar_rc.top, bar_rc.left + fw, bar_rc.bottom),
                                                3.0,
                                            ),
                                            &p_brush,
                                        );
                                    }
                                    if !label.is_empty() {
                                        draw_text(
                                            label,
                                            &fmt_dev_meta,
                                            opentaskbar_design::d2d::d2d_rect(bar_r + 8.0, sub_t, inner_r, sub_t + 16.0),
                                            &s_brush,
                                        );
                                    }
                                } else if let Some(pts_raw) = sparkline
                                    && pts_raw.len() >= 2
                                    && sub_t + 16.0 <= content_b
                                {
                                    let spark_h = (content_b - sub_t - 4.0).clamp(16.0, 40.0);
                                    let last_i = (pts_raw.len() - 1) as f32;
                                    if let Ok(path) = self.d2d_factory.CreatePathGeometry()
                                        && let Ok(sink) = path.Open()
                                    {
                                        for (i, &v) in pts_raw.iter().enumerate() {
                                            let pt_v = Vector2 {
                                                X: inner_l + (i as f32 / last_i) * inner_w,
                                                Y: (sub_t + spark_h)
                                                    - v.clamp(0.0, 1.0) * (spark_h - 4.0)
                                                    - 2.0,
                                            };
                                            if i == 0 {
                                                sink.BeginFigure(pt_v, D2D1_FIGURE_BEGIN_HOLLOW);
                                            } else {
                                                sink.AddLine(pt_v);
                                            }
                                        }
                                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                                        if sink.Close().is_ok()
                                            && let Ok(line_b) = dc.CreateSolidColorBrush(
                                                &color_rgba(accent.0, accent.1, accent.2, 0.96),
                                                None,
                                            )
                                        {
                                            dc.DrawGeometry(&path, &line_b, 2.0, None);
                                        }
                                    }
                                }
                            }
                            IslandDevBody::StarsChart { .. }
                            | IslandDevBody::GitHubColumns { .. } => {}
                        }
                }
            } else {
                draw_text(&r.spec.title, &fmt_title, local(layout.title), &s_brush);
                // Long status headlines step down in size before they are cut off.
                let fmt_headline = self.fitted_text_format(
                    &r.spec.headline,
                    &[20.0, 17.0, 14.0, 12.0],
                    1,
                    layout.headline.2 - layout.headline.0,
                )?;
                draw_text(
                    &r.spec.headline,
                    &fmt_headline,
                    local(layout.headline),
                    &p_brush,
                );
                draw_text(&r.spec.subtitle, &fmt_sub, local(layout.subtitle), &s_brush);

                let track = color_rgba(ink.0, ink.1, ink.2, if r.is_dark { 0.14 } else { 0.10 });
                for (row, rect) in r.spec.rows.iter().zip(layout.rows.iter()) {
                    let rc = local(*rect);
                    let text_bottom = if row.progress.is_some() {
                        rc.bottom - 7.0
                    } else {
                        rc.bottom
                    };
                    // The label takes what it needs up to 58 %, the value gets the rest, so
                    // neither is cut off while the other leaves space unused. Add a small
                    // safety margin because `draw_text` lays out without tabular numerals.
                    let max_label_w = (rc.right - rc.left) * 0.58;
                    let label_w = (self.live_text_width(&row.label, &fmt_label, max_label_w) + 2.0)
                        .min(max_label_w);
                    draw_text(
                        &row.label,
                        &fmt_label,
                        opentaskbar_design::d2d::d2d_rect(rc.left, rc.top, rc.left + label_w, text_bottom),
                        &s_brush,
                    );
                    draw_text(
                        &row.value,
                        &fmt_value,
                        opentaskbar_design::d2d::d2d_rect((rc.left + label_w + 8.0).min(rc.right), rc.top, rc.right, text_bottom),
                        &p_brush,
                    );
                    if let Some(progress) = row.progress.filter(|p| p.is_finite()) {
                        let ratio = progress.clamp(0.0, 1.0);
                        let bar = opentaskbar_design::d2d::d2d_rect(rc.left, rc.bottom - 5.0, rc.right, rc.bottom - 1.0);
                        scratch.SetColor(&track);
                        dc.FillRoundedRectangle(&rounded(bar, 2.0), &scratch);
                        let fill_w = (bar.right - bar.left) * ratio;
                        if fill_w >= 1.0 {
                            let color = if ratio >= 0.9 {
                                pal.danger
                            } else if ratio >= 0.75 {
                                pal.warning
                            } else {
                                accent
                            };
                            scratch.SetColor(&color_rgba(color.0, color.1, color.2, 0.95));
                            dc.FillRoundedRectangle(
                                &rounded(
                                    opentaskbar_design::d2d::d2d_rect(bar.left, bar.top, bar.left + fill_w.max(4.0), bar.bottom),
                                    2.0,
                                ),
                                &scratch,
                            );
                        }
                    }
                }
            }
            let links = r.spec.dev.as_ref().map_or(0, |dev| dev.body.github_links().count());
            for (idx, rect) in layout.buttons.iter().enumerate().skip(links) {
                let (label, primary) = match r.spec.actions.get(idx - links) {
                    Some(action) => (action.label.as_ref(), action.primary),
                    None => (r.open_full_label, false),
                };
                draw_action_button(idx, local(*rect), label, primary)?;
            }
            dc.SetTransform(&prev);
            Ok(())
        })
    }

    fn draw_island_detail<T>(
        &self,
        draw: impl FnOnce(u32, u32, &mut dyn FnMut(&ID2D1DeviceContext) -> Result<()>) -> Result<T>,
        width: u32,
        height: u32,
        mut paint: impl FnMut(&ID2D1DeviceContext) -> Result<()>,
    ) -> Result<T> {
        draw(width, height, &mut paint)
    }
}

/// Rounds a drawn surface size up to the next capacity step.
///
/// A transition (Dynamic Island expand/maximize, theme morph) changes a
/// surface's pixel size on almost every frame. Allocating one GPU texture per
/// frame churns DirectComposition surfaces for no visual gain. Capacity grows
/// in 25 % steps aligned to 8 px, so the retained texture is at most about
/// 1.25x the drawn size per dimension while a whole transition allocates only
/// once per crossed step.
fn surface_capacity(value: u32) -> u32 {
    let value = value.max(1);
    (value + value / 4).max(8).next_multiple_of(8)
}

/// Whether a retained texture of `capacity` may serve a draw of `requested`
/// pixels. It must cover the draw, and it is released once it is more than
/// twice the drawn size (plus alignment slack) so shrinking transitions reuse
/// one texture instead of stepping down through every capacity bucket. The
/// retention is therefore bounded at 2x per dimension.
fn surface_serves(capacity: u32, requested: u32) -> bool {
    let requested = requested.max(1);
    requested <= capacity && capacity <= requested.saturating_mul(2).saturating_add(16)
}

/// A DirectComposition surface owned by a long-lived dock visual.
///
/// Keeps the pixel size it was created with so a theme repaint can redraw the
/// same texture in place instead of allocating a new GPU surface. Recreation
/// only happens when the size really changed (DPI, pill height, geometry), or
/// when the caller replaces the surface explicitly.
///
/// Surfaces created through [`draw_into`](Self::draw_into) store a capacity
/// rounded up by [`surface_capacity`] instead of the exact drawn size; the
/// pixels outside the drawn area stay transparent. Slots created with
/// [`new`](Self::new) keep the exact size that [`update`](Self::update)
/// depends on.
#[derive(Clone)]
pub(crate) struct OwnedSurface {
    surface: IDCompositionSurface,
    width: u32,
    height: u32,
}

impl OwnedSurface {
    pub(crate) fn new(surface: IDCompositionSurface, width: u32, height: u32) -> Self {
        Self {
            surface,
            width: width.max(1),
            height: height.max(1),
        }
    }

    pub(crate) fn surface(&self) -> &IDCompositionSurface {
        &self.surface
    }

    /// Repaints `slot` in place when the existing surface is still the right
    /// capacity for `(width, height)`, otherwise allocates a new
    /// `IDCompositionSurface`. Returns `Ok(true)` when a new surface was created
    /// and the owning `VisualNode` must call `set_content`.
    pub(crate) fn draw_into<F>(
        slot: &mut Option<Self>,
        engine: &DcompEngine,
        width: u32,
        height: u32,
        draw: F,
    ) -> Result<bool>
    where
        F: FnOnce(&windows::Win32::Graphics::Direct2D::ID2D1RenderTarget) -> Result<()>,
    {
        Self::draw_into_context(slot, engine, width, height, |dc| draw(dc))
    }

    /// [`draw_into`](Self::draw_into) for painters that need the device context.
    pub(crate) fn draw_into_context<F>(
        slot: &mut Option<Self>,
        engine: &DcompEngine,
        width: u32,
        height: u32,
        draw: F,
    ) -> Result<bool>
    where
        F: FnOnce(&windows::Win32::Graphics::Direct2D::ID2D1DeviceContext) -> Result<()>,
    {
        let (w, h) = (width.max(1), height.max(1));
        if let Some(existing) = slot.as_ref()
            && surface_serves(existing.width, w)
            && surface_serves(existing.height, h)
        {
            match engine.repaint_surface(&existing.surface, w, h, |dc, _, _| draw(dc)) {
                Ok(()) => {
                    record(Counter::SurfaceReused);
                    return Ok(false);
                }
                Err(error) => {
                    // Drop the dead surface so the next retry allocates a fresh one
                    // instead of looping on an invalidated swap backing.
                    log_graphics_error(
                        "OwnedSurface in-place repaint failed; dropping retained surface",
                        format_args!("({w}x{h}): {error}"),
                    );
                    *slot = None;
                    return Err(error);
                }
            }
        }
        let (cw, ch) = (surface_capacity(w), surface_capacity(h));
        let surface = engine.draw_surface(cw, ch, |dc, _, _| draw(dc))?;
        *slot = Some(Self::new(surface, cw, ch));
        Ok(true)
    }

    /// Repaints on the compatible surface, or recreates it when the pixel size
    /// changed. Returns whether the surface object was replaced. A failed
    /// recreation keeps the previous surface (stale but valid) and is logged.
    pub(crate) fn update(
        &mut self,
        engine: &DcompEngine,
        width: u32,
        height: u32,
        draw: impl FnOnce(&ID2D1DeviceContext, f32, f32) -> Result<()>,
    ) -> bool {
        let (w, h) = (width.max(1), height.max(1));
        if (w, h) == (self.width, self.height) {
            if let Err(error) = engine.repaint_surface(&self.surface, w, h, draw) {
                opentaskbar_core::log::warn(format!("Surface repaint failed ({w}x{h}): {error}"));
            }
            return false;
        }
        match engine.draw_surface(w, h, draw) {
            Ok(surface) => {
                self.surface = surface;
                self.width = w;
                self.height = h;
                true
            }
            Err(error) => {
                opentaskbar_core::log::warn(format!(
                    "Surface recreation failed ({w}x{h}): {error}"
                ));
                false
            }
        }
    }
}

impl std::ops::Deref for OwnedSurface {
    type Target = IDCompositionSurface;

    fn deref(&self) -> &Self::Target {
        &self.surface
    }
}

/// Tracks the children attached to one container (bottom to top) so a visual
/// rebuild can apply only the structural delta instead of clearing the whole
/// container: unchanged nodes are never detached or re-added.
#[derive(Default)]
pub(crate) struct AttachedChildren {
    children: Vec<VisualNode>,
    /// A COM call failed: the recorded order may not match the real tree, so
    /// the next reconcile clears and re-attaches from scratch.
    invalid: bool,
}

impl AttachedChildren {
    /// Reconciles `parent`'s children with `desired` (bottom to top) and
    /// returns whether the tree changed.
    ///
    /// The longest common prefix and suffix are kept; only the middle is
    /// detached and inserted again. Insertions use the neighbouring attached
    /// node as the reference, so the final z-order always equals `desired`.
    pub(crate) fn reconcile(
        &mut self,
        dcomp: &DcompEngine,
        parent: &IDCompositionVisual,
        desired: &[&VisualNode],
    ) -> bool {
        if !self.invalid && self.matches(desired) {
            return false;
        }
        if !self.invalid && self.apply_delta(dcomp, parent, desired) {
            return true;
        }
        if !self.invalid {
            log_graphics_error(
                "AttachedChildren apply_delta failed; falling back to reattach_all",
                format_args!("(prev={}, next={})", self.children.len(), desired.len()),
            );
        }
        self.reattach_all(dcomp, parent, desired);
        true
    }

    /// Attached COM identities, bottom to top (tests only).
    #[cfg(test)]
    pub(crate) fn attached_ids(&self) -> Vec<*mut core::ffi::c_void> {
        self.children
            .iter()
            .map(|child| child.visual.as_raw())
            .collect()
    }

    fn matches(&self, desired: &[&VisualNode]) -> bool {
        self.children.len() == desired.len()
            && self
                .children
                .iter()
                .zip(desired)
                .all(|(attached, wanted)| same_node(attached, wanted))
    }

    /// Applies only the changed middle. Returns false (leaving `invalid` to the
    /// caller) when a COM call fails.
    fn apply_delta(
        &mut self,
        dcomp: &DcompEngine,
        parent: &IDCompositionVisual,
        desired: &[&VisualNode],
    ) -> bool {
        let mut prefix = 0;
        while prefix < self.children.len()
            && prefix < desired.len()
            && same_node(&self.children[prefix], desired[prefix])
        {
            prefix += 1;
        }
        let mut suffix = 0;
        while suffix < self.children.len() - prefix
            && suffix < desired.len() - prefix
            && same_node(
                &self.children[self.children.len() - 1 - suffix],
                desired[desired.len() - 1 - suffix],
            )
        {
            suffix += 1;
        }
        let middle_end = self.children.len() - suffix;
        // Detach top-down so the remaining entries are still attached.
        for child in self.children[prefix..middle_end].iter().rev() {
            if !dcomp.remove_child(parent, child) {
                return false;
            }
        }
        let inserted = &desired[prefix..desired.len() - suffix];
        let attached = if prefix > 0 {
            let mut reference = self.children[prefix - 1].clone();
            for child in inserted {
                if !dcomp.insert_child_above(parent, child, &reference) {
                    return false;
                }
                reference = (*child).clone();
            }
            true
        } else if suffix > 0 {
            let mut reference = desired[desired.len() - suffix].clone();
            for child in inserted.iter().rev() {
                if !dcomp.insert_child_below(parent, child, &reference) {
                    return false;
                }
                reference = (*child).clone();
            }
            true
        } else {
            inserted.iter().all(|child| dcomp.add_child(parent, child))
        };
        if !attached {
            return false;
        }
        self.children.drain(prefix..middle_end);
        for (offset, child) in inserted.iter().enumerate() {
            self.children.insert(prefix + offset, (*child).clone());
        }
        true
    }

    /// Safe fallback: clears the container and attaches `desired` in order.
    /// Keeps `invalid` set if a call fails so the next reconcile retries.
    fn reattach_all(
        &mut self,
        dcomp: &DcompEngine,
        parent: &IDCompositionVisual,
        desired: &[&VisualNode],
    ) {
        dcomp.remove_all_children(parent);
        self.children.clear();
        self.invalid = false;
        for child in desired {
            if !dcomp.add_child(parent, child) {
                log_graphics_error(
                    "AttachedChildren reattach_all failed; tree marked invalid",
                    format_args!(
                        "(attached={}, desired={})",
                        self.children.len(),
                        desired.len()
                    ),
                );
                self.invalid = true;
                return;
            }
            self.children.push((*child).clone());
        }
    }
}

/// Identity of an attached visual: clones share the same COM object.
fn same_node(a: &VisualNode, b: &VisualNode) -> bool {
    a.visual.as_raw() == b.visual.as_raw()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_text_objects_are_reused_per_key_and_rebuilt_on_change() {
        let key = TextKey {
            family: "Segoe UI".to_owned(),
            font_revision: 0,
            locale: "en-us".to_owned(),
            tooltip_size: 12.0f32.to_bits(),
            fallback_size: 18.0f32.to_bits(),
            rtl: false,
        };
        let first = shared_text_for(key.clone()).expect("DirectWrite resources");
        let second = shared_text_for(key.clone()).expect("DirectWrite resources");
        assert_eq!(
            first.tooltip.as_raw(),
            second.tooltip.as_raw(),
            "an unchanged key must reuse the same shared format"
        );
        assert_eq!(first.factory.as_raw(), second.factory.as_raw());

        // Repaired font files keep the family name and still need new formats.
        let repaired = shared_text_for(TextKey {
            font_revision: 1,
            ..key.clone()
        })
        .expect("DirectWrite resources");
        assert_ne!(first.tooltip.as_raw(), repaired.tooltip.as_raw());

        // Any shaping input (here the language direction) invalidates the cache.
        let changed = shared_text_for(TextKey { rtl: true, ..key }).expect("DirectWrite resources");
        assert_ne!(first.tooltip.as_raw(), changed.tooltip.as_raw());
        assert_ne!(first.fallback.as_raw(), changed.fallback.as_raw());
    }

    #[test]
    fn release_thread_resources_clears_cached_dcomp_and_text_safely() {
        let engine = DcompEngine::for_previews().expect("headless preview engine");
        drop(engine);
        assert!(SHARED_DCOMP.with(|slot| slot.borrow().is_some()));
        assert!(SHARED_TEXT.with(|slot| slot.borrow().is_some()));

        release_thread_resources();
        assert!(SHARED_DCOMP.with(|slot| slot.borrow().is_none()));
        assert!(SHARED_TEXT.with(|slot| slot.borrow().is_none()));

        // Must remain safe and idempotent when called again.
        release_thread_resources();
        assert!(SHARED_DCOMP.with(|slot| slot.borrow().is_none()));
    }
}
