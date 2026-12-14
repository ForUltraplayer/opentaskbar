//! Compositor side of the island card motion: root pose, height clip and the
//! hover plate. Every call only binds DirectComposition property curves or sets
//! static properties; none draws a surface. The single plate surface is a few
//! pixels of solid color, drawn once per card.

// DirectComposition is FFI: every unsafe block calls a live UI-thread COM object
// owned by this engine.
#![allow(clippy::undocumented_unsafe_blocks)]

use windows::Win32::Graphics::DirectComposition::IDCompositionAnimation;

use crate::dock::dcomp::*;
use crate::dock::dynamic_island::motion::{CardPose, Curve, PlateCurves, PlateRect, PoseCurves};

/// Edge length of the plate's solid surface; scaled far past any button.
const PLATE_SURFACE_PX: u32 = 4;
const PLATE_SCALE: f32 = 1024.0;
/// Neutral wash of a hovered and a pressed control (blueprint state layer).
pub(crate) const PLATE_HOVER_ALPHA: f32 = 0.05;
pub(crate) const PLATE_PRESS_ALPHA: f32 = 0.05;

/// How the card root moves: `axis` is the pixel offset of one DIP of slide, `anchor`
/// the dock-facing edge midpoint the scale grows from, `scale` off with the glass host.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PoseFrame {
    pub axis: (f32, f32),
    pub anchor: (f32, f32),
    pub scale: bool,
}

