//! Uniform scaling of a fixed chip design into a chip the crowded dock made narrower.

use crate::dock::dcomp::*;
use windows_numerics::Matrix3x2;

/// Smallest scale the dock's own compaction asks for. Anything narrower, like the square
/// chips of a vertical dock, keeps the painter's own abbreviations.
const SMALLEST: f32 = 0.68;

/// Size a design is laid out at. Its content is drawn at `scale`, so a narrow chip shows
/// the whole design a little smaller instead of cutting its texts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Squeeze {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

impl Squeeze {
    /// `natural` is the width of the design on a dock with room for it.
    pub fn new(width: f32, height: f32, natural: f32) -> Self {
        let scale = width / natural;
        let scale = if (SMALLEST - 0.005..1.0).contains(&scale) {
            scale
        } else {
            1.0
        };
        Self {
            width: width / scale,
            height: height / scale,
            scale,
        }
    }

    /// Runs `paint`, which draws into `width` x `height`, at this scale.
    ///
    /// # Safety
    /// `dc` must be a live render target inside an active draw session.
    pub unsafe fn paint(
        self,
        dc: &ID2D1RenderTarget,
        paint: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        if self.scale >= 1.0 {
            return paint();
        }
        let mut base = Matrix3x2::default();
        // SAFETY: `dc` is a live render target (function contract).
        unsafe { dc.GetTransform(&raw mut base) };
        let scaled = Matrix3x2 {
            M11: base.M11 * self.scale,
            M12: base.M12 * self.scale,
            M21: base.M21 * self.scale,
            M22: base.M22 * self.scale,
            ..base
        };
        // SAFETY: as above.
        unsafe { dc.SetTransform(&raw const scaled) };
        let result = paint();
        // SAFETY: as above; the caller's transform is restored on failure as well.
        unsafe { dc.SetTransform(&raw const base) };
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chip_with_room_is_not_scaled_and_a_narrow_one_keeps_its_design() {
        for width in [160.0, 200.0] {
            let whole = Squeeze::new(width, 40.0, 160.0);
            assert_eq!((whole.width, whole.height, whole.scale), (width, 40.0, 1.0));
        }
        for factor in [0.84, 0.72, 0.68] {
            let squeezed = Squeeze::new(160.0 * factor, 40.0, 160.0);
            assert!((squeezed.width - 160.0).abs() < 0.01, "{factor}");
            assert!((squeezed.height * squeezed.scale - 40.0).abs() < 0.01);
        }
        // A vertical dock gives every chip the same narrow square.
        assert_eq!(Squeeze::new(60.0, 40.0, 160.0).scale, 1.0);
        assert_eq!(Squeeze::new(60.0, 40.0, 0.0).scale, 1.0);
    }
}
