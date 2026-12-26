//! Typed design token values shared by the Windows accent palette, theme packs and
//! the widget-pack resolver. Mirrors the UI types (`Brush`, `Color`, `CornerRadius`,
//! `Thickness`, `double`, `FontFamily`) used by `WidgetPack.Convert`.
//!
//! # Token layers
//!
//! - **Primitive values** live here (`Rgba`, `CornerRadius`, `Thickness`,
//!   `Gradient`, `RadialGradient`) and in the crate-root [`crate::Palette`].
//! - **Semantic roles** are the typed scales in this module: [`TypeRole`],
//!   [`MotionTokens`], [`InteractionTokens`], [`ModalScrim`] and [`BrushSupport`].
//!   [`crate::theme::SurfaceRole`] owns surface semantics.
//! - **Component tokens** are registered by [`EDITOR_TOKENS`] and derived by
//!   [`crate::radius::RadiusManager`]; both keep their existing key spellings.
//! - **Surface-specific metrics** stay with their surface owner: Settings
//!   spacing/control sizes in `opentaskbar-settings`, dock/flyout geometry in
//!   `opentaskbar-ui`, and renderer capability in the native renderers.
//!
//! Resolution stays in [`crate::theme`] (one `ThemeSnapshot`, layered
//! base < Windows < pack < overrides); this module defines values, not a second
//! token store or resolver.

use std::collections::BTreeMap;

