//! Refracting rim of the clear dock looks.
//!
//! The compositor has no displacement-map effect, so the curved rim is
//! approximated by a few nested bands. Each band shows the live backdrop through
//! an affine scale that moves it towards the middle by that band's shift. The
//! long sides and the two rounded ends scale around their own centres, which keeps
//! the shift perpendicular to the rim. The bands are hollow: without blur the
//! middle has no layer at all and the desktop stays untouched.
//!
//! Everything here is static composition state. Only a changed size, scale or
//! look touches it; the compositor redraws it when the desktop behind changes.

use windows::Graphics::{IGeometrySource2D, IGeometrySource2D_Impl};
use windows::UI::Composition::{CompositionPath, CompositionPathGeometry};
use windows::Win32::Graphics::Direct2D::Common::D2D1_FILL_MODE_ALTERNATE;
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D12DAffineTransform, ID2D1Factory, ID2D1Geometry,
};
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    IGeometrySource2DInterop, IGeometrySource2DInterop_Impl,
};
use windows::core::Ref;
use windows_numerics::Matrix3x2;

use super::super::optics::{ClearOptics, LensRing, lens_rings};
use super::*;

/// Far enough to be cut by the visual bounds, so clips ignore the bar length.
const BEYOND: f32 = 16_384.0;
/// The compositor cannot transform a backdrop brush directly; an imperceptible
/// blur gives the transform an intermediate image to sample.
const CLEAR_SIGMA: f32 = 0.1;
const LENS_MATRIX: &str = "Lens.TransformMatrix";

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct AffineEffect {
    source: IGraphicsEffectSource,
}

impl IGraphicsEffectSource_Impl for AffineEffect_Impl {}

