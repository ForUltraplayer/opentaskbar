//! Shared Attached Dynamic Island geometry contract.
//!
//! Defines the single source of truth for the taskbar-attached Dynamic Island
//! silhouette: two concave (inverted-radius) shoulders flush against the
//! attached edge and two convex outer corners on the free side.
//!
//! All four edges (`Top`, `Bottom`, `Left`, `Right`) are derived from one
//! canonical `Top` contour via pure coordinate transforms so Direct2D painting,
//! `SpatialGlassHost` alpha/rim masking, `WM_NCHITTEST`, Settings mini-previews,
//! and Preview Studio always agree pixel for pixel.

/// Default concave shoulder radius when the island is compact (DIPs).
pub const ATTACHED_COMPACT_SHOULDER_RADIUS_DIPS: f32 = 12.0;
/// Default concave shoulder radius when the island is expanded (DIPs).
pub const ATTACHED_EXPANDED_SHOULDER_RADIUS_DIPS: f32 = 16.0;
/// Default convex outer corner radius when the island is compact (DIPs).
pub const ATTACHED_COMPACT_OUTER_RADIUS_DIPS: f32 = 16.0;
/// Default convex outer corner radius when the island is expanded (DIPs).
pub const ATTACHED_EXPANDED_OUTER_RADIUS_DIPS: f32 = 22.0;

/// Screen / taskbar edge to which an Attached Dynamic Island connects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AttachedEdge {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}

impl AttachedEdge {
    /// Returns `true` for vertical taskbar edges (`Left` / `Right`).
    #[must_use]
    pub const fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// Maps a persisted taskbar edge (`DockEdge`) name to an `AttachedEdge`.
    #[must_use]
    pub fn from_dock_edge_name(name: &str) -> Self {
        match name {
            "Bottom" => Self::Bottom,
            "Left" => Self::Left,
            "Right" => Self::Right,
            _ => Self::Top,
        }
    }
}

/// Complete, clamped geometric description of an Attached Dynamic Island surface.
///
/// For `Top` / `Bottom`, `body_width_dips` runs horizontally along the attached
/// edge and `body_height_dips` extends away from it; the total surface width is
/// `body_width_dips + 2.0 * shoulder_radius_dips`.
///
/// For `Left` / `Right`, `body_width_dips` runs vertically along the attached
/// edge and `body_height_dips` extends away from it; the total surface height is
/// `body_width_dips + 2.0 * shoulder_radius_dips`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AttachedIslandShape {
    pub edge: AttachedEdge,
    pub body_width_dips: f32,
    pub body_height_dips: f32,
    pub shoulder_radius_dips: f32,
    pub outer_radius_dips: f32,
}

impl AttachedIslandShape {
    /// Creates a clamped shape that can never invert or self-intersect even at
    /// tiny or mid-animation dimensions.
    #[must_use]
    pub fn new(
        edge: AttachedEdge,
        body_width_dips: f32,
        body_height_dips: f32,
        shoulder_radius_dips: f32,
        outer_radius_dips: f32,
    ) -> Self {
        let sanitize = |v: f32, min: f32| {
            if v.is_finite() { v.max(min) } else { min }
        };
        let bw = sanitize(body_width_dips, 2.0);
        let bh = sanitize(body_height_dips, 2.0);
        // Ensure concave shoulder + convex outer corner always fit inside the
        // depth (`bh`) and that two outer corners never exceed body width (`bw`).
        let sr = sanitize(shoulder_radius_dips, 0.0).min(bh * 0.48);
        let max_outer = (bw * 0.5).min((bh - sr).max(0.0));
        let or = sanitize(outer_radius_dips, 0.0).min(max_outer);
        Self {
            edge,
            body_width_dips: bw,
            body_height_dips: bh,
            shoulder_radius_dips: sr,
            outer_radius_dips: or,
        }
    }

