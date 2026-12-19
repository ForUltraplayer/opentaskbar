//! One-shot widget snapshot for the cross-surface drag ghost.
//!
//! The ghost lives in a small layered popup, so it cannot host a DirectComposition
//! visual of the source surface. Instead the exact chip painter runs once at drag
//! start against a DIB-backed `ID2D1DCRenderTarget`: Direct2D writes straight into
//! the layered window's bitmap, with no GPU readback and no second widget design
//! system. A DPI change on another monitor repaints the same snapshot; pointer
//! moves only reposition the already-painted window.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, ID2D1DCRenderTarget,
};
use windows::Win32::Graphics::Gdi::HDC as D2dHdc;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, HBITMAP, HDC, HGDIOBJ, SelectObject,
};

use crate::dock::dcomp::*;
use crate::dock::widget_drag_ghost::{WidgetGhostContent, WidgetGhostFrame};
use opentaskbar_platform::icon_cache::RawIcon;

/// A 32-bit top-down DIB with its memory DC, kept for the layered popup. The
/// Direct2D target writes into it directly; `UpdateLayeredWindow` presents it.
pub(crate) struct ChipDragBitmap {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    width: u32,
    height: u32,
}

impl ChipDragBitmap {
    fn new(width: u32, height: u32) -> Option<Self> {
        let width = width.max(1);
        let height = height.max(1);
        if width > i32::MAX as u32 || height > i32::MAX as u32 {
            return None;
        }
        // SAFETY: the DC is created, used and released on the UI thread below.
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                },
                ..std::mem::zeroed()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(
                dc,
                &bmi,
                DIB_RGB_COLORS,
                &raw mut bits,
                std::ptr::null_mut(),
                0,
            );
            if bitmap.is_null() {
                DeleteDC(dc);
                return None;
            }
            if bits.is_null() {
                DeleteObject(bitmap);
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            if old.is_null() || old as isize == -1 {
                DeleteObject(bitmap);
                DeleteDC(dc);
                return None;
            }
            Some(Self {
                dc,
                bitmap,
                old,
                width,
                height,
            })
        }
    }

    pub(crate) fn hdc(&self) -> HDC {
        self.dc
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

impl Drop for ChipDragBitmap {
    fn drop(&mut self) {
        // SAFETY: both GDI objects were created by `new` and belong to this thread.
        unsafe {
            if !self.old.is_null() {
                SelectObject(self.dc, self.old);
            }
            DeleteDC(self.dc);
            DeleteObject(self.bitmap);
        }
    }
}

impl DcompEngine {
    /// Reuse the chip popup's DC and the cached icon. Only a change of
    /// monitor scale needs a fresh bitmap during a drag.
    pub(crate) fn render_app_drag_bitmap(
        &self,
        raw: &RawIcon,
        size: u32,
    ) -> Result<ChipDragBitmap> {
        use windows::Win32::Graphics::Direct2D::D2D1_BITMAP_PROPERTIES;
        let pitch = bgra_upload_pitch(raw.width, raw.height, raw.pixels.len())
            .ok_or(windows::Win32::Foundation::E_INVALIDARG)?;
        let bitmap =
            ChipDragBitmap::new(size, size).ok_or(windows::Win32::Foundation::E_OUTOFMEMORY)?;
        let target = self.dib_render_target(bitmap.hdc(), size, size)?;
        let mut pixels = raw.pixels.to_vec();
        opentaskbar_platform::icon_cache::straight_to_premultiplied(&mut pixels);
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let scale = size as f32 / raw.width.max(raw.height) as f32;
        let x = (size as f32 - raw.width as f32 * scale) * 0.5;
        let y = (size as f32 - raw.height as f32 * scale) * 0.5;
        let bounds = D2D_RECT_F {
            left: x,
            top: y,
            right: size as f32 - x,
            bottom: size as f32 - y,
        };
        // SAFETY: validated pitch and extent, live pixel slice and bound DC.
        unsafe {
            let icon = target.CreateBitmap(
                D2D_SIZE_U {
                    width: raw.width,
                    height: raw.height,
                },
                Some(pixels.as_ptr().cast()),
                pitch,
                &props,
            )?;
            target.BeginDraw();
            target.Clear(None);
            target.DrawBitmap(
                &icon,
                Some(&bounds),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
            target.EndDraw(None, None)?;
        }
        Ok(bitmap)
    }

    /// Paints `frame` into a fresh DIB at `surface_dpi` using the same chip
    /// renderers as the live Dock and Dynamic Island. The horizontal Dock fit
    /// scale is applied exactly like [`ChipPaint::repaint`].
    pub(crate) fn render_widget_drag_bitmap(
        &self,
        frame: &WidgetGhostFrame,
        surface_dpi: f32,
    ) -> Result<ChipDragBitmap> {
        let surface_dpi = surface_dpi.max(0.5);
        // Fit is only ever below 1 on a thin horizontal Dock; a bad value must
        // not produce a zero-size surface.
        let fit = if frame.fit.is_finite() {
            frame.fit.clamp(0.2, 4.0)
        } else {
            1.0
        };
        let (width_dips, height_dips) = frame.size_dips;
        let paint_width = width_dips / fit;
        let paint_height = height_dips / fit;
        let paint_dpi = surface_dpi * fit;
        let width_px = (paint_width * paint_dpi).ceil().max(1.0) as u32;
        let height_px = (paint_height * paint_dpi).ceil().max(1.0) as u32;
        let bitmap = ChipDragBitmap::new(width_px, height_px)
            .ok_or(windows::Win32::Foundation::E_OUTOFMEMORY)?;
        let target = self.dib_render_target(bitmap.hdc(), width_px, height_px)?;
        let target = &target;
        let paint_target = |_engine: &DcompEngine,
                            _width: u32,
                            _height: u32,
                            paint: &mut dyn FnMut(&ID2D1RenderTarget) -> Result<()>|
         -> Result<()> {
            // SAFETY: the target is bound to the live DIB and used only here.
            unsafe { target.BeginDraw() };
            let painted = paint(target);
            // EndDraw always runs so a failed paint cannot leave the target locked.
            let ended = unsafe { target.EndDraw(None, None) };
            painted?;
            ended
        };
        match &frame.content {
            WidgetGhostContent::Chip {
                spec,
                vertical: true,
            } => {
                self.paint_vertical_widget_chip_surface(
                    &frame.widget_id,
                    spec,
                    &frame.settings,
                    paint_width,
                    paint_height,
                    paint_dpi,
                    frame.is_dark,
                    WidgetInteraction::Idle,
                    frame.border_rgb,
                    frame.border_width_dips,
                    frame.chrome,
                    paint_target,
                )?;
            }
            WidgetGhostContent::Chip {
                spec,
                vertical: false,
            } => {
                self.paint_widget_chip_surface(
                    spec,
                    paint_width,
                    paint_height,
                    paint_dpi,
                    frame.is_dark,
                    WidgetInteraction::Idle,
                    frame.border_rgb,
                    frame.border_width_dips,
                    frame.chrome,
                    &ChipPaintData::Live,
                    paint_target,
                )?;
            }
            WidgetGhostContent::SystemPill(pill) => {
                self.paint_system_pill_surface(
                    pill,
                    paint_width,
                    paint_height,
                    paint_dpi,
                    frame.is_dark,
                    paint_target,
                )?;
            }
        }
        Ok(bitmap)
    }

    fn dib_render_target(&self, hdc: HDC, width: u32, height: u32) -> Result<ID2D1DCRenderTarget> {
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
        // SAFETY: the factory belongs to this engine and the DIB outlives the target.
        let target = unsafe { self.d2d_factory.CreateDCRenderTarget(&props)? };
        let bounds = RECT {
            left: 0,
            top: 0,
            right: width.min(i32::MAX as u32) as i32,
            bottom: height.min(i32::MAX as u32) as i32,
        };
        unsafe {
            target.BindDC(D2dHdc(hdc as _), &bounds)?;
            target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }
        Ok(target)
    }
}