impl IGraphicsEffect_Impl for AffineEffect_Impl {
    fn Name(&self) -> WinResult<HSTRING> {
        Ok(HSTRING::from("Lens"))
    }
    fn SetName(&self, _name: &HSTRING) -> WinResult<()> {
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for AffineEffect_Impl {
    fn GetEffectId(&self) -> WinResult<GUID> {
        Ok(CLSID_D2D12DAffineTransform)
    }
    fn GetNamedPropertyMapping(
        &self,
        name: &PCWSTR,
        index: *mut u32,
        mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> WinResult<()> {
        // SAFETY: the compositor passes a valid name and writable out pointers.
        unsafe {
            if !name
                .to_string()
                .unwrap_or_default()
                .eq_ignore_ascii_case("TransformMatrix")
            {
                return Err(windows::Win32::Foundation::E_INVALIDARG.into());
            }
            *index = 2;
            *mapping = GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT;
        }
        Ok(())
    }
    fn GetPropertyCount(&self) -> WinResult<u32> {
        Ok(4)
    }
    fn GetProperty(&self, index: u32) -> WinResult<IPropertyValue> {
        match index {
            // Linear interpolation, hard border, identity matrix, no sharpening.
            0 | 1 => PropertyValue::CreateUInt32(1)?.cast(),
            2 => PropertyValue::CreateSingleArray(&[1.0, 0.0, 0.0, 1.0, 0.0, 0.0])?.cast(),
            3 => PropertyValue::CreateSingle(0.0)?.cast(),
            _ => Err(windows::Win32::Foundation::E_INVALIDARG.into()),
        }
    }
    fn GetSource(&self, index: u32) -> WinResult<IGraphicsEffectSource> {
        if index == 0 {
            Ok(self.source.clone())
        } else {
            Err(windows::Win32::Foundation::E_INVALIDARG.into())
        }
    }
    fn GetSourceCount(&self) -> WinResult<u32> {
        Ok(1)
    }
}

fn blurred_backdrop(sigma: f32) -> WinResult<IGraphicsEffect> {
    Ok(GaussianBlurEffect {
        name: RefCell::new(HSTRING::from("Blur")),
        blur_sigma: sigma,
        source: CompositionEffectSourceParameter::Create(&HSTRING::from("Backdrop"))?.cast()?,
    }
    .into())
}

/// Plain blurred backdrop for the flat middle of a frosted look.
pub(super) fn frost_factory(
    compositor: &Compositor,
    sigma: f32,
) -> WinResult<CompositionEffectFactory> {
    compositor.CreateEffectFactory(&blurred_backdrop(sigma)?)
}

/// Shared by every band; the matrix is a brush property, so a size change never
/// compiles another effect.
pub(super) fn lens_factory(
    compositor: &Compositor,
    sigma: f32,
) -> WinResult<CompositionEffectFactory> {
    let effect: IGraphicsEffect = AffineEffect {
        source: blurred_backdrop(sigma.max(CLEAR_SIGMA))?.cast()?,
    }
    .into();
    let animatable: windows_collections::IIterable<HSTRING> =
        vec![HSTRING::from(LENS_MATRIX)].into();
    compositor.CreateEffectFactoryWithProperties(&effect, &animatable)
}

#[implement(IGeometrySource2D, IGeometrySource2DInterop)]
struct ClipShape(ID2D1Geometry);

impl IGeometrySource2D_Impl for ClipShape_Impl {}

impl IGeometrySource2DInterop_Impl for ClipShape_Impl {
    fn GetGeometry(&self) -> WinResult<ID2D1Geometry> {
        Ok(self.0.clone())
    }
    fn TryGetGeometryUsingFactory(&self, _factory: Ref<ID2D1Factory>) -> WinResult<ID2D1Geometry> {
        Err(windows::Win32::Foundation::E_NOTIMPL.into())
    }
}

/// Rounded rectangle in `left, top, right, bottom` form.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape(f32, f32, f32, f32, f32);

impl Shape {
    fn transposed(self, transpose: bool) -> Self {
        if transpose {
            Self(self.1, self.0, self.3, self.2, self.4)
        } else {
            self
        }
    }
}

/// A geometric clip together with the path it owns.
struct PathClip {
    clip: CompositionGeometricClip,
    geometry: CompositionPathGeometry,
}

impl PathClip {
    /// Even-odd fill: a shape inside another one cuts a hole.
    fn new(compositor: &Compositor, shapes: &[Shape]) -> WinResult<Self> {
        let (factory, _) = shared_d2d_resources()?;
        let shapes = shapes
            .iter()
            .map(|shape| {
                let rounded = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: shape.0,
                        top: shape.1,
                        right: shape.2,
                        bottom: shape.3,
                    },
                    radiusX: shape.4,
                    radiusY: shape.4,
                };
                // SAFETY: the descriptor lives for the duration of the call.
                unsafe { factory.CreateRoundedRectangleGeometry(&rounded)? }
                    .cast::<ID2D1Geometry>()
                    .map(Some)
            })
            .collect::<WinResult<Vec<_>>>()?;
        // SAFETY: every geometry comes from the same factory.
        let group = unsafe { factory.CreateGeometryGroup(D2D1_FILL_MODE_ALTERNATE, &shapes)? };
        let source: IGeometrySource2D = ClipShape(group.cast()?).into();
        let geometry = compositor.CreatePathGeometryWithPath(&CompositionPath::Create(&source)?)?;
        let geometry_guard = guard_close!(geometry);
        let clip = compositor.CreateGeometricClipWithGeometry(&geometry)?;
        geometry_guard.disarm();
        Ok(Self { clip, geometry })
    }
}

impl Drop for PathClip {
    fn drop(&mut self) {
        let _ = self.clip.SetGeometry(None);
        let _ = self.clip.Close();
        let _ = self.geometry.Close();
    }
}

struct Band {
    sprite: SpriteVisual,
    brush: CompositionEffectBrush,
    _clip: PathClip,
}

impl Drop for Band {
    fn drop(&mut self) {
        if let Ok(parent) = self.sprite.Parent()
            && let Ok(children) = parent.Children()
        {
            let _ = children.Remove(&self.sprite);
        }
        let _ = self.sprite.SetClip(None);
        let _ = self.sprite.SetBrush(None);
        let _ = self.sprite.Close();
        let _ = self.brush.Close();
    }
}

/// What the bands were built for. The bar length is deliberately absent.
#[derive(Clone, Copy, PartialEq)]
struct BandKey {
    thickness: f32,
    radius: f32,
    dpi: f32,
    optics: ClearOptics,
    vertical: bool,
}

/// Position of one glass segment for the layer, on whole device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Placement {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
    pub(super) r: f32,
}

impl Placement {
    pub(super) fn new(rect: GlassRect) -> Option<Self> {
        let values = [rect.x_px, rect.y_px, rect.w_px, rect.h_px, rect.radius_px];
        if !values.iter().all(|value| value.is_finite()) || rect.w_px < 2.0 || rect.h_px < 2.0 {
            return None;
        }
        let (w, h) = (rect.w_px.round(), rect.h_px.round());
        Some(Self {
            x: rect.x_px.round(),
            y: rect.y_px.round(),
            w,
            h,
            r: super::super::glass_radius_px(rect.radius_px, w, h),
        })
    }

    fn is_vertical(&self) -> bool {
        self.h > self.w
    }
}

/// The three parts of a bar along its long axis.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Start,
    Middle,
    End,
}

const PARTS: [Part; 3] = [Part::Start, Part::Middle, Part::End];