    /// Interpolates radii smoothly between compact (`expand_t = 0.0`) and
    /// expanded (`expand_t = 1.0`) states without jumps.
    #[must_use]
    pub fn interpolated(
        edge: AttachedEdge,
        body_width_dips: f32,
        body_height_dips: f32,
        expand_t: f32,
    ) -> Self {
        let t = if expand_t.is_finite() {
            expand_t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        let sr = lerp(
            ATTACHED_COMPACT_SHOULDER_RADIUS_DIPS,
            ATTACHED_EXPANDED_SHOULDER_RADIUS_DIPS,
        );
        let or = lerp(
            ATTACHED_COMPACT_OUTER_RADIUS_DIPS,
            ATTACHED_EXPANDED_OUTER_RADIUS_DIPS,
        );
        Self::new(edge, body_width_dips, body_height_dips, sr, or)
    }

    /// Scales every DIP dimension into physical pixels (e.g. for `SpatialGlassHost`).
    #[must_use]
    pub fn scaled(self, factor: f32) -> Self {
        let s = if factor.is_finite() {
            factor.max(0.5)
        } else {
            1.0
        };
        Self::new(
            self.edge,
            self.body_width_dips * s,
            self.body_height_dips * s,
            self.shoulder_radius_dips * s,
            self.outer_radius_dips * s,
        )
    }

    /// Total bounding box `(width, height)` including both concave shoulder ears.
    #[must_use]
    pub fn total_size(self) -> (f32, f32) {
        let span = self.body_width_dips + self.shoulder_radius_dips * 2.0;
        if self.edge.is_vertical() {
            (self.body_height_dips, span)
        } else {
            (span, self.body_height_dips)
        }
    }

    /// Maps a point `(cx, cy)` from canonical `Top`-edge coordinates (where
    /// `cx in [0, span]`, `cy in [0, depth]`) into this shape's edge coordinates.
    #[must_use]
    pub fn transform_point(self, cx: f32, cy: f32) -> (f32, f32) {
        let span = self.body_width_dips + self.shoulder_radius_dips * 2.0;
        let depth = self.body_height_dips;
        match self.edge {
            AttachedEdge::Top => (cx, cy),
            AttachedEdge::Bottom => (cx, depth - cy),
            AttachedEdge::Left => (cy, cx),
            AttachedEdge::Right => (depth - cy, span - cx),
        }
    }

    /// Inverse of [`Self::transform_point`], mapping a surface-local point back
    /// into canonical `Top`-edge coordinates.
    #[must_use]
    pub fn to_canonical(self, x: f32, y: f32) -> (f32, f32) {
        let span = self.body_width_dips + self.shoulder_radius_dips * 2.0;
        let depth = self.body_height_dips;
        match self.edge {
            AttachedEdge::Top => (x, y),
            AttachedEdge::Bottom => (x, depth - y),
            AttachedEdge::Left => (y, x),
            AttachedEdge::Right => (span - y, depth - x),
        }
    }

    /// Returns whether a point `(x, y)` in surface-local coordinates lies inside
    /// the visible filled silhouette (concave transparent ear cutouts return `false`).
    #[must_use]
    pub fn contains_point(self, x: f32, y: f32) -> bool {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        let (cx, cy) = self.to_canonical(x, y);
        let sr = self.shoulder_radius_dips;
        let or = self.outer_radius_dips;
        let body_l = sr;
        let body_r = sr + self.body_width_dips;
        let span = body_r + sr;
        let depth = self.body_height_dips;

        if cx < 0.0 || cx > span || cy < 0.0 || cy > depth {
            return false;
        }

        // Concave left shoulder ear: `[0, sr] x [0, sr]` outside circle `(0, sr, sr)`.
        if cx < body_l {
            if cy > sr {
                return false;
            }
            let dx = cx;
            let dy = cy - sr;
            return dx * dx + dy * dy >= sr * sr;
        }

        // Concave right shoulder ear: `[body_r, span] x [0, sr]` outside circle `(span, sr, sr)`.
        if cx > body_r {
            if cy > sr {
                return false;
            }
            let dx = cx - span;
            let dy = cy - sr;
            return dx * dx + dy * dy >= sr * sr;
        }

        // Convex bottom-left outer corner cutout.
        if or > 0.0 && cx < body_l + or && cy > depth - or {
            let dx = cx - (body_l + or);
            let dy = cy - (depth - or);
            return dx * dx + dy * dy <= or * or;
        }

        // Convex bottom-right outer corner cutout.
        if or > 0.0 && cx > body_r - or && cy > depth - or {
            let dx = cx - (body_r - or);
            let dy = cy - (depth - or);
            return dx * dx + dy * dy <= or * or;
        }

        true
    }
}

/// Builds a Direct2D `ID2D1PathGeometry` for the Attached Island silhouette.
///
/// When `closed_fill` is `true`, the attached junction edge is closed for
/// filling; when `false`, the figure stays open so stroking draws only the
/// free contour and leaves zero seam or double border at the taskbar edge.
#[cfg(windows)]
pub fn build_attached_geometry(
    factory: &windows::Win32::Graphics::Direct2D::ID2D1Factory1,
    shape: AttachedIslandShape,
    inset: f32,
    offset: (f32, f32),
    closed_fill: bool,
) -> windows::core::Result<windows::Win32::Graphics::Direct2D::ID2D1PathGeometry> {
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D_SIZE_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
        D2D1_FIGURE_END_OPEN,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_SWEEP_DIRECTION_CLOCKWISE,
        D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
    };
    use windows_numerics::Vector2;

