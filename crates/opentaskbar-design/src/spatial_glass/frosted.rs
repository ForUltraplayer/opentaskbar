//! Colourless frosted body for surfaces that carry text: popup menus and the
//! Settings window. Pure math: `imp` turns it into one composition effect.

use super::{SpatialGlassConfig, readability_curve};
use crate::Rgb;
use crate::spatial_glass::ClearOptics;
use opentaskbar_core::settings::DockGlassMaterial;

/// Full strength of `readability_curve`: white drops to half before it is blurred.
pub(super) const FROST_READABILITY: f32 = 1.0;
/// Part of the glass that stays in a remote session. Remote Desktop can return a flat
/// backdrop even with effects on; the rest lets the real desktop show through.
const REMOTE_OPACITY: f32 = 0.95;
/// Surface opacity the layer strengths are designed at (the settings default).
const DESIGN_OPACITY: f32 = 0.9;

/// Kind of surface the frosted body is drawn for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrostedSurface {
    /// Popup menus: light layer, thin rim light of the clear dock.
    Menu,
    /// The Settings window: strong blur and a denser layer for long text.
    Window,
}

/// Neutral layer over the blurred backdrop of one window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrostedBody {
    /// Weight of the neutral layer over the blurred backdrop.
    pub scrim: f32,
    /// Opacity of the same layer when there is no backdrop to blur.
    pub plain: f32,
    /// Whether Windows hands out the live backdrop.
    pub live: bool,
    /// Directional rim light; `None` keeps the drawn one-pixel edge.
    pub rim: Option<ClearOptics>,
}

/// Interpolates `(floor, design, full)` over the surface opacity setting.
fn layer_strength((floor, design, full): (f32, f32, f32), opacity: f32) -> f32 {
    if opacity <= DESIGN_OPACITY {
        floor + (design - floor) * (opacity / DESIGN_OPACITY)
    } else {
        design + (full - design) * ((opacity - DESIGN_OPACITY) / (1.0 - DESIGN_OPACITY))
    }
}

impl FrostedBody {
    /// Neutral grey of the layer.
    pub const fn layer_rgb(is_dark: bool) -> Rgb {
        if is_dark {
            (22, 22, 24)
        } else {
            (250, 250, 252)
        }
    }

    /// Secondary text that stays readable over the brightest and darkest backdrop.
    pub const fn secondary_ink(is_dark: bool) -> Rgb {
        if is_dark {
            (232, 234, 238)
        } else {
            (45, 45, 50)
        }
    }

    /// Body colour over the backdrop that is hardest to read on: white behind dark
    /// glass, black behind light glass.
    pub fn hardest_body(self, is_dark: bool) -> Rgb {
        let backdrop = if is_dark { 1.0 } else { 0.0 };
        let layer = Self::layer_rgb(is_dark);
        let mix = |channel| {
            let value = self.channel_over(backdrop, f32::from(channel) / 255.0, is_dark);
            (value * 255.0).round() as u8
        };
        (mix(layer.0), mix(layer.1), mix(layer.2))
    }

    /// One channel of the body over a flat backdrop (`0.0..=1.0`), before saturation.
    pub fn channel_over(self, backdrop: f32, layer: f32, is_dark: bool) -> f32 {
        if !self.live {
            return backdrop + (layer - backdrop) * self.plain;
        }
        let shaped = readability_curve(FROST_READABILITY, is_dark)
            .map_or(backdrop, |(c1, c2, c3, c4)| {
                c1 * backdrop * backdrop + (c2 + c3) * backdrop + c4
            });
        shaped + (layer - shaped) * self.scrim
    }
}

impl SpatialGlassConfig {
    /// Switches an enabled glass surface to the colourless frosted body.
    ///
    /// `live` is false when Windows gives no live backdrop (transparency effects off,
    /// energy saver). The surface then samples nothing and draws the neutral layer alone.
    /// The blur, edge light and opacity settings still scale the look.
    #[must_use]
    pub fn with_frosted_body(self, surface: FrostedSurface, opacity: f64, live: bool) -> Self {
        if !self.enabled || self.top_flush {
            return self;
        }
        let opacity = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0) as f32
        } else {
            DESIGN_OPACITY
        };
        let (blur_sigma, scrim, plain, rim, edge) = match surface {
            FrostedSurface::Menu => (
                (self.blur_sigma * 2.0).clamp(10.0, 40.0),
                (0.36, 0.50, 0.90),
                (0.80, 0.88, 0.97),
                ClearOptics::for_material(DockGlassMaterial::ThinClear),
                1.0,
            ),
            FrostedSurface::Window => (
                (self.blur_sigma * 3.4).clamp(16.0, 60.0),
                (0.46, 0.62, 0.92),
                (0.86, 0.93, 0.98),
                None,
                0.6,
            ),
        };
        Self {
            blur_sigma,
            saturation: self.saturation.min(1.2),
            tint_alpha: 0.0,
            edge_glow: self.edge_glow * edge,
            pointer_light: false,
            tint_rgb: None,
            rim_rgb: None,
            noise: 0.0,
            readability: FROST_READABILITY,
            optics: None,
            frosted: Some(FrostedBody {
                scrim: layer_strength(scrim, opacity),
                plain: layer_strength(plain, opacity),
                live,
                rim,
            }),
            ..self
        }
    }

    /// Opacity of the whole glass tree for a frosted surface.
    #[must_use]
    pub fn frosted_opacity(&self, remote_session: bool) -> f32 {
        if remote_session && self.frosted.is_some_and(|body| body.live) {
            REMOTE_OPACITY
        } else {
            1.0
        }
    }
}