/// Clip shapes and sampling matrix of `ring` in one part, in part coordinates.
fn band_geometry(ring: LensRing, part: Part, key: &BandKey) -> (Vec<Shape>, Matrix3x2) {
    let (t, r) = (key.thickness, key.radius);
    let cap = r.floor();
    // One pixel of overlap below the next band hides the anti-aliased seam.
    let inner = ring.end + 1.0;
    let ring_at = |inset: f32| {
        let corner = (r - inset).max(0.0);
        match part {
            Part::Start => Shape(inset, inset, BEYOND, t - inset, corner),
            Part::Middle => Shape(-BEYOND, inset, BEYOND, t - inset, 0.0),
            Part::End => Shape(-BEYOND, inset, cap - inset, t - inset, corner),
        }
    };
    let mut shapes = vec![ring_at(ring.inset)];
    if inner < t * 0.5 {
        shapes.push(ring_at(inner));
    }
    // Output scale is the inverse of the sampling scale, around the part's centre.
    let across = 1.0 / ring.sample_scale(t * 0.5);
    let (along, centre) = match part {
        Part::Start => (1.0 / ring.sample_scale(r), r),
        Part::Middle => (1.0, 0.0),
        Part::End => (1.0 / ring.sample_scale(r), cap - r),
    };
    let (along_offset, across_offset) = (centre * (1.0 - along), t * 0.5 * (1.0 - across));
    let matrix = if key.vertical {
        Matrix3x2 {
            M11: across,
            M12: 0.0,
            M21: 0.0,
            M22: along,
            M31: across_offset,
            M32: along_offset,
        }
    } else {
        Matrix3x2 {
            M11: along,
            M12: 0.0,
            M21: 0.0,
            M22: across,
            M31: along_offset,
            M32: across_offset,
        }
    };
    (
        shapes
            .into_iter()
            .map(|shape| shape.transposed(key.vertical))
            .collect(),
        matrix,
    )
}

/// Refracting rim and outer-only shadow of one glass segment.
pub(super) struct RefractionLayer {
    bands: Vec<Band>,
    band_key: Option<BandKey>,
    placed: Option<Placement>,
    shadow_clip: Option<PathClip>,
    shadow_key: Option<(Placement, Option<Placement>)>,
    shadows: [SpriteVisual; 2],
    shadow_box: ContainerVisual,
    parts: [ContainerVisual; 3],
    root: ContainerVisual,
}

impl Drop for RefractionLayer {
    fn drop(&mut self) {
        if let Ok(parent) = self.root.Parent()
            && let Ok(children) = parent.Children()
        {
            let _ = children.Remove(&self.root);
        }
        self.bands.clear();
        let _ = self.shadow_box.SetClip(None);
        self.shadow_clip = None;
        for visual in &self.shadows {
            let _ = visual.SetShadow(None);
            let _ = visual.Close();
        }
        let _ = self.shadow_box.Close();
        for part in &self.parts {
            let _ = part.Close();
        }
        let _ = self.root.Close();
    }
}

impl RefractionLayer {
    /// Builds the empty layer directly above `below` in its parent.
    pub(super) fn new(
        compositor: &Compositor,
        below: &SpriteVisual,
        shadows: [&DropShadow; 2],
    ) -> WinResult<Self> {
        let layer = Self {
            bands: Vec::new(),
            band_key: None,
            placed: None,
            shadow_clip: None,
            shadow_key: None,
            shadows: [
                compositor.CreateSpriteVisual()?,
                compositor.CreateSpriteVisual()?,
            ],
            shadow_box: compositor.CreateContainerVisual()?,
            parts: [
                compositor.CreateContainerVisual()?,
                compositor.CreateContainerVisual()?,
                compositor.CreateContainerVisual()?,
            ],
            root: compositor.CreateContainerVisual()?,
        };
        let children = layer.root.Children()?;
        // Nothing may darken the glass itself, so no shadow shows before its clip exists.
        layer.shadow_box.SetIsVisible(false)?;
        children.InsertAtTop(&layer.shadow_box)?;
        for (visual, shadow) in layer.shadows.iter().zip(shadows) {
            visual.SetShadow(shadow)?;
            layer.shadow_box.Children()?.InsertAtTop(visual)?;
        }
        for part in &layer.parts {
            children.InsertAtTop(part)?;
        }
        below
            .Parent()?
            .Children()?
            .InsertAbove(&layer.root, below)?;
        Ok(layer)
    }

    /// Forces new bands, e.g. after the shared effect was replaced.
    pub(super) fn invalidate_bands(&mut self) {
        self.band_key = None;
    }