    let sr = shape.shoulder_radius_dips;
    let or = shape.outer_radius_dips;
    let body_l = sr;
    let body_r = sr + shape.body_width_dips;
    let span = body_r + sr;
    let depth = shape.body_height_dips;
    let ins = inset.max(0.0).min(shape.body_width_dips * 0.25);

    // Keep the attached edge flush at `cy = 0` while insetting only the free side
    // and vertical flanks when stroking so anti-aliased borders sit cleanly on pixels.
    let eff_bl = body_l + ins;
    let eff_br = (body_r - ins).max(eff_bl);
    let eff_d = (depth - ins).max(sr + 0.5);
    let eff_or = (or - ins)
        .max(0.0)
        .min((eff_br - eff_bl) * 0.5)
        .min((eff_d - sr).max(0.0));
    let eff_sr_r = (sr + ins).min(body_l + ins);

    let pt = |cx: f32, cy: f32| {
        let (x, y) = shape.transform_point(cx, cy);
        Vector2 {
            X: x + offset.0,
            Y: y + offset.1,
        }
    };
    // Reflections (`Bottom`, `Right`) reverse winding parity relative to `Top`/`Left`.
    let flipped = matches!(shape.edge, AttachedEdge::Bottom | AttachedEdge::Right);
    let concave_sweep = if flipped {
        D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
    } else {
        D2D1_SWEEP_DIRECTION_CLOCKWISE
    };
    let convex_sweep = if flipped {
        D2D1_SWEEP_DIRECTION_CLOCKWISE
    } else {
        D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
    };

    let geo = unsafe { factory.CreatePathGeometry()? };
    let sink = unsafe { geo.Open()? };
    unsafe {
        let start = if closed_fill {
            D2D1_FIGURE_BEGIN_FILLED
        } else {
            D2D1_FIGURE_BEGIN_HOLLOW
        };
        sink.BeginFigure(pt(0.0, 0.0), start);
        if sr > 0.0 {
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: pt(eff_bl, sr),
                size: D2D_SIZE_F {
                    width: eff_sr_r,
                    height: sr,
                },
                rotationAngle: 0.0,
                sweepDirection: concave_sweep,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
        } else {
            sink.AddLine(pt(eff_bl, 0.0));
        }
        sink.AddLine(pt(eff_bl, eff_d - eff_or));
        if eff_or > 0.0 {
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: pt(eff_bl + eff_or, eff_d),
                size: D2D_SIZE_F {
                    width: eff_or,
                    height: eff_or,
                },
                rotationAngle: 0.0,
                sweepDirection: convex_sweep,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
        }
        sink.AddLine(pt(eff_br - eff_or, eff_d));
        if eff_or > 0.0 {
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: pt(eff_br, eff_d - eff_or),
                size: D2D_SIZE_F {
                    width: eff_or,
                    height: eff_or,
                },
                rotationAngle: 0.0,
                sweepDirection: convex_sweep,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
        }
        sink.AddLine(pt(eff_br, sr));
        if sr > 0.0 {
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: pt(span, 0.0),
                size: D2D_SIZE_F {
                    width: eff_sr_r,
                    height: sr,
                },
                rotationAngle: 0.0,
                sweepDirection: concave_sweep,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
        } else {
            sink.AddLine(pt(eff_br, 0.0));
        }
        sink.EndFigure(if closed_fill {
            D2D1_FIGURE_END_CLOSED
        } else {
            D2D1_FIGURE_END_OPEN
        });
        sink.Close()?;
    }
    Ok(geo.into())
}

/// Synchronized transform for `SpatialGlassHost::root` during a Dynamic Island
/// morph or hide animation so the WinRT glass layer stays locked pixel-for-pixel
/// to the sibling DirectComposition `chrome_node`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassMorphTransform {
    pub sx: f32,
    pub sy: f32,
    pub tx: f32,
    pub ty: f32,
    pub opacity: f32,
}