/// RGBA color; `a` is 255 for opaque colors. Byte order matches `Color.FromArgb`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self::new(r, g, b, 255)
    }

    /// Parses CSS colour literals: `#RGB`, `#ARGB`, `#RRGGBB`, `#AARRGGBB`
    /// (case-insensitive, leading `#` optional) or a named colour such as `Transparent`.
    pub fn from_hex(text: &str) -> Option<Self> {
        let value = text.trim().trim_start_matches('#');
        // All slicing happens on the byte buffer: a multi-byte character can never
        // be split at a non-char boundary (which would panic with `&value[..]`).
        // Non-ASCII bytes simply fail to parse and yield `None`.
        let bytes = value.as_bytes();
        let pair = |i: usize| -> Option<u8> {
            let digits = std::str::from_utf8(bytes.get(i..i + 2)?).ok()?;
            u8::from_str_radix(digits, 16).ok()
        };
        let nibble = |i: usize| -> Option<u8> {
            let digit = (bytes.get(i).copied()? as char).to_digit(16)? as u8;
            Some(digit * 17)
        };
        match bytes.len() {
            3 => Some(Self::from_rgb(nibble(0)?, nibble(1)?, nibble(2)?)),
            4 => Some(Self::new(nibble(1)?, nibble(2)?, nibble(3)?, nibble(0)?)),
            6 => Some(Self::from_rgb(pair(0)?, pair(2)?, pair(4)?)),
            8 => Some(Self::new(pair(2)?, pair(4)?, pair(6)?, pair(0)?)),
            _ => named_color(text.trim()),
        }
    }

    /// GPUI's `0xRRGGBBAA` representation.
    pub const fn to_gpui(self) -> u32 {
        ((self.r as u32) << 24) | ((self.g as u32) << 16) | ((self.b as u32) << 8) | self.a as u32
    }

    pub fn with_alpha(self, alpha: u8) -> Self {
        Self { a: alpha, ..self }
    }

    pub fn scaled_alpha(self, scale: f64) -> Self {
        let a = ((f64::from(self.a) * scale).round() as i64).clamp(0, 255) as u8;
        self.with_alpha(a)
    }

    pub fn hex(self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.a, self.r, self.g, self.b)
        }
    }

    /// Relative luminance (WCAG 2.0): used for `ContrastForeground`.
    pub fn luminance(self) -> f64 {
        fn channel(value: u8) -> f64 {
            let srgb = f64::from(value) / 255.0;
            if srgb <= 0.04045 {
                srgb / 12.92
            } else {
                ((srgb + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(self.r) + 0.7152 * channel(self.g) + 0.0722 * channel(self.b)
    }

    /// Alpha-composites `self` over `backdrop` using standard Porter-Duff source-over.
    pub fn composite_over(self, backdrop: Self) -> Self {
        if self.a == 255 {
            return self;
        }
        if self.a == 0 {
            return backdrop;
        }
        let fg_a = f64::from(self.a) / 255.0;
        let bg_a = f64::from(backdrop.a) / 255.0;
        let out_a = fg_a + bg_a * (1.0 - fg_a);
        if out_a <= 0.0 {
            return Self::new(0, 0, 0, 0);
        }
        let blend = |fg: u8, bg: u8| -> u8 {
            let v = (f64::from(fg) * fg_a + f64::from(bg) * bg_a * (1.0 - fg_a)) / out_a;
            (v.round() as i64).clamp(0, 255) as u8
        };
        Self::new(
            blend(self.r, backdrop.r),
            blend(self.g, backdrop.g),
            blend(self.b, backdrop.b),
            ((out_a * 255.0).round() as i64).clamp(0, 255) as u8,
        )
    }

    /// Contrast between opaque colors. Composite translucent colors first.
    pub fn contrast_ratio(self, other: Self) -> f64 {
        let a = self.luminance();
        let b = other.luminance();
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    pub fn contrast_foreground(self) -> Self {
        let white = Self::from_rgb(255, 255, 255);
        let black = Self::from_rgb(0, 0, 0);
        if self.contrast_ratio(white) >= self.contrast_ratio(black) {
            white
        } else {
            black
        }
    }

    /// Selects a readable foreground for `self` (an opaque or already-composited background).
    ///
    /// Honors an authored `preferred` foreground when its contrast ratio meets `min_ratio`;
    /// otherwise selects the highest-contrast candidate between white and black.
    pub fn best_foreground(self, preferred: Option<Self>, min_ratio: f64) -> Self {
        if let Some(pref) = preferred {
            let opaque_pref = pref.composite_over(self);
            if self.contrast_ratio(opaque_pref) >= min_ratio {
                return opaque_pref;
            }
        }
        self.contrast_foreground()
    }

    /// Selects a readable foreground for a potentially translucent fill `self`
    /// composited over `backdrop` using Porter-Duff source-over.
    pub fn best_foreground_over(
        self,
        backdrop: Self,
        preferred: Option<Self>,
        min_ratio: f64,
    ) -> Self {
        self.composite_over(backdrop)
            .best_foreground(preferred, min_ratio)
    }

    pub fn mix(self, other: Self, amount: f64) -> Self {
        let t = amount.clamp(0.0, 1.0);
        let mix = |a: u8, b: u8| {
            ((f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as i64).clamp(0, 255) as u8
        };
        Self::from_rgb(
            mix(self.r, other.r),
            mix(self.g, other.g),
            mix(self.b, other.b),
        )
    }

    /// Component-wise RGBA interpolation **including alpha**.
    ///
    /// Unlike [`Self::mix`], which is a colour mix that always returns an
    /// opaque colour, this is the primitive for cross-fading translucent
    /// brushes (theme transitions, hover overlays).
    pub fn lerp(self, target: Self, t: f64) -> Self {
        let t = t.clamp(0.0, 1.0);
        let lerp = |a: u8, b: u8| {
            ((f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as i64).clamp(0, 255) as u8
        };
        Self::new(
            lerp(self.r, target.r),
            lerp(self.g, target.g),
            lerp(self.b, target.b),
            lerp(self.a, target.a),
        )
    }

    pub fn lighten(self, amount: f64) -> Self {
        self.mix(Self::from_rgb(255, 255, 255), amount)
    }

    pub fn darken(self, amount: f64) -> Self {
        self.mix(Self::from_rgb(0, 0, 0), amount)
    }
}

impl From<crate::Rgb> for Rgba {
    fn from(rgb: crate::Rgb) -> Self {
        Self::from_rgb(rgb.0, rgb.1, rgb.2)
    }
}

/// Semantic typography roles shared across GPUI Settings, DirectComposition chips, and flyouts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeRole {
    /// Large display text used by PlainUI's largest heading tier.
    Display,
    PageTitle,
    SectionTitle,
    /// Supporting headings between body and section titles.
    Subheading,
    Body,
    Control,
    /// Compact numeric values in Settings controls.
    ControlNumeric,
    Compact,
    Caption,
    Metadata,
    ChipPrimary,
    ChipSecondary,
    ChipNumeric,
    /// Settings section header above a card (`section_card` title). Smaller than
    /// [`Self::SectionTitle`], which stays reserved for larger section headings.
    SectionHeader,
    /// Title text of a single settings row.
    RowTitle,
    /// Compact status text (banners, footers, badges).
    StatusText,
}

/// Logical DIP typography metrics for a semantic [`TypeRole`] before user font scaling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeSpec {
    pub size_dip: f32,
    pub line_dip: f32,
    pub weight: u16,
}

impl TypeRole {
    /// Numeric roles request equal-width figures from the renderer when the font supports them.
    pub const fn tabular_figures(self) -> bool {
        matches!(self, Self::ControlNumeric | Self::ChipNumeric)
    }

    pub const fn spec(self) -> TypeSpec {
        match self {
            Self::Display => TypeSpec {
                size_dip: 30.0,
                line_dip: 40.0,
                weight: 600,
            },
            Self::PageTitle => TypeSpec {
                size_dip: 24.0,
                line_dip: 32.0,
                weight: 600,
            },
            Self::SectionTitle => TypeSpec {
                size_dip: 18.0,
                line_dip: 26.0,
                weight: 600,
            },
            Self::Subheading => TypeSpec {
                size_dip: 16.0,
                line_dip: 24.0,
                weight: 600,
            },
            Self::Body => TypeSpec {
                size_dip: 14.0,
                line_dip: 20.0,
                weight: 400,
            },
            Self::Control => TypeSpec {
                size_dip: 13.0,
                line_dip: 18.0,
                weight: 500,
            },
            Self::ControlNumeric => TypeSpec {
                size_dip: 11.5,
                line_dip: 16.0,
                weight: 600,
            },
            Self::Compact => TypeSpec {
                size_dip: 12.0,
                line_dip: 16.0,
                weight: 500,
            },
            Self::Caption => TypeSpec {
                size_dip: 12.0,
                line_dip: 16.0,
                weight: 400,
            },
            Self::Metadata => TypeSpec {
                size_dip: 11.0,
                line_dip: 16.0,
                weight: 400,
            },
            Self::ChipPrimary => TypeSpec {
                size_dip: 13.0,
                line_dip: 18.0,
                weight: 600,
            },
            Self::ChipSecondary => TypeSpec {
                size_dip: 11.0,
                line_dip: 16.0,
                weight: 400,
            },
            Self::ChipNumeric => TypeSpec {
                size_dip: 14.0,
                line_dip: 18.0,
                weight: 600,
            },
            // Section header and row title share the metrics the Settings
            // components were authored with (13 px semibold); the roles exist
            // so the two surfaces can diverge independently later.
            Self::SectionHeader | Self::RowTitle => TypeSpec {
                size_dip: 13.0,
                line_dip: 18.0,
                weight: 600,
            },
            Self::StatusText => TypeSpec {
                size_dip: 12.0,
                line_dip: 16.0,
                weight: 500,
            },
        }
    }
}

/// Geometry of a horizontally centred shadow layer, in logical DIPs.
/// Colour remains owned by the active surface palette.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowLayer {
    pub offset_y: f32,
    pub blur: f32,
}

/// Elevation geometry for floating Settings surfaces. Native glass retains its
/// own compositor geometry and protected Dock and flyout surfaces are unchanged.
pub struct ElevationTokens;

impl ElevationTokens {
    pub const PREVIEW: ShadowLayer = ShadowLayer {
        offset_y: 2.0,
        blur: 4.0,
    };
    pub const POPOVER: ShadowLayer = ShadowLayer {
        offset_y: 10.0,
        blur: 28.0,
    };
    pub const DIALOG_LIFT: ShadowLayer = ShadowLayer {
        offset_y: 26.0,
        blur: 80.0,
    };
    pub const DIALOG_CONTACT: ShadowLayer = ShadowLayer {
        offset_y: 3.0,
        blur: 12.0,
    };
}

/// Standardized animation duration tokens (milliseconds). Under reduced motion these collapse to 0.
pub struct MotionTokens;

impl MotionTokens {
    pub const HOVER_MS: u32 = 120;
    pub const DIALOG_MS: u32 = 220;
    /// Theme snapshot cross-fade. Long enough to read as a transition, short
    /// enough that a theme switch never feels sluggish; retargeted, never
    /// restarted, when another theme arrives mid-transition.
    pub const THEME_MS: u32 = 250;

    pub const fn resolve_ms(base_ms: u32, reduced_motion: bool) -> u32 {
        if reduced_motion { 0 } else { base_ms }
    }
}

/// Shared interaction-state constants (opacity/alpha policy).
///
/// Renderer-specific hover treatments stay with their renderer; these are the
/// values the design-owned theme defaults already use.
pub struct InteractionTokens;

impl InteractionTokens {
    /// Pressed surfaces are the hover overlay at this alpha multiplier.
    pub const PRESSED_HOVER_ALPHA_SCALE: f64 = 1.5;
    pub const HOVER_OVERLAY_ALPHA_DARK: u8 = 0x22;
    pub const HOVER_OVERLAY_ALPHA_LIGHT: u8 = 0x18;
    pub const PRESSED_OVERLAY_ALPHA_DARK: u8 = 0x38;
    pub const PRESSED_OVERLAY_ALPHA_LIGHT: u8 = 0x2A;

    /// Hover overlay alpha for the active light/dark mode.
    pub const fn hover_overlay_alpha(dark: bool) -> u8 {
        if dark {
            Self::HOVER_OVERLAY_ALPHA_DARK
        } else {
            Self::HOVER_OVERLAY_ALPHA_LIGHT
        }
    }

    /// Pressed overlay alpha for the active light/dark mode.
    pub const fn pressed_overlay_alpha(dark: bool) -> u8 {
        if dark {
            Self::PRESSED_OVERLAY_ALPHA_DARK
        } else {
            Self::PRESSED_OVERLAY_ALPHA_LIGHT
        }
    }
}

/// Standard ease-in-out curve (smoothstep) for time-normalized `t` in `0..=1`.
pub fn ease_in_out(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `f32` smoothstep ease-in-out curve shared by native animation paths.
/// Clamps `t` to `0..=1`; `NaN` counts as the start (`0.0`).
#[must_use]
pub fn ease_in_out_f32(t: f32) -> f32 {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    t * t * (3.0 - 2.0 * t)
}

/// Shared cubic ease-out curve (`1 - (1 - t)^3`).
/// Clamps `t` to `0..=1`; `NaN` counts as the start (`0.0`).
#[must_use]
pub fn cubic_ease_out(t: f32) -> f32 {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    let inv = 1.0 - t;
    1.0 - inv * inv * inv
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionPolicy {
    Full,
    Reduced,
}

impl MotionPolicy {
    pub fn allows_motion(self) -> bool {
        matches!(self, Self::Full)
    }
}

/// Resolves the effective motion policy combining the in-app toggle, Focus Mode, and
/// OS `SPI_GETCLIENTAREAANIMATION` preference.
pub fn resolve_motion_policy(
    animations_enabled: bool,
    focus_mode: bool,
    os_client_area_animations: bool,
) -> MotionPolicy {
    if animations_enabled && !focus_mode && os_client_area_animations {
        MotionPolicy::Full
    } else {
        MotionPolicy::Reduced
    }
}

/// `DockSettings.EffectiveAnimationsEnabled`: the app toggle plus Focus Mode.
pub fn effective_animations_enabled(animations_enabled: bool, focus_mode: bool) -> bool {
    animations_enabled && !focus_mode
}

/// Clamps an opacity into `0.0..=1.0`; non-finite values mean "no surface".
pub fn clamp_opacity(opacity: f64) -> f64 {
    if !opacity.is_finite() {
        return 0.0;
    }
    opacity.clamp(0.0, 1.0)
}

/// Converts an opacity to an 8-bit alpha byte (one rule shared by glass, theme
/// materials and the dock renderer).
pub fn alpha_from_opacity(opacity: f64) -> u8 {
    (clamp_opacity(opacity) * 255.0).round() as u8
}

/// Dimming layer behind a modal, ordered by how the surfaces can stack.
///
/// One authoritative policy for the scrim alpha of each modal layer; consumers
/// pass the layer to their scrim helper instead of hardcoding a literal. The
/// scrim only isolates the dialog from the page - it is never the dialog's own
/// fill and never a text background. See DESIGN_SYSTEM.md §8.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalScrim {
    /// Brush picker (`0x78`): the top-most layer, can open over the studio.
    Picker,
    /// Widget and email editor panels (`0x99`).
    Panel,
    /// Theme Studio over the settings page (`0xd9`).
    Studio,
}

impl ModalScrim {
    /// The composite of a modal's background material over its scrim must stay
    /// at least this opaque; a thinner material lets page content carry through
    /// the card and fight its opaque ink and focus ring.
    pub const MIN_MATERIAL_COMPOSITE_ALPHA: f32 = 0.75;

    /// Alpha of this layer's scrim.
    ///
    /// Each layer has a fixed value; when layers stack (a brush picker opened
    /// over the Theme Studio) their scrims composite, so the dimming the user
    /// sees is cumulative even though no layer's value changes.
    pub const fn alpha(self) -> u8 {
        match self {
            Self::Picker => 0x78,
            Self::Panel => 0x99,
            Self::Studio => 0xd9,
        }
    }
}

/// Named colours accepted by `ColorConverter` (the subset used by reference themes).
pub fn named_color(text: &str) -> Option<Rgba> {
    let rgb = |r, g, b| Rgba::from_rgb(r, g, b);
    let value = match text.trim().to_ascii_lowercase().as_str() {
        "transparent" => Rgba::new(0, 0, 0, 0),
        "black" => rgb(0, 0, 0),
        "white" => rgb(255, 255, 255),
        "red" => rgb(255, 0, 0),
        "green" => rgb(0, 128, 0),
        "lime" => rgb(0, 255, 0),
        "blue" => rgb(0, 0, 255),
        "yellow" => rgb(255, 255, 0),
        "cyan" | "aqua" => rgb(0, 255, 255),
        "magenta" | "fuchsia" => rgb(255, 0, 255),
        "gray" | "grey" => rgb(128, 128, 128),
        "darkgray" => rgb(169, 169, 169),
        "lightgray" => rgb(211, 211, 211),
        "slategray" => rgb(112, 128, 144),
        "silver" => rgb(192, 192, 192),
        "orange" => rgb(255, 165, 0),
        "purple" => rgb(128, 0, 128),
        "pink" => rgb(255, 192, 203),
        "brown" => rgb(165, 42, 42),
        "teal" => rgb(0, 128, 128),
        "navy" => rgb(0, 0, 128),
        "maroon" => rgb(128, 0, 0),
        "olive" => rgb(128, 128, 0),
        "indigo" => rgb(75, 0, 130),
        "gold" => rgb(255, 215, 0),
        _ => return None,
    };
    Some(value)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CornerRadius {
    pub top_left: i32,
    pub top_right: i32,
    pub bottom_right: i32,
    pub bottom_left: i32,
}

impl CornerRadius {
    pub const fn uniform(value: i32) -> Self {
        Self {
            top_left: value,
            top_right: value,
            bottom_right: value,
            bottom_left: value,
        }
    }

    /// UI-style `left,top,right,bottom` / `left,top` parsing (values are DIPs or px).
    pub fn parse(text: &str) -> Option<Self> {
        let parts: Vec<f64> = text
            .split(',')
            .map(|part| part.trim().parse::<f64>().ok())
            .collect::<Option<Vec<_>>>()?;
        let round = |v: f64| -> Option<i32> {
            (v.is_finite() && (0.0..=2048.0).contains(&v)).then(|| v.round() as i32)
        };
        match parts.as_slice() {
            [a] => Some(Self::uniform(round(*a)?)),
            [a, b] => {
                let (a, b) = (round(*a)?, round(*b)?);
                Some(Self {
                    top_left: a,
                    top_right: b,
                    bottom_right: a,
                    bottom_left: b,
                })
            }
            [a, b, c, d] => Some(Self {
                top_left: round(*a)?,
                top_right: round(*b)?,
                bottom_right: round(*c)?,
                bottom_left: round(*d)?,
            }),
            _ => None,
        }
    }

    /// Rounds each corner toward `target`; used by theme transitions.
    pub fn interpolate(self, target: Self, t: f64) -> Self {
        let lerp = |a: i32, b: i32| {
            (f64::from(a) + (f64::from(b) - f64::from(a)) * t.clamp(0.0, 1.0)).round() as i32
        };
        Self {
            top_left: lerp(self.top_left, target.top_left),
            top_right: lerp(self.top_right, target.top_right),
            bottom_right: lerp(self.bottom_right, target.bottom_right),
            bottom_left: lerp(self.bottom_left, target.bottom_left),
        }
    }

    /// The single corner value a uniform-radius consumer draws.
    ///
    /// Top-left is the historical representative documented by the dock
    /// renderer. It is deliberately not an average: asymmetric corners are
    /// authored for corner-capable geometry and a uniform fallback must stay
    /// one of the authored values.
    pub const fn representative(self) -> i32 {
        self.top_left
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Thickness {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Thickness {
    pub const fn uniform(value: i32) -> Self {
        Self {
            left: value,
            top: value,
            right: value,
            bottom: value,
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let radius = CornerRadius::parse(text)?;
        Some(Self {
            left: radius.top_left,
            top: radius.top_right,
            right: radius.bottom_right,
            bottom: radius.bottom_left,
        })
    }

    /// Rounds each side toward `target`; used by theme transitions.
    pub fn interpolate(self, target: Self, t: f64) -> Self {
        let radius = CornerRadius {
            top_left: self.left,
            top_right: self.top,
            bottom_right: self.right,
            bottom_left: self.bottom,
        }
        .interpolate(
            CornerRadius {
                top_left: target.left,
                top_right: target.top,
                bottom_right: target.right,
                bottom_left: target.bottom,
            },
            t,
        );
        Self {
            left: radius.top_left,
            top: radius.top_right,
            right: radius.bottom_right,
            bottom: radius.bottom_left,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GradientStop {
    pub color: Rgba,
    /// 0.0 ..= 1.0.
    pub position: f64,
}

/// Shared cap for parsed/authored gradients (brush specs and theme packs).
pub const MAX_GRADIENT_STOPS: usize = 16;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gradient {
    pub stops: Vec<GradientStop>,
    pub start: (f64, f64),
    pub end: (f64, f64),
}

impl Gradient {
    /// Two-stop vertical gradient, the reference default for materials.
    pub fn vertical(start: Rgba, end: Rgba) -> Self {
        Self {
            stops: vec![
                GradientStop {
                    color: start,
                    position: 0.0,
                },
                GradientStop {
                    color: end,
                    position: 1.0,
                },
            ],
            start: (0.0, 0.0),
            end: (0.0, 1.0),
        }
    }

    pub fn scaled_alpha(self, scale: f64) -> Self {
        Self {
            stops: self
                .stops
                .into_iter()
                .map(|stop| GradientStop {
                    color: stop.color.scaled_alpha(scale),
                    ..stop
                })
                .collect(),
            ..self
        }
    }

    /// The same gradient geometry painted with one flat colour. Used to
    /// cross-fade a solid brush against a gradient without dropping stops.
    pub fn flat_like(color: Rgba, like: &Self) -> Self {
        Self {
            stops: like
                .stops
                .iter()
                .map(|stop| GradientStop {
                    color,
                    position: stop.position,
                })
                .collect(),
            start: like.start,
            end: like.end,
        }
    }

    /// Interpolates stops (colour and position) and endpoints toward `target`.
    ///
    /// Gradients with a different stop count cannot be paired stop by stop;
    /// they swap at the midpoint instead of silently dropping authored stops.
    pub fn interpolate(&self, target: &Self, t: f64) -> Self {
        if self.stops.len() != target.stops.len() {
            return if t < 0.5 {
                self.clone()
            } else {
                target.clone()
            };
        }
        let t = t.clamp(0.0, 1.0);
        let lerp = |a: f64, b: f64| a + (b - a) * t;
        Self {
            stops: self
                .stops
                .iter()
                .zip(&target.stops)
                .map(|(a, b)| GradientStop {
                    color: a.color.lerp(b.color, t),
                    position: lerp(a.position, b.position),
                })
                .collect(),
            start: (
                lerp(self.start.0, target.start.0),
                lerp(self.start.1, target.start.1),
            ),
            end: (
                lerp(self.end.0, target.end.0),
                lerp(self.end.1, target.end.1),
            ),
        }
    }

    #[cfg(test)]
    /// Gradient from stops and a reference/`WidgetPack.Convert` theme angle.
    pub fn angled(stops: Vec<GradientStop>, angle_deg: f64) -> Self {
        let (start, end) = gradient_endpoints(angle_deg);
        Self { stops, start, end }
    }
}

/// The one source of truth for gradient angle → endpoints conversion.
///
/// Theme angle follows `WidgetPack.ParseBrush` / `ThemePropertyEditor.BrushToNode`:
/// `0° = bottom→top`, `90° = left→right`, `180° = top→bottom`.
pub fn gradient_endpoints(angle_deg: f64) -> ((f64, f64), (f64, f64)) {
    let radians = angle_deg.rem_euclid(360.0).to_radians();
    let (sin, cos) = radians.sin_cos();
    (
        (0.5 - sin / 2.0, 0.5 + cos / 2.0),
        (0.5 + sin / 2.0, 0.5 - cos / 2.0),
    )
}

/// Inverse of [`gradient_endpoints`]: the theme angle of a linear gradient
/// expressed by its relative start/end points. Degenerate endpoints (no
/// direction) resolve to `0°`.
pub fn theme_angle_from_endpoints(start: (f64, f64), end: (f64, f64)) -> f64 {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
        return 0.0;
    }
    dx.atan2(-dy).to_degrees().rem_euclid(360.0)
}

/// GPUI brush picker (`0° = left→right`, `90° = top→bottom`) → theme angle.
///
/// The picker and the theme render gradients in different conventions; every
/// save/load boundary must convert through this pair instead of storing the
/// picker angle as a theme angle (or the other way round).
pub fn picker_to_theme_angle(angle_deg: f64) -> f64 {
    (angle_deg + 90.0).rem_euclid(360.0)
}

/// Theme angle → GPUI brush picker angle.
pub fn theme_to_picker_angle(angle_deg: f64) -> f64 {
    (angle_deg - 90.0).rem_euclid(360.0)
}

/// How much of a brush a token role can actually render.
///
/// The theme layer stores complete brushes for every role (solid, linear and
/// radial gradients); this policy only says what the renderers consume. There
/// are exactly two levels, and every consumer is assigned one of them:
///
/// - [`Self::FullGradient`]: every stored stop reaches a gradient-capable
///   renderer (today: the dock's Direct2D Windows logo for `WindowsLogoBrush`,
///   through `themed_windows_logo_stops`). The consumer owns the geometry: the
///   logo keeps its fixed linear diagonal, so a radial brush is linearized and
///   authored endpoints/angle are not applied.
/// - [`Self::RepresentativeColor`]: the consumer paints one RGBA - the first
///   authored stop through `theme::token_rgba`. This covers DirectComposition
///   colour tuples (dock pill/chrome, widget chips), GDI/Direct2D solid fills
///   (menu/flyout/popup chrome), the Settings `UiTheme`/PlainUI bridge and the
///   dock palette aliases. Gradient stops are still kept in the theme data.
///
/// Theme-editor previews are not part of this policy: they paint every stored
/// stop colour as a gradient swatch (plus the linear angle in the picker), but
/// they do not keep radial geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrushSupport {
    /// Every stop reaches a gradient-capable renderer, which owns the geometry
    /// (the Windows logo keeps its fixed linear diagonal).
    FullGradient,
    /// Only one representative colour is rendered (`theme::token_rgba`).
    RepresentativeColor,
}

impl BrushSupport {
    /// Whether this consumer receives every stored stop.
    ///
    /// True for [`Self::FullGradient`]; the consumer still owns the geometry,
    /// so this alone does not promise the authored direction or radial kind.
    pub const fn renders_full_gradient(self) -> bool {
        matches!(self, Self::FullGradient)
    }
}

/// The single policy for which token roles render full gradients.
///
/// `WindowsLogoBrush` is the only role whose complete stop list reaches a
/// gradient-capable renderer today (the dock's Direct2D Windows logo). Every
/// other role is consumed as a representative colour by DirectComposition,
/// GDI or GPUI surfaces, so its gradient renders as its first stop. The theme
/// layer and the theme packs still carry the full brush for those roles: this
/// policy must never be used to discard or rewrite authored gradient data.
pub fn brush_support(key: &str) -> BrushSupport {
    if key.eq_ignore_ascii_case("WindowsLogoBrush") {
        BrushSupport::FullGradient
    } else {
        BrushSupport::RepresentativeColor
    }
}

/// `RadialGradientBrush` (used by `WidgetIsland`) data.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RadialGradient {
    pub stops: Vec<GradientStop>,
    /// Center of the outer circle, in relative 0..1 coordinates.
    pub center: (f64, f64),
    /// Focus point of the gradient, in relative 0..1 coordinates.
    pub origin: (f64, f64),
    pub radius: (f64, f64),
}

impl RadialGradient {
    pub fn new(
        stops: Vec<GradientStop>,
        center: (f64, f64),
        origin: (f64, f64),
        radius: (f64, f64),
    ) -> Self {
        Self {
            stops,
            center,
            origin,
            radius,
        }
    }

    pub fn scaled_alpha(self, scale: f64) -> Self {
        Self {
            stops: self
                .stops
                .into_iter()
                .map(|stop| GradientStop {
                    color: stop.color.scaled_alpha(scale),
                    ..stop
                })
                .collect(),
            ..self
        }
    }

    pub fn with_alpha(self, alpha: u8) -> Self {
        Self {
            stops: self
                .stops
                .into_iter()
                .map(|stop| GradientStop {
                    color: stop.color.with_alpha(alpha),
                    ..stop
                })
                .collect(),
            ..self
        }
    }

    /// The same radial geometry painted with one flat colour, so a solid can
    /// cross-fade against a radial brush without dropping stops.
    pub fn flat_like(color: Rgba, like: &Self) -> Self {
        Self {
            stops: like
                .stops
                .iter()
                .map(|stop| GradientStop {
                    color,
                    position: stop.position,
                })
                .collect(),
            center: like.center,
            origin: like.origin,
            radius: like.radius,
        }
    }

    /// Interpolates stops, center, origin and radius toward `target`.
    /// Different stop counts swap at the midpoint (see [`Gradient::interpolate`]).
    pub fn interpolate(&self, target: &Self, t: f64) -> Self {
        if self.stops.len() != target.stops.len() {
            return if t < 0.5 {
                self.clone()
            } else {
                target.clone()
            };
        }
        let t = t.clamp(0.0, 1.0);
        let pair = |a: (f64, f64), b: (f64, f64)| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        Self {
            stops: self
                .stops
                .iter()
                .zip(&target.stops)
                .map(|(a, b)| GradientStop {
                    color: a.color.lerp(b.color, t),
                    position: a.position + (b.position - a.position) * t,
                })
                .collect(),
            center: pair(self.center, target.center),
            origin: pair(self.origin, target.origin),
            radius: pair(self.radius, target.radius),
        }
    }
}

/// Value of a resolved theme token.
#[derive(Clone, Debug, PartialEq)]
pub enum TokenValue {
    Solid(Rgba),
    Gradient(Gradient),
    RadialGradient(RadialGradient),
    Color(Rgba),
    CornerRadius(CornerRadius),
    Thickness(Thickness),
    Double(f64),
    FontFamily(String),
    Mode(String),
}

impl Default for TokenValue {
    fn default() -> Self {
        Self::Solid(Rgba::new(255, 255, 255, 0))
    }
}

impl TokenValue {
    pub fn kind(&self) -> TokenKind {
        match self {
            Self::Solid(_) | Self::Gradient(_) | Self::RadialGradient(_) => TokenKind::Brush,
            Self::Color(_) => TokenKind::Color,
            Self::CornerRadius(_) => TokenKind::CornerRadius,
            Self::Thickness(_) => TokenKind::Thickness,
            Self::Double(_) => TokenKind::Double,
            Self::FontFamily(_) => TokenKind::FontFamily,
            Self::Mode(_) => TokenKind::Mode,
        }
    }

    pub fn scaled_alpha(self, scale: f64) -> Self {
        match self {
            Self::Solid(c) => Self::Solid(c.scaled_alpha(scale)),
            Self::Gradient(g) => Self::Gradient(g.scaled_alpha(scale)),
            Self::RadialGradient(g) => Self::RadialGradient(g.scaled_alpha(scale)),
            other => other,
        }
    }

    pub fn with_alpha(self, alpha: u8) -> Self {
        match self {
            Self::Solid(c) => Self::Solid(c.with_alpha(alpha)),
            Self::Gradient(g) => Self::Gradient(Gradient {
                stops: g
                    .stops
                    .into_iter()
                    .map(|s| GradientStop {
                        color: s.color.with_alpha(alpha),
                        ..s
                    })
                    .collect(),
                ..g
            }),
            Self::RadialGradient(g) => Self::RadialGradient(g.with_alpha(alpha)),
            other => other,
        }
    }

    /// Full stop list of a gradient brush, or `None` for solid/colour values.
    ///
    /// Consumers that can draw a gradient must use this (or match on the
    /// variant) instead of [`crate::theme::token_rgba`], which only returns a
    /// representative colour.
    pub fn gradient_stops(&self) -> Option<&[GradientStop]> {
        match self {
            Self::Gradient(gradient) => Some(&gradient.stops),
            Self::RadialGradient(gradient) => Some(&gradient.stops),
            _ => None,
        }
    }

    /// True for values that carry paintable colour (and can therefore fade).
    pub fn is_brush(&self) -> bool {
        matches!(
            self,
            Self::Solid(_) | Self::Color(_) | Self::Gradient(_) | Self::RadialGradient(_)
        )
    }

    /// Interpolates one resolved token toward `target` for a theme transition.
    ///
    /// Brushes interpolate colour (including alpha) and gradient stops;
    /// numeric values interpolate; discrete values (`Mode`, `FontFamily`)
    /// swap at the midpoint. A solid fading to a gradient is promoted to a
    /// flat gradient over the gradient's geometry so no stops are lost.
    pub fn interpolate(&self, target: &Self, t: f64) -> Self {
        let t = t.clamp(0.0, 1.0);
        if t <= 0.0 {
            return self.clone();
        }
        if t >= 1.0 {
            return target.clone();
        }
        match (self, target) {
            (Self::Solid(from) | Self::Color(from), Self::Solid(to) | Self::Color(to)) => {
                let color = from.lerp(*to, t);
                if matches!(target, Self::Color(_)) {
                    Self::Color(color)
                } else {
                    Self::Solid(color)
                }
            }
            (Self::Gradient(from), Self::Gradient(to)) => Self::Gradient(from.interpolate(to, t)),
            (Self::RadialGradient(from), Self::RadialGradient(to)) => {
                Self::RadialGradient(from.interpolate(to, t))
            }
            (Self::Solid(from) | Self::Color(from), Self::Gradient(to)) => {
                Self::Gradient(Gradient::flat_like(*from, to).interpolate(to, t))
            }
            (Self::Gradient(from), Self::Solid(to) | Self::Color(to)) => {
                Self::Gradient(from.interpolate(&Gradient::flat_like(*to, from), t))
            }
            (Self::Solid(from) | Self::Color(from), Self::RadialGradient(to)) => {
                Self::RadialGradient(RadialGradient::flat_like(*from, to).interpolate(to, t))
            }
            (Self::RadialGradient(from), Self::Solid(to) | Self::Color(to)) => {
                Self::RadialGradient(from.interpolate(&RadialGradient::flat_like(*to, from), t))
            }
            (Self::CornerRadius(from), Self::CornerRadius(to)) => {
                Self::CornerRadius(from.interpolate(*to, t))
            }
            (Self::Thickness(from), Self::Thickness(to)) => {
                Self::Thickness(from.interpolate(*to, t))
            }
            (Self::Double(from), Self::Double(to)) => {
                let value = from + (to - from) * t;
                if value.is_finite() {
                    Self::Double(value)
                } else {
                    Self::Double(*to)
                }
            }
            _ => {
                if t < 0.5 {
                    self.clone()
                } else {
                    target.clone()
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Brush,
    Color,
    CornerRadius,
    Thickness,
    Double,
    FontFamily,
    Mode,
}

impl TokenKind {
    #[cfg(test)]
    /// Best-effort key-based inference used when a theme pack is loaded without a
    /// resource tree (Rust has no `Application.Current.Resources[key]`).
    pub fn for_key(key: &str) -> Self {
        if let Some(kind) = editor_token_kind(key) {
            return kind;
        }
        let lower = key.to_ascii_lowercase();
        if lower.contains("font") && lower.contains("size") {
            TokenKind::Double
        } else if lower.contains("font") || lower.contains("family") {
            TokenKind::FontFamily
        } else if lower.contains("mode") || lower == "dockbackgroundmode" {
            TokenKind::Mode
        } else if lower.contains("radius") {
            TokenKind::CornerRadius
        } else if lower.contains("thickness") || lower.contains("padding") {
            TokenKind::Thickness
        } else if lower.contains("blur")
            || lower.contains("scale")
            || lower.contains("width")
            || lower.contains("height")
            || lower.contains("size")
            || lower.contains("duration")
            || lower.contains("spacing")
        {
            TokenKind::Double
        } else if lower == "textprimary" || lower == "textsecondary" || lower.ends_with("color") {
            TokenKind::Color
        } else {
            TokenKind::Brush
        }
    }
}

/// A key the reference theme editor (`Views/ThemePropertyEditor.cs`) or a bundled theme pack
/// can legitimately override. Unknown keys must be rejected, not silently accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditorToken {
    pub key: &'static str,
    pub kind: TokenKind,
}

/// Type registry: editor/pack keys with a live consumer. This replaces the reference
/// UI's `Application.Current.Resources[key]` type lookup on the Rust side.
pub static EDITOR_TOKENS: &[EditorToken] = &[
    // ThemePropertyEditor sections.
    EditorToken {
        key: "TextPrimary",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "TextSecondary",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "AccentBrush",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "AccentText",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "StrokeSubtle",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "StrokeFocus",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "SurfaceSelected",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "SurfaceHover",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "SurfacePressed",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "DockBackgroundMode",
        kind: TokenKind::Mode,
    },
    EditorToken {
        key: "DockMaterial",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "DockBorderMaterial",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "DockHighlight",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "DockRadius",
        kind: TokenKind::CornerRadius,
    },
    EditorToken {
        key: "DockInnerRadius",
        kind: TokenKind::CornerRadius,
    },
    EditorToken {
        key: "WidgetCard",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "WidgetCardHover",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "WidgetCardPressed",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "WidgetCardStroke",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "WidgetAccent",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "DockWidgetSurface",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "DockWidgetRadius",
        kind: TokenKind::CornerRadius,
    },
    EditorToken {
        key: "MenuMaterial",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "MenuDivider",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "SurfacePopup",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "PopupRadius",
        kind: TokenKind::CornerRadius,
    },
    EditorToken {
        key: "SettingsBackground",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "SettingsControl",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "SettingsControlHover",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "SettingsSidebarOverlay",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "WindowsLogoBrush",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "WidgetWarning",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "ControlRadius",
        kind: TokenKind::CornerRadius,
    },
    // Advanced editor tokens and keys shipped by the bundled theme packs.
    EditorToken {
        key: "DockSheenRadius",
        kind: TokenKind::CornerRadius,
    },
    EditorToken {
        key: "DockWidgetActionRadius",
        kind: TokenKind::CornerRadius,
    },
    EditorToken {
        key: "IndicatorBrush",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "IndicatorForegroundBrush",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "MenuStroke",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "SurfaceDanger",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "WidgetBlue",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "WidgetFieldRadius",
        kind: TokenKind::CornerRadius,
    },
    EditorToken {
        key: "WidgetIsland",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "WidgetIslandStroke",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "WidgetQuickActionRadius",
        kind: TokenKind::CornerRadius,
    },
    EditorToken {
        key: "WidgetRadius",
        kind: TokenKind::CornerRadius,
    },
    EditorToken {
        key: "WidgetSelectedFill",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "WidgetSelectedForeground",
        kind: TokenKind::Brush,
    },
    EditorToken {
        key: "WidgetSelectedStroke",
        kind: TokenKind::Brush,
    },
];

/// Exact (case-insensitive) type lookup for an editable theme token.
pub fn editor_token_kind(key: &str) -> Option<TokenKind> {
    EDITOR_TOKENS
        .iter()
        .find(|token| token.key.eq_ignore_ascii_case(key))
        .map(|token| token.kind)
}

/// Canonical registered spelling of `key`, or `None` when it is not a registered
/// editor token.
///
/// Token lookup is case-insensitive but the resolved map is case-sensitive, so
/// every producer must store the canonical spelling instead of the authored one.
pub fn canonical_editor_key(key: &str) -> Option<&'static str> {
    EDITOR_TOKENS
        .iter()
        .find(|token| token.key.eq_ignore_ascii_case(key))
        .map(|token| token.key)
}

/// Number of registered editor tokens.
pub const fn editor_token_count() -> usize {
    EDITOR_TOKENS.len()
}

pub type TokenMap = BTreeMap<String, TokenValue>;

#[cfg(test)]
/// Resolves a token from a layered map: base palette, then Windows accent, then theme pack.
pub fn resolve_layered<'a>(layers: &[&'a TokenMap], key: &str) -> Option<&'a TokenValue> {
    layers.iter().rev().find_map(|layer| layer.get(key))
}

#[cfg(test)]
mod tests;