impl DcompEngine {
    /// One compositor curve for `a + b·curve`; `None` when a call fails.
    pub(crate) fn curve_animation(
        &self,
        curve: &Curve,
        a: f32,
        b: f32,
    ) -> Option<IDCompositionAnimation> {
        let curve = curve.affine(a, b);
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

    /// Plays an open or close pose on the compositor. `false` leaves the root to the
    /// stepped fallback.
    pub(crate) fn animate_card_pose(&self, curves: &PoseCurves, frame: PoseFrame) -> bool {
        let (ax, ay) = frame.axis;
        let (cx, cy) = frame.anchor;
        let Ok(root3) = self.root.cast::<IDCompositionVisual3>() else {
            return false;
        };
        let alpha = self.curve_animation(&curves.alpha, 0.0, 1.0);
        let offset = if ax != 0.0 {
            self.curve_animation(&curves.slide, 0.0, ax)
        } else {
            self.curve_animation(&curves.slide, 0.0, ay)
        };
        let (Some(alpha), Some(offset)) = (alpha, offset) else {
            return false;
        };
        self.root_alpha.set(None);
        self.root_x.set(None);
        self.root_y.set(None);
        self.dirty.set(true);
        unsafe {
            let placed = root3.SetOpacity(&alpha).is_ok()
                && if ax != 0.0 {
                    self.root.SetOffsetX(&offset).is_ok() && self.root.SetOffsetY2(0.0).is_ok()
                } else {
                    self.root.SetOffsetY(&offset).is_ok() && self.root.SetOffsetX2(0.0).is_ok()
                };
            if !placed {
                return false;
            }
            if frame.scale && !self.animate_root_scale(&curves.scale, cx, cy) {
                let _ = self.root.SetTransform2(&identity());
            }
        }
        true
    }

    /// `[s, 0, 0, s, cx·(1−s), cy·(1−s)]`: every element is linear in `s`, so the
    /// same cubic segments describe it exactly.
    fn animate_root_scale(&self, scale: &Curve, cx: f32, cy: f32) -> bool {
        unsafe {
            let Ok(transform) = self.dcomp_device.CreateMatrixTransform() else {
                return false;
            };
            let (Some(s), Some(tx), Some(ty)) = (
                self.curve_animation(scale, 0.0, 1.0),
                self.curve_animation(scale, cx, -cx),
                self.curve_animation(scale, cy, -cy),
            ) else {
                return false;
            };
            transform.SetMatrix(&identity()).is_ok()
                && transform.SetMatrixElement(0, 0, &s).is_ok()
                && transform.SetMatrixElement(1, 1, &s).is_ok()
                && transform.SetMatrixElement(2, 0, &tx).is_ok()
                && transform.SetMatrixElement(2, 1, &ty).is_ok()
                && self.root.SetTransform(&transform).is_ok()
        }
    }

    /// Static root pose (stepped frames and the settled state).
    pub(crate) fn set_card_pose(&self, pose: CardPose, frame: PoseFrame) {
        let (ax, ay) = frame.axis;
        self.set_root_offset_x(ax * pose.slide);
        self.set_root_offset_y(ay * pose.slide);
        self.animate_root_opacity(pose.alpha, pose.alpha, 0.0);
        let s = if frame.scale && pose.scale.is_finite() {
            pose.scale
        } else {
            1.0
        };
        let (cx, cy) = frame.anchor;
        let matrix = Matrix3x2 {
            M11: s,
            M12: 0.0,
            M21: 0.0,
            M22: s,
            M31: cx * (1.0 - s),
            M32: cy * (1.0 - s),
        };
        unsafe {
            if self.root.SetTransform2(&raw const matrix).is_ok() {
                self.dirty.set(true);
            }
        }
    }

    /// Reveals a taller card: the rounded clip bottom follows `bottom` and the root
    /// follows `offset_y` (pixels), so no frame repaints the grown surfaces.
    pub(crate) fn animate_root_height(
        &self,
        bottom: &Curve,
        offset_y: &Curve,
        width_px: f32,
        radius_px: f32,
    ) -> bool {
        let (Some(bottom), Some(offset)) = (
            self.curve_animation(bottom, 0.0, 1.0),
            self.curve_animation(offset_y, 0.0, 1.0),
        ) else {
            return false;
        };
        unsafe {
            let Ok(clip) = self.dcomp_device.CreateRectangleClip() else {
                return false;
            };
            let r = radius_px.max(0.0);
            let shaped = clip.SetLeft2(0.0).is_ok()
                && clip.SetTop2(0.0).is_ok()
                && clip.SetRight2(width_px.max(0.0)).is_ok()
                && clip.SetBottom(&bottom).is_ok()
                && clip.SetTopLeftRadiusX2(r).is_ok()
                && clip.SetTopLeftRadiusY2(r).is_ok()
                && clip.SetTopRightRadiusX2(r).is_ok()
                && clip.SetTopRightRadiusY2(r).is_ok()
                && clip.SetBottomLeftRadiusX2(r).is_ok()
                && clip.SetBottomLeftRadiusY2(r).is_ok()
                && clip.SetBottomRightRadiusX2(r).is_ok()
                && clip.SetBottomRightRadiusY2(r).is_ok();
            if !shaped || self.root.SetClip(&clip).is_err() {
                return false;
            }
            if self.root.SetOffsetY(&offset).is_err() {
                let _ = self.root.SetClip(None);
                return false;
            }
            self.root_y.set(None);
            self.dirty.set(true);
            true
        }
    }

    /// Static height-morph frame; `None` drops the clip once the morph settled.
    pub(crate) fn set_root_height_clip(
        &self,
        frame: Option<(f32, f32)>,
        width_px: f32,
        radius_px: f32,
    ) {
        unsafe {
            match frame {
                None => {
                    if self.root.SetClip(None).is_ok() {
                        self.dirty.set(true);
                    }
                    self.set_root_offset_y(0.0);
                }
                Some((bottom, offset_y)) => {
                    let r = radius_px.max(0.0);
                    if let Ok(clip) = self.dcomp_device.CreateRectangleClip()
                        && clip.SetRight2(width_px.max(0.0)).is_ok()
                        && clip.SetBottom2(bottom.max(0.0)).is_ok()
                        && clip.SetTopLeftRadiusX2(r).is_ok()
                        && clip.SetTopLeftRadiusY2(r).is_ok()
                        && clip.SetTopRightRadiusX2(r).is_ok()
                        && clip.SetTopRightRadiusY2(r).is_ok()
                        && clip.SetBottomLeftRadiusX2(r).is_ok()
                        && clip.SetBottomLeftRadiusY2(r).is_ok()
                        && clip.SetBottomRightRadiusX2(r).is_ok()
                        && clip.SetBottomRightRadiusY2(r).is_ok()
                        && self.root.SetClip(&clip).is_ok()
                    {
                        self.dirty.set(true);
                    }
                    self.set_root_offset_y(offset_y);
                }
            }
        }
    }

    /// The hover/press plate over the card content.
    pub(crate) fn create_plate(&self, is_dark: bool) -> Result<PlateVisuals> {
        let tone = if is_dark { 1.0 } else { 0.0 };
        let surface = self.draw_surface(PLATE_SURFACE_PX, PLATE_SURFACE_PX, |dc, _, _| {
            unsafe {
                dc.Clear(Some(&D2D1_COLOR_F {
                    r: tone,
                    g: tone,
                    b: tone,
                    a: 1.0,
                }));
            }
            Ok(())
        })?;
        let node = self.create_node()?;
        let hover = self.create_node()?;
        let press = self.create_node()?;
        let clip = unsafe { self.dcomp_device.CreateRectangleClip()? };
        node.set_clip(&clip);
        for (fill, alpha) in [(&hover, PLATE_HOVER_ALPHA), (&press, 0.0)] {
            fill.set_content(Some(&surface));
            fill.set_transform(PLATE_SCALE, PLATE_SCALE, 0.0, 0.0);
            fill.set_opacity(alpha);
            node.add_child(fill);
        }
        node.set_opacity(0.0);
        Ok(PlateVisuals {
            node,
            clip,
            _hover: hover,
            press,
            _surface: surface,
        })
    }
}

fn identity() -> Matrix3x2 {
    Matrix3x2 {
        M11: 1.0,
        M12: 0.0,
        M21: 0.0,
        M22: 1.0,
        M31: 0.0,
        M32: 0.0,
    }
}

/// Plate visuals: a clipped, translated parent over two solid fills.
pub(crate) struct PlateVisuals {
    pub node: VisualNode,
    clip: IDCompositionRectangleClip,
    _hover: VisualNode,
    press: VisualNode,
    _surface: IDCompositionSurface,
}

/// Corner radius of the plate for a control `h` DIPs tall.
#[must_use]
pub(crate) fn plate_radius(h: f32) -> f32 {
    if h <= 32.0 {
        8.0
    } else if h <= 44.0 {
        10.0
    } else {
        12.0
    }
}

impl PlateVisuals {
    fn set_radius(&self, r: f32) {
        let r = r.max(0.0);
        unsafe {
            let _ = self.clip.SetTopLeftRadiusX2(r);
            let _ = self.clip.SetTopLeftRadiusY2(r);
            let _ = self.clip.SetTopRightRadiusX2(r);
            let _ = self.clip.SetTopRightRadiusY2(r);
            let _ = self.clip.SetBottomLeftRadiusX2(r);
            let _ = self.clip.SetBottomLeftRadiusY2(r);
            let _ = self.clip.SetBottomRightRadiusX2(r);
            let _ = self.clip.SetBottomRightRadiusY2(r);
        }
    }