/// Computes the exact `SpatialGlassHost::root` scale, offset, and opacity that
/// matches `chrome_node`'s transform across `Attached`, `Notch`, and `Floating`.
///
/// For `Attached` (`oy_px = 0`, `ox_px = shoulder_px`), `glass.primary` spans
/// `[0, body_w_px + 2 * shoulder_px]` starting at `x = 0`; scaling around the
/// body center `(ox_px + body_w_px * 0.5)` locks `y = 0` flush against the edge
/// and keeps both concave ears attached to the body flanks on every frame.
/// For `Floating` (`oy_px > 0`), `glass.primary` sits at `(ox_px, oy_px)`, so
/// `ty` preserves the capsule's top origin at `oy_px + hide_offset_y_px`.
#[must_use]
pub fn glass_morph_transform(
    capsule_ox_px: f32,
    capsule_oy_px: f32,
    body_w_px: f32,
    sx: f32,
    sy: f32,
    hide_offset_y_px: f32,
    opacity: f32,
) -> GlassMorphTransform {
    let finite = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
    let ox = finite(capsule_ox_px, 0.0).max(0.0);
    let oy = finite(capsule_oy_px, 0.0).max(0.0);
    let bw = finite(body_w_px, 0.0).max(0.0);
    let sx = finite(sx, 1.0).clamp(0.05, 1.25);
    let sy = finite(sy, 1.0).clamp(0.05, 1.25);
    let hide_y = finite(hide_offset_y_px, 0.0);
    let alpha = finite(opacity, 1.0).clamp(0.0, 1.0);
    let tx = (ox + bw * 0.5) * (1.0 - sx);
    let ty = oy * (1.0 - sy) + hide_y;
    GlassMorphTransform {
        sx,
        sy,
        tx,
        ty,
        opacity: alpha,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concave_shoulder_ears_are_excluded_and_body_is_included_on_all_four_edges() {
        for edge in [
            AttachedEdge::Top,
            AttachedEdge::Bottom,
            AttachedEdge::Left,
            AttachedEdge::Right,
        ] {
            let shape = AttachedIslandShape::new(edge, 200.0, 40.0, 12.0, 16.0);
            let (tw, th) = shape.total_size();
            if edge.is_vertical() {
                assert_eq!((tw, th), (40.0, 224.0));
            } else {
                assert_eq!((tw, th), (224.0, 40.0));
            }
            // Center of body is inside.
            let (mx, my) = shape.transform_point(112.0, 20.0);
            assert!(shape.contains_point(mx, my), "center inside for {edge:?}");
            // Attached edge midpoint is inside.
            let (ax, ay) = shape.transform_point(112.0, 0.5);
            assert!(
                shape.contains_point(ax, ay),
                "attached edge inside for {edge:?}"
            );
            // Deep inside concave left/right cutout squares must be transparent (click-through).
            let (lx, ly) = shape.transform_point(2.0, 11.0);
            assert!(
                !shape.contains_point(lx, ly),
                "left concave cutout for {edge:?}"
            );
            let (rx, ry) = shape.transform_point(222.0, 11.0);
            assert!(
                !shape.contains_point(rx, ry),
                "right concave cutout for {edge:?}"
            );
            // Solid shoulder wedge between the concave arc and the attached edge is inside.
            let (wx, wy) = shape.transform_point(10.0, 1.0);
            assert!(
                shape.contains_point(wx, wy),
                "shoulder wedge inside for {edge:?}"
            );
            // Point just beneath the left concave arc tip is outside (click-through).
            let (tx, ty) = shape.transform_point(1.0, 0.2);
            assert!(
                !shape.contains_point(tx, ty),
                "just beneath arc tip for {edge:?}"
            );
            // Outer convex bottom-left corner tip is excluded.
            let (ox, oy) = shape.transform_point(12.5, 39.5);
            assert!(
                !shape.contains_point(ox, oy),
                "outer corner cutout for {edge:?}"
            );
            // Round-trip point transform invariant.
            for (cx, cy) in [(0.0, 0.0), (12.0, 12.0), (112.0, 20.0), (224.0, 0.0)] {
                let (x, y) = shape.transform_point(cx, cy);
                let (rx2, ry2) = shape.to_canonical(x, y);
                assert!((rx2 - cx).abs() < 1e-4 && (ry2 - cy).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn interpolated_radii_clamp_cleanly_at_tiny_and_expanded_dimensions() {
        let compact = AttachedIslandShape::interpolated(AttachedEdge::Top, 180.0, 38.0, 0.0);
        assert_eq!(compact.shoulder_radius_dips, 12.0);
        assert_eq!(compact.outer_radius_dips, 16.0);

        let expanded = AttachedIslandShape::interpolated(AttachedEdge::Top, 440.0, 220.0, 1.0);
        assert_eq!(expanded.shoulder_radius_dips, 16.0);
        assert_eq!(expanded.outer_radius_dips, 22.0);

        let mid = AttachedIslandShape::interpolated(AttachedEdge::Top, 300.0, 100.0, 0.5);
        assert!((mid.shoulder_radius_dips - 14.0).abs() < 1e-4);
        assert!((mid.outer_radius_dips - 19.0).abs() < 1e-4);

        let tiny = AttachedIslandShape::new(AttachedEdge::Top, 10.0, 12.0, 16.0, 22.0);
        assert!(tiny.shoulder_radius_dips <= tiny.body_height_dips * 0.48 + 1e-4);
        assert!(tiny.outer_radius_dips <= tiny.body_width_dips * 0.5 + 1e-4);
        assert!(tiny.shoulder_radius_dips + tiny.outer_radius_dips <= tiny.body_height_dips + 1e-4);

        let nan = AttachedIslandShape::interpolated(AttachedEdge::Bottom, f32::NAN, 40.0, f32::NAN);
        assert!(nan.body_width_dips.is_finite() && nan.shoulder_radius_dips.is_finite());
    }

    #[test]
    fn glass_morph_transform_matches_chrome_node_across_styles_and_interrupts() {
        // Attached (sr = 18px, body_w = 300px, oy = 0px): verify body center invariant
        // and y = 0 lock across start, mid-morph, and resting/interrupted identity.
        let sr = 18.0;
        let bw = 300.0;
        for (sx, sy, alpha) in [(0.62, 0.55, 0.25), (0.85, 0.80, 0.7), (1.0, 1.0, 1.0)] {
            let tf = glass_morph_transform(sr, 0.0, bw, sx, sy, 0.0, alpha);
            let center_before = sr + bw * 0.5;
            let center_after = tf.tx + tf.sx * center_before;
            assert!((center_after - center_before).abs() < 1e-4);
            assert!(
                (tf.ty - 0.0).abs() < 1e-4,
                "attached top edge must stay flush at y=0"
            );
            // Left body edge in glass space (u = sr) must equal chrome_node's body left edge.
            let chrome_tx = bw * (1.0 - sx) * 0.5;
            let chrome_body_l = sr + (chrome_tx - sr * sx) + sx * sr;
            let glass_body_l = tf.tx + tf.sx * sr;
            assert!((glass_body_l - chrome_body_l).abs() < 1e-4);
            assert!((tf.opacity - alpha).abs() < 1e-4);
        }

        // Rest / cancel resets to exact identity (no stale transform).
        let rest = glass_morph_transform(sr, 0.0, bw, 1.0, 1.0, -12.0, 1.0);
        assert_eq!(rest.sx, 1.0);
        assert_eq!(rest.sy, 1.0);
        assert_eq!(rest.tx, 0.0);
        assert_eq!(rest.ty, -12.0);
        assert_eq!(rest.opacity, 1.0);

        // Floating (ox = 12, oy = 8): top edge stays locked at oy while scaling.
        let fl = glass_morph_transform(12.0, 8.0, 220.0, 0.75, 0.75, 0.0, 0.5);
        assert!((fl.ty + fl.sy * 8.0 - 8.0).abs() < 1e-4);
        assert!((fl.tx + fl.sx * 122.0 - 122.0).abs() < 1e-4);

        // Non-finite inputs sanitize safely without NaN propagation.
        let safe = glass_morph_transform(
            f32::NAN,
            f32::INFINITY,
            bw,
            f32::NAN,
            f32::NAN,
            f32::NAN,
            f32::NAN,
        );
        assert!(
            safe.sx.is_finite()
                && safe.sy.is_finite()
                && safe.tx.is_finite()
                && safe.ty.is_finite()
                && safe.opacity.is_finite()
        );
    }
}
