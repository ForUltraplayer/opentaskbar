//! Native DirectComposition + Direct2D + DirectWrite visual engine for the floating dock.
//!
//! All icons, pill caps, shell glyphs, indicator dots, and tooltips are drawn ONCE onto static
//! `IDCompositionSurface` textures. During 60-180 FPS fisheye, bounce, and drag animations, only
//! 2D affine transforms (`IDCompositionMatrixTransform`) are updated and committed to DWM
//! (`IDCompositionDevice::Commit`) with zero D3D11 draw calls and ~0-1% GPU usage.

#![allow(unused_imports)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use opentaskbar_core::dynamic_island::geometry as island_geo;
use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::SurfaceBackground;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES1,
    D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_CAP_STYLE_ROUND,
    D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED, D2D1_COLOR_SPACE_SRGB, D2D1_COMBINE_MODE_EXCLUDE,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LINE_JOIN_ROUND, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES1,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, ID2D1Bitmap, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
    ID2D1GradientStopCollection1, ID2D1LinearGradientBrush, ID2D1PathGeometry,
    ID2D1RadialGradientBrush, ID2D1RenderTarget, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::Direct3D11::ID3D11Device;
use windows::Win32::Graphics::DirectComposition::{
    DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR, DCOMPOSITION_BORDER_MODE_SOFT,
    DCompositionCreateDevice2, IDCompositionDevice, IDCompositionMatrixTransform,
    IDCompositionRectangleClip, IDCompositionSurface, IDCompositionTarget, IDCompositionVisual,
    IDCompositionVisual3,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_METRICS, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory,
    IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use windows::core::{HSTRING, Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

use crate::design::{
    self, Rgb,
    icons::{self, AppIcon},
};
use crate::platform::icon_cache::RawIcon;

thread_local! {static CLIPS:RefCell<HashMap<usize,ClipState>>=RefCell::new(HashMap::new());}

/// Upper bound for the per-thread `CLIPS` property cache. Entries are keyed by
/// a clip's COM address and cannot observe that clip's lifetime (the clip owns
/// no Rust state to attach a guard to), so the cache is bounded instead:
/// `create_rect_clip` clears it when full. Losing an entry only costs one
/// redundant property submission on the clip's next update.
const CLIP_CACHE_MAX: usize = 256;

/// Validated BGRA32 upload pitch: rejects `width * 4` overflow and buffer
/// sizes that do not match the declared dimensions before calling D2D.
/// Physical pixel size of a DIP length on a `dpi` surface: rounds up and never
/// returns zero, so an empty surface is still a valid one-pixel target.
pub(crate) fn surface_px(dips: f32, dpi: f32) -> u32 {
    (dips * dpi).ceil().max(1.0) as u32
}
pub(crate) fn bgra_upload_pitch(width: u32, height: u32, buffer_len: usize) -> Option<u32> {
    let pitch = width.checked_mul(4)?;
    let needed = (pitch as usize).checked_mul(height as usize)?;
    (needed != 0 && needed <= buffer_len).then_some(pitch)
}

/// RAII D2D layer: guarantees `PopLayer` and COM mask/brush release even when
/// an intermediate draw returns early with `?`.
pub(crate) struct DrawingLayer<'a> {
    dc: &'a ID2D1RenderTarget,
    params: windows::Win32::Graphics::Direct2D::D2D1_LAYER_PARAMETERS,
}

impl<'a> DrawingLayer<'a> {
    /// `dc` must be in an active draw that outlives the layer. A layer
    /// description from the device-context API is lowered onto the base render
    /// target so the same widget paint can also run on a DIB-backed target.
    pub(crate) unsafe fn push(
        dc: &'a ID2D1RenderTarget,
        params: windows::Win32::Graphics::Direct2D::D2D1_LAYER_PARAMETERS1,
    ) -> Self {
        let params = windows::Win32::Graphics::Direct2D::D2D1_LAYER_PARAMETERS {
            contentBounds: params.contentBounds,
            geometricMask: params.geometricMask,
            maskAntialiasMode: params.maskAntialiasMode,
            maskTransform: params.maskTransform,
            opacity: params.opacity,
            opacityBrush: params.opacityBrush,
            layerOptions: match params.layerOptions {
                windows::Win32::Graphics::Direct2D::D2D1_LAYER_OPTIONS1_INITIALIZE_FROM_BACKGROUND => {
                    windows::Win32::Graphics::Direct2D::D2D1_LAYER_OPTIONS_INITIALIZE_FOR_CLEARTYPE
                }
                // `IGNORE_ALPHA` has no base-interface equivalent; no current
                // call site uses it, and NONE is the least surprising fallback.
                _ => windows::Win32::Graphics::Direct2D::D2D1_LAYER_OPTIONS_NONE,
            },
        };
        unsafe { dc.PushLayer(&raw const params, None) };
        Self { dc, params }
    }
}

impl Drop for DrawingLayer<'_> {
    fn drop(&mut self) {
        unsafe {
            self.dc.PopLayer();
            std::mem::ManuallyDrop::drop(&mut self.params.geometricMask);
            std::mem::ManuallyDrop::drop(&mut self.params.opacityBrush);
        }
    }
}

use crate::design::d2d::d2d_rect as rect;

mod card_paint;
mod chips;
pub(crate) mod counters;
mod glass;
mod ink;
mod live_card;
mod model;
pub(crate) mod recovery;
mod surfaces;
mod system_paint;
mod text;

pub use self::chips::*;
pub use self::glass::*;
pub use self::model::*;
pub use self::surfaces::*;
pub(crate) use self::system_paint::*;
pub use self::text::*;

#[cfg(test)]
mod tests;