    /// Static plate frame; `rect` in DIPs.
    pub(crate) fn set_static(&self, dpi: f32, rect: PlateRect, alpha: f32, press: f32) {
        let (x, y, w, h) = rect;
        if ![x, y, w, h, alpha, press].iter().all(|v| v.is_finite()) {
            return;
        }
        self.node
            .set_transform(1.0, 1.0, (x * dpi).round(), (y * dpi).round());
        unsafe {
            let _ = self.clip.SetLeft2(0.0);
            let _ = self.clip.SetTop2(0.0);
            let _ = self.clip.SetRight2((w * dpi).max(0.0));
            let _ = self.clip.SetBottom2((h * dpi).max(0.0));
        }
        self.set_radius(plate_radius(h) * dpi);
        self.node.set_opacity(alpha);
        self.press
            .set_opacity(PLATE_PRESS_ALPHA * press.clamp(0.0, 1.0));
        self.node.dirty.set(true);
    }

    /// Binds the plate curves; `false` leaves the plate to the stepped fallback.
    pub(crate) fn animate(&self, engine: &DcompEngine, dpi: f32, curves: &PlateCurves) -> bool {
        let [x, y, w, h] = &curves.rect;
        let (Some(ax), Some(ay), Some(aw), Some(ah), Some(alpha), Some(press)) = (
            engine.curve_animation(x, 0.0, dpi),
            engine.curve_animation(y, 0.0, dpi),
            engine.curve_animation(w, 0.0, dpi),
            engine.curve_animation(h, 0.0, dpi),
            engine.curve_animation(&curves.alpha, 0.0, 1.0),
            engine.curve_animation(&curves.press, 0.0, PLATE_PRESS_ALPHA),
        ) else {
            return false;
        };
        let (Some(node3), Some(press3)) = (&self.node.opacity, &self.press.opacity) else {
            return false;
        };
        self.set_radius(plate_radius(h.value) * dpi);
        // The bound curves own these properties until the next static set.
        self.node.state.matrix.set(None);
        self.node.state.alpha.set(None);
        self.press.state.alpha.set(None);
        self.node.dirty.set(true);
        unsafe {
            self.node.transform.SetMatrix(&identity()).is_ok()
                && self.node.transform.SetMatrixElement(2, 0, &ax).is_ok()
                && self.node.transform.SetMatrixElement(2, 1, &ay).is_ok()
                && self.clip.SetLeft2(0.0).is_ok()
                && self.clip.SetTop2(0.0).is_ok()
                && self.clip.SetRight(&aw).is_ok()
                && self.clip.SetBottom(&ah).is_ok()
                && node3.SetOpacity(&alpha).is_ok()
                && press3.SetOpacity(&press).is_ok()
        }
    }
}