    pub(super) fn sync(
        &mut self,
        compositor: &Compositor,
        lens: Option<(&CompositionEffectFactory, &CompositionBackdropBrush)>,
        optics: ClearOptics,
        (place, neighbour): (Placement, Option<Placement>),
        dpi: f32,
    ) -> WinResult<()> {
        self.sync_shadow(compositor, place, neighbour)?;
        self.sync_parts(place)?;
        let vertical = place.is_vertical();
        let thickness = place.w.min(place.h);
        let key = BandKey {
            thickness,
            radius: place.r,
            dpi,
            optics,
            vertical,
        };
        if self.band_key == Some(key) {
            return Ok(());
        }
        // Without the effect the glass stays clear and keeps its rim light.
        let mut bands = Vec::new();
        if let Some((factory, backdrop)) = lens {
            for ring in lens_rings(optics, place.r, dpi) {
                for (part, parent) in PARTS.into_iter().zip(&self.parts) {
                    let (shapes, matrix) = band_geometry(ring, part, &key);
                    bands.push(Self::band(
                        compositor, factory, backdrop, parent, &shapes, matrix,
                    )?);
                }
            }
        }
        // The new bands are already in place, so replacing the old ones never flashes.
        self.bands = bands;
        self.band_key = Some(key);
        Ok(())
    }

    /// Lays out the two ends and the stretch between them. Unchanged frames do nothing.
    fn sync_parts(&mut self, place: Placement) -> WinResult<()> {
        if self.placed == Some(place) {
            return Ok(());
        }
        self.placed = None;
        let vertical = place.is_vertical();
        let (length, thickness) = (place.w.max(place.h), place.w.min(place.h));
        let cap = place.r.floor();
        for (part, visual) in PARTS.into_iter().zip(&self.parts) {
            let (start, extent) = match part {
                Part::Start => (0.0, cap),
                Part::Middle => (cap, length - 2.0 * cap),
                Part::End => (length - cap, cap),
            };
            let (dx, dy, w, h) = if vertical {
                (0.0, start, thickness, extent)
            } else {
                (start, 0.0, extent, thickness)
            };
            visual.SetOffset(Vector3 {
                X: place.x + dx,
                Y: place.y + dy,
                Z: 0.0,
            })?;
            visual.SetSize(Vector2 { X: w, Y: h })?;
        }
        self.placed = Some(place);
        Ok(())
    }

    fn band(
        compositor: &Compositor,
        factory: &CompositionEffectFactory,
        backdrop: &CompositionBackdropBrush,
        parent: &ContainerVisual,
        shapes: &[Shape],
        matrix: Matrix3x2,
    ) -> WinResult<Band> {
        let clip = PathClip::new(compositor, shapes)?;
        let brush = factory.CreateBrush()?;
        let brush_guard = guard_close!(brush);
        let band = Band {
            sprite: compositor.CreateSpriteVisual()?,
            brush: brush.clone(),
            _clip: clip,
        };
        brush_guard.disarm();
        brush.SetSourceParameter(&HSTRING::from("Backdrop"), backdrop)?;
        brush
            .Properties()?
            .InsertMatrix3x2(&HSTRING::from(LENS_MATRIX), matrix)?;
        band.sprite
            .SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        band.sprite.SetClip(&band._clip.clip)?;
        band.sprite.SetBrush(&brush)?;
        parent.Children()?.InsertAtTop(&band.sprite)?;
        Ok(band)
    }

    /// Keeps the drop shadow outside the glass, and off the other split island.
    fn sync_shadow(
        &mut self,
        compositor: &Compositor,
        place: Placement,
        neighbour: Option<Placement>,
    ) -> WinResult<()> {
        if self.shadow_key == Some((place, neighbour)) {
            return Ok(());
        }
        self.shadow_key = None;
        let mut shapes = vec![Shape(-BEYOND, -BEYOND, BEYOND, BEYOND, 0.0)];
        shapes.extend(
            [Some(place), neighbour]
                .into_iter()
                .flatten()
                .map(|p| Shape(p.x, p.y, p.x + p.w, p.y + p.h, p.r)),
        );
        let clip = PathClip::new(compositor, &shapes)?;
        for visual in &self.shadows {
            visual.SetSize(Vector2 {
                X: place.w,
                Y: place.h,
            })?;
            visual.SetOffset(Vector3 {
                X: place.x,
                Y: place.y,
                Z: 0.0,
            })?;
        }
        self.shadow_box.SetClip(&clip.clip)?;
        self.shadow_box.SetIsVisible(true)?;
        self.shadow_clip = Some(clip);
        self.shadow_key = Some((place, neighbour));
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn band_count(&self) -> usize {
        self.bands.len()
    }
}
