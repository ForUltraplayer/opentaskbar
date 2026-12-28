//! Backdrop-adaptive body of the original glass (`SmartGlass`).
//!
//! Every pixel is limited by its own luminance inside the effect graph, so the glass
//! follows whatever is behind it without a screen capture, a CPU readback or a timer. The
//! numbers below are solved once per configuration; the compositor does the rest.

use super::{SpatialGlassConfig, body_tint_rgb, glass_body_weights};
use crate::tokens::Rgba;

/// Rec. 709 luma weights of the grey input.
pub(super) const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];
/// Luma weights the system saturation effect mixes with.
const SATURATION_LUMA: [f32; 3] = [0.213, 0.715, 0.072];
/// Normal text contrast (WCAG AA) aimed for on the hardest backdrop.
const TARGET_CONTRAST: f64 = 4.5;
/// The limiter keeps the order of backdrop tones up to this strength.
const MAX_LIMIT: f32 = 0.5;
/// The backdrop always stays visible.
const MAX_TINT: f32 = 0.85;

/// Solved strength of the limiter and weight of the tint layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct AdaptiveBody {
    pub(super) limit: f32,
    pub(super) tint: f32,
}

impl AdaptiveBody {
    /// `(c1, c2, c3, c4)` of the arithmetic composite over the backdrop `B` and its grey
    /// `L`. Dark glass is `B - k*B*L`; light glass is its mirror `1 - (1-B) * (1 - k*(1-L))`.
    pub(super) fn limiter(self, is_dark: bool) -> (f32, f32, f32, f32) {
        let k = self.limit;
        if is_dark {
            (-k, 1.0, 0.0, 0.0)
        } else {
            (k, 1.0 - k, -k, k)
        }
    }

    /// Glass colour over a flat backdrop, in the order the effect graph works.
    pub(super) fn color_over(self, config: SpatialGlassConfig, backdrop: [f32; 3]) -> Rgba {
        let (c1, c2, c3, c4) = self.limiter(config.is_dark);
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let grey = dot(LUMA, backdrop);
        let limited = backdrop.map(|b| (c1 * b * grey + c2 * b + c3 * grey + c4).clamp(0.0, 1.0));
        let neutral = dot(SATURATION_LUMA, limited);
        let (r, g, b) = body_tint_rgb(config);
        let mix = |channel: f32, tint: u8| {
            let saturated = (neutral + (channel - neutral) * config.saturation).clamp(0.0, 1.0);
            let tint = f32::from(tint) / 255.0;
            ((saturated + (tint - saturated) * self.tint) * 255.0).round() as u8
        };
        Rgba::from_rgb(mix(limited[0], r), mix(limited[1], g), mix(limited[2], b))
    }

    /// Lowest primary-text contrast over any backdrop. The corners of the colour cube are
    /// the extremes of the limiter, and blurring only mixes colours between them.
    pub(super) fn worst_contrast(self, config: SpatialGlassConfig) -> f64 {
        let (r, g, b) = if config.is_dark {
            crate::DARK.text_primary
        } else {
            crate::LIGHT.text_primary
        };
        let ink = Rgba::from_rgb(r, g, b);
        (0..8_u8)
            .map(|corner| {
                let backdrop = [0, 1, 2].map(|bit| f32::from((corner >> bit) & 1));
                self.color_over(config, backdrop).contrast_ratio(ink)
            })
            .fold(f64::INFINITY, f64::min)
    }
}

/// The adaptive body for `config`, or `None` when the non-adaptive graph has to be used:
/// adaptation off, a frosted surface, or no live backdrop to adapt to.
///
/// Picks the weakest limit that keeps primary text readable, so a calm backdrop is left
/// alone. When the limit alone is not enough the tint grows. A theme tint too close to the
/// text colour cannot reach the target; it keeps its own weight and the strongest limit.
pub(super) fn adaptive_body(
    config: SpatialGlassConfig,
    transparency_enabled: bool,
) -> Option<AdaptiveBody> {
    if !config.adaptive || !transparency_enabled || config.frosted.is_some() {
        return None;
    }
    let base = if config.optics.is_some() {
        config.tint_alpha.clamp(0.0, MAX_TINT)
    } else {
        glass_body_weights(config, true).1
    };
    let readable = |body: &AdaptiveBody| body.worst_contrast(config) >= TARGET_CONTRAST;
    let weaker = (0..=10_u8).map(|step| AdaptiveBody {
        limit: MAX_LIMIT * f32::from(step) / 10.0,
        tint: base,
    });
    let denser = (1..=45_u8)
        .map(|step| AdaptiveBody {
            limit: MAX_LIMIT,
            tint: base + 0.02 * f32::from(step),
        })
        .take_while(|body| body.tint <= MAX_TINT)
        .chain((base < MAX_TINT).then_some(AdaptiveBody {
            limit: MAX_LIMIT,
            tint: MAX_TINT,
        }));
    Some(weaker.chain(denser).find(readable).unwrap_or(AdaptiveBody {
        limit: MAX_LIMIT,
        tint: base,
    }))
}
