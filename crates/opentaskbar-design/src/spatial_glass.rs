//! Shared production Clear Crystal Spatial Glass engine (`Windows.UI.Composition`).
//!
//! Renders a zero-side-effect, GPU-composited optical glass capsule underneath an existing
//! `IDCompositionDevice` (`topmost = true`) target on the same `WS_EX_NOREDIRECTIONBITMAP`
//! HWND via `CreateDesktopWindowTarget(hwnd, false)`:
//! - Live `HostBackdropBrush` -> `GaussianBlur` -> `Saturation` -> neutral Clear Crystal tint
//! - Unified Screen-blended 1.35 px cursor-reactive `SceneLightingEffect` edge glint
//!   (unlit rim pixels contribute `(0,0,0)` so bright wallpapers never show a dark outline)
//! - Crisp static 1 px top-left architectural glass cut + subtle top sheen
//! - Dual-depth soft GPU `DropShadow` (wide lift + close contact)
//! - Strictly hidden whenever the surface background mode is not `SurfaceBackground::Glass`,
//!   including `SurfaceBackground::TrueBlack` (an opaque black OLED-care fill).
#![allow(
    clippy::borrow_as_ptr,
    clippy::inline_always,
    clippy::ref_as_ptr,
    clippy::undocumented_unsafe_blocks
)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::struct_excessive_bools)]

use opentaskbar_core::settings::{
    DEFAULT_GLASS_READABILITY, DockGlassMaterial, DockSettings, GlassRimStyle, SurfaceBackground,
    clear_crystal_tint_alpha,
};

use super::theme::background_for_opacity;

mod frosted;
mod optics;
pub use frosted::{FrostedBody, FrostedSurface};
pub use optics::ClearOptics;

/// Single decision point for whether the glass host draws for a surface: the
/// host is active exactly when the effective background (the same
/// `background_for_opacity` result the theme material layer uses) is `Glass`.
/// Full opacity therefore yields the `Solid` semantics with no host tint.
#[must_use]
pub fn glass_host_enabled(background: SurfaceBackground, opacity: f64) -> bool {
    background_for_opacity(background, opacity) == SurfaceBackground::Glass
}

fn glass_radius_px(radius: f32, width: f32, height: f32) -> f32 {
    radius.round().max(0.0).min(width * 0.5).min(height * 0.5)
}

#[cfg(any(windows, test))]
fn glass_body_weights(config: SpatialGlassConfig, transparency_enabled: bool) -> (f32, f32) {
    let raw = config.tint_alpha.clamp(0.0, 0.85);
    let opacity = (raw / clear_crystal_tint_alpha(1.0, config.is_dark)).min(1.0);
    let light_lift = if config.is_dark { 0.0 } else { 0.08 };
    let airy = opacity.min(0.24) + light_lift;
    let rich = match (config.is_dark, config.tint_rgb.is_some()) {
        (true, false) => (0.32 + raw * 0.90).clamp(0.28, 0.72),
        (false, false) => (0.42 + raw * 0.75).clamp(0.40, 0.78),
        (true, true) => (0.48 + raw * 0.85).clamp(0.42, 0.82),
        (false, true) => (0.52 + raw * 0.72).clamp(0.48, 0.84),
    };
    // Fade into the established contrast curve between the clear presets and DockLike.
    let t = ((opacity - 0.24) / (0.65 - 0.24)).clamp(0.0, 1.0);
    let blend = t * t * (3.0 - 2.0 * t);
    let tint = if transparency_enabled {
        airy + (rich - airy) * blend
    } else if config.is_dark && config.tint_rgb.is_none() {
        // DWM can supply solid black when Windows transparency is off. Keep
        // enough of the neutral tint for the smoked-glass color to be visible.
        rich.max(0.72)
    } else {
        rich
    };
    (1.0 - tint, tint)
}

/// The part of the glass configuration baked into the effect graph. A change
/// here needs a new `CompositionEffectFactory`; the tint and point-light
/// colours are paint-only and are updated on the existing brushes instead.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq)]
struct EffectGraphKey {
    blur_sigma: u32,
    saturation: u32,
    readability: u32,
    is_dark: bool,
    tint_has_rgb: bool,
    body_weights: (u32, u32),
    clear: bool,
    refracts: bool,
    /// Layer weight, plain opacity and live state of a frosted body.
    frosted: Option<(u32, u32, bool)>,
}

#[cfg(any(windows, test))]
fn effect_graph_key(config: SpatialGlassConfig, transparency_enabled: bool) -> EffectGraphKey {
    let (c2, c3) = glass_body_weights(config, transparency_enabled);
    EffectGraphKey {
        blur_sigma: config.blur_sigma.to_bits(),
        saturation: config.saturation.to_bits(),
        readability: config.readability.to_bits(),
        is_dark: config.is_dark,
        tint_has_rgb: config.tint_rgb.is_some(),
        body_weights: (c2.to_bits(), c3.to_bits()),
        clear: config.optics.is_some(),
        refracts: config.optics.is_some_and(|optics| optics.refracts()),
        frosted: config
            .frosted
            .map(|body| (body.scrim.to_bits(), body.plain.to_bits(), body.live)),
    }
}

/// Arithmetic-composite weights `(c1, c2, c3, c4)` that reshape the blurred backdrop,
/// fed to both inputs, as `c1*x*x + (c2 + c3)*x + c4` per channel so it cannot wash out the
/// glass text. Dark glass uses `x - k*x*x`: slope 1 at black, so dark and mid wallpaper tones
/// barely move while white drops to `1 - k`. Light glass mirrors it as `x + k*(1-x)^2`,
/// lifting dark backdrops while white stays white. `None` when the limit is off.
///
/// Built from effects Windows.UI.Composition accepts (it rejects table transfer), and kept
/// quadratic because a power curve also darkens every mid tone.
fn readability_curve(readability: f32, is_dark: bool) -> Option<(f32, f32, f32, f32)> {
    let strength = if readability.is_finite() {
        readability.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if strength <= 0.0 {
        return None;
    }
    // k <= 0.5 keeps the curve monotonic up to white.
    let k = 0.5 * strength;
    Some(if is_dark {
        (-k, 1.0, 0.0, 0.0)
    } else {
        let linear = (1.0 - 2.0 * k) / 2.0;
        (k, linear, linear, k)
    })
}

#[cfg(test)]
#[test]
fn readability_dims_bright_backdrops_and_keeps_dark_and_mid_tones() {
    let apply = |(c1, c2, c3, c4): (f32, f32, f32, f32), x: f32| c1 * x * x + (c2 + c3) * x + c4;
    assert!(readability_curve(0.0, true).is_none());
    assert!(readability_curve(f32::NAN, false).is_none());
    for strength in [0.25, 0.5, 1.0] {
        let dark = readability_curve(strength, true).expect("dark curve");
        let light = readability_curve(strength, false).expect("light curve");
        // Dark glass: black stays black, white is held at the ceiling.
        assert!(apply(dark, 0.0).abs() < 1e-6);
        assert!((apply(dark, 1.0) - (1.0 - 0.5 * strength)).abs() < 1e-6);
        // Light glass: white stays white, black is lifted; its alpha weights sum to one.
        assert!((apply(light, 1.0) - 1.0).abs() < 1e-6);
        assert!((apply(light, 0.0) - 0.5 * strength).abs() < 1e-6);
        assert!((light.0 + light.1 + light.2 + light.3 - 1.0).abs() < 1e-6);
        // Monotonic, so the backdrop keeps its shapes.
        for step in 0..16 {
            let (x0, x1) = (step as f32 / 16.0, (step + 1) as f32 / 16.0);
            assert!(apply(dark, x1) > apply(dark, x0));
            assert!(apply(light, x1) > apply(light, x0));
        }
    }
    // At the default, a dark wallpaper tone barely moves and a mid tone stays close.
    let default = readability_curve(0.5, true).expect("default curve");
    assert!((apply(default, 0.15) - 0.15).abs() < 0.01);
    assert!(apply(default, 0.5) > 0.43);
    // A stronger limit dims white further.
    let white = |s| apply(readability_curve(s, true).expect("curve"), 1.0);
    assert!(white(1.0) < white(0.5) && white(0.5) < white(0.25));
}

#[cfg(test)]
#[test]
fn clear_presets_use_airy_tint_and_rich_surfaces_retain_contrast() {
    for dark in [true, false] {
        for tint in [None, Some((65, 93, 124))] {
            let weights_at = |opacity| {
                let config =
                    SpatialGlassConfig::default_glass(dark, opacity).with_theme_tint(tint, None);
                let (blur, body) = glass_body_weights(config, true);
                assert_eq!(blur + body, 1.0);
                body
            };
            for opacity in [0.14, 0.20, 0.22, 0.24] {
                let expected = opacity as f32 + if dark { 0.0 } else { 0.08 };
                assert!((weights_at(opacity) - expected).abs() < 0.000_01);
            }
            let mut previous = weights_at(0.24);
            for percent in 25..=65 {
                let body = weights_at(f64::from(percent) / 100.0);
                assert!(body > previous);
                previous = body;
            }
            for opacity in [0.65, 0.76, 0.90] {
                let raw = clear_crystal_tint_alpha(opacity, dark);
                let expected = match (dark, tint.is_some()) {
                    (true, false) => 0.32 + raw * 0.90,
                    (false, false) => 0.42 + raw * 0.75,
                    (true, true) => 0.48 + raw * 0.85,
                    (false, true) => 0.52 + raw * 0.72,
                };
                assert!((weights_at(opacity) - expected).abs() < 0.000_01);
            }
        }
    }
}

#[cfg(test)]
#[test]
fn dark_glass_keeps_its_smoked_tint_with_system_transparency_off() {
    let config = SpatialGlassConfig::default_glass(true, 0.14);
    let (blur, tint) = glass_body_weights(config, false);
    assert_eq!(blur + tint, 1.0);
    assert_eq!(tint, 0.72);
    assert!(
        !SpatialGlassConfig::from_settings(
            &DockSettings::default(),
            SurfaceBackground::TrueBlack,
            0.14,
            true,
            false,
        )
        .enabled
    );
}

#[cfg(test)]
#[test]
fn only_graph_inputs_invalidate_the_glass_effect() {
    let base = SpatialGlassConfig::default_glass(true, 0.4);
    let tinted = base.with_theme_tint(Some((10, 20, 30)), Some((200, 100, 50)));
    let retinted = base.with_theme_tint(Some((40, 50, 60)), Some((10, 20, 30)));
    assert_eq!(
        effect_graph_key(tinted, true),
        effect_graph_key(retinted, true),
        "tint and rim colour values are paint-only"
    );
    assert_ne!(
        effect_graph_key(base, true),
        effect_graph_key(tinted, true),
        "introducing a tint changes the composite weights"
    );
    let mut alpha = tinted;
    alpha.tint_alpha += 0.01;
    assert_ne!(
        effect_graph_key(tinted, true),
        effect_graph_key(alpha, true)
    );
    let mut blur = tinted;
    blur.blur_sigma += 1.0;
    assert_ne!(effect_graph_key(tinted, true), effect_graph_key(blur, true));
    let mut light = tinted;
    light.is_dark = false;
    assert_ne!(
        effect_graph_key(tinted, true),
        effect_graph_key(light, true)
    );
    assert_ne!(
        effect_graph_key(tinted, true),
        effect_graph_key(tinted, false),
        "system transparency changes the composite weights"
    );
}

/// Explicit `_px` unit suffixes prevent DIP/physical-pixel mixups at geometry boundaries.
#[allow(clippy::struct_field_names)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlassRect {
    pub x_px: f32,
    pub y_px: f32,
    pub w_px: f32,
    pub h_px: f32,
    pub radius_px: f32,
}

/// Immutable optical configuration for one Clear Crystal glass surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialGlassConfig {
    pub enabled: bool,
    pub is_dark: bool,
    pub blur_sigma: f32,
    pub saturation: f32,
    pub tint_alpha: f32,
    pub edge_glow: f32,
    pub pointer_light: bool,
    /// When true (Dynamic Island), top corners are square/flush at `y = 0` while bottom
    /// corners are rounded with `radius_px`.
    pub top_flush: bool,
    /// Optional theme-pack glass body tint (`None` keeps Clear Crystal neutral slate).
    pub tint_rgb: Option<crate::Rgb>,
    /// Optional theme-pack rim & cursor-light accent (`None` keeps pure specular white).
    pub rim_rgb: Option<crate::Rgb>,
    pub rim_style: GlassRimStyle,
    pub noise: f32,
    /// Strength of the backdrop brightness limit (`0.0` = off); see `readability_curve`.
    pub readability: f32,
    /// Clear refracting look (`None` = the original tinted glass).
    pub optics: Option<ClearOptics>,
    /// Colourless frosted body of menus and Settings (`None` = the original tinted glass).
    pub frosted: Option<FrostedBody>,
}

impl SpatialGlassConfig {
    /// Default Clear Crystal configuration for call sites without `DockSettings`.
    pub fn default_glass(is_dark: bool, surface_opacity: f64) -> Self {
        Self {
            enabled: glass_host_enabled(SurfaceBackground::Glass, surface_opacity),
            is_dark,
            blur_sigma: 9.0,
            saturation: 1.32,
            tint_alpha: clear_crystal_tint_alpha(surface_opacity, is_dark),
            edge_glow: 0.88,
            pointer_light: true,
            top_flush: false,
            tint_rgb: None,
            rim_rgb: None,
            rim_style: GlassRimStyle::Sheen,
            noise: 0.0,
            readability: DEFAULT_GLASS_READABILITY as f32,
            optics: None,
            frosted: None,
        }
    }

    /// Disabled glass configuration for Solid / None / TrueBlack modes.
    pub fn disabled(is_dark: bool) -> Self {
        Self {
            enabled: false,
            is_dark,
            blur_sigma: 9.0,
            saturation: 1.32,
            tint_alpha: 0.0,
            edge_glow: 0.0,
            pointer_light: false,
            top_flush: false,
            tint_rgb: None,
            rim_rgb: None,
            rim_style: GlassRimStyle::Sheen,
            noise: 0.0,
            readability: 0.0,
            optics: None,
            frosted: None,
        }
    }

    /// Builds a validated Clear Crystal configuration for a specific surface mode and opacity.
    pub fn from_settings(
        settings: &DockSettings,
        background: SurfaceBackground,
        surface_opacity: f64,
        is_dark: bool,
        top_flush: bool,
    ) -> Self {
        let enabled = glass_host_enabled(background, surface_opacity);
        let blur_sigma = if settings.glass_blur_sigma.is_finite() {
            settings.glass_blur_sigma.clamp(0.0, 36.0) as f32
        } else {
            9.0
        };
        let saturation = if settings.glass_saturation.is_finite() {
            settings.glass_saturation.clamp(0.8, 2.0) as f32
        } else {
            1.32
        };
        let mut edge_glow = if settings.glass_edge_glow.is_finite() {
            settings.glass_edge_glow.clamp(0.0, 1.0) as f32
        } else {
            0.88
        };
        let mut pointer_light = settings.glass_pointer_light;
        // OLED glow reduction removes both the 1 px optical rim and the cursor-tracking
        // point light while leaving the rest of the Clear Crystal glass effect intact.
        if settings.oled_reduce_glow_enabled {
            edge_glow = 0.0;
            pointer_light = false;
        }
        Self {
            enabled,
            is_dark,
            blur_sigma,
            saturation,
            tint_alpha: clear_crystal_tint_alpha(surface_opacity, is_dark),
            edge_glow,
            pointer_light,
            top_flush,
            tint_rgb: None,
            rim_rgb: None,
            rim_style: settings.glass_rim_style,
            noise: if settings.glass_noise.is_finite() {
                settings.glass_noise.clamp(0.0, 1.0) as f32
            } else {
                0.0
            },
            readability: if settings.glass_readability.is_finite() {
                settings.glass_readability.clamp(0.0, 1.0) as f32
            } else {
                DEFAULT_GLASS_READABILITY as f32
            },
            optics: None,
            frosted: None,
        }
    }

    /// Applies optional theme-pack glass body and rim tints when glass is enabled.
    /// Disabled modes (`Solid`, `None`, `TrueBlack`) ignore any theme tint.
    pub fn with_theme_tint(
        mut self,
        tint_rgb: Option<crate::Rgb>,
        rim_rgb: Option<crate::Rgb>,
    ) -> Self {
        if self.enabled {
            self.tint_rgb = tint_rgb;
            self.rim_rgb = rim_rgb;
        }
        self
    }

    /// Switches an enabled glass surface to one of the clear dock looks.
    ///
    /// They show the backdrop as it is: no tint, saturation, brightness limit or
    /// grain, and no pointer light. The edge light strength, the `None` rim and OLED
    /// glow reduction still apply. `Original` leaves the configuration untouched.
    #[must_use]
    pub fn with_dock_material(self, material: DockGlassMaterial) -> Self {
        match ClearOptics::for_material(material) {
            Some(optics) if self.enabled && !self.top_flush => Self {
                blur_sigma: optics.blur_sigma,
                saturation: 1.0,
                tint_alpha: 0.0,
                pointer_light: false,
                tint_rgb: None,
                rim_rgb: None,
                noise: 0.0,
                readability: 0.0,
                optics: Some(optics),
                ..self
            },
            _ => self,
        }
    }

    /// Keeps a clear look colourless when the system does not hand out the live backdrop.
    ///
    /// The backdrop brush is then solid black, so nothing may sample it: no refraction and
    /// no frost. The empty body and the rim light remain. Other glass is untouched.
    #[must_use]
    pub fn without_live_backdrop(mut self) -> Self {
        if let Some(optics) = &mut self.optics {
            optics.depth = 0.0;
            optics.blur_sigma = 0.0;
            self.blur_sigma = 0.0;
        }
        self
    }

    /// True when the dual GPU drop shadows should be rendered under the glass body.
    /// Top-flush surfaces (Dynamic Island) disable shadows so no dark halo bleeds into
    /// transparent bottom corner cutouts. Clear looks have no body to hide them and
    /// draw their own outer-only shadow instead. Frosted bodies fill their window, so
    /// the shadow would be clipped away and only cost a GPU pass.
    pub const fn shadows_visible(&self) -> bool {
        self.enabled && !self.top_flush && self.optics.is_none() && self.frosted.is_none()
    }
}

#[cfg(windows)]
mod imp {
    mod refraction;

    use std::cell::{Cell, RefCell};
    use std::mem::size_of;
    use std::sync::{Mutex, OnceLock};

    use windows::Foundation::{IPropertyValue, PropertyValue, Size};
    use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
    use windows::Graphics::Effects::{
        IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl,
    };
    use windows::System::DispatcherQueueController;
    use windows::UI::Color;
    use windows::UI::Composition::Desktop::DesktopWindowTarget;
    use windows::UI::Composition::Effects::{
        SceneLightingEffect, SceneLightingEffectReflectanceModel,
    };
    use windows::UI::Composition::{
        CompositionBackdropBrush, CompositionBrush, CompositionColorBrush,
        CompositionDrawingSurface, CompositionEffectBrush, CompositionEffectFactory,
        CompositionEffectSourceParameter, CompositionGeometricClip, CompositionGraphicsDevice,
        CompositionRoundedRectangleGeometry, CompositionStretch, CompositionSurfaceBrush,
        Compositor, ContainerVisual, DropShadow, PointLight, SpriteVisual,
    };
    use windows::Win32::Foundation::{HWND as WinHwnd, POINT as WinPoint};
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP,
        D2D1_PIXEL_FORMAT,
    };
    use windows::Win32::Graphics::Direct2D::{
        CLSID_D2D1ArithmeticComposite, CLSID_D2D1ColorMatrix, CLSID_D2D1GaussianBlur,
        CLSID_D2D1Saturation, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_BITMAP_PROPERTIES,
        D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
        D2D1_COLOR_SPACE_SRGB, D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_MULTI_THREADED,
        D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT, D2D1CreateFactory, ID2D1Device,
        ID2D1DeviceContext, ID2D1Factory1, ID2D1RenderTarget,
    };
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_11_1,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    use windows::Win32::System::WinRT::Composition::{
        ICompositionDrawingSurfaceInterop, ICompositorDesktopInterop, ICompositorInterop,
    };
    use windows::Win32::System::WinRT::Graphics::Direct2D::{
        GRAPHICS_EFFECT_PROPERTY_MAPPING, GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
        IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
    };
    use windows::Win32::System::WinRT::{
        CreateDispatcherQueueController, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
        DispatcherQueueOptions,
    };
    use windows::core::{GUID, HSTRING, Interface, PCWSTR, Result as WinResult, implement};
    use windows_numerics::{Vector2, Vector3};

    use self::refraction::{Placement, RefractionLayer};
    use super::{
        FrostedBody, GlassRect, GlassRimStyle, SpatialGlassConfig, glass_body_weights,
        readability_curve,
    };

    // One DispatcherQueueController per UI thread (Windows rejects creating a second one on
    // the same thread, so multi-monitor docks + Dynamic Islands reuse the thread-local instance).
    thread_local! {
        static THREAD_DISPATCHER: RefCell<Option<DispatcherQueueController>> = const { RefCell::new(None) };
    }

    struct RenderingResources {
        // Declared in reverse dependency order so Direct2D releases before Direct3D.
        d2d: ID2D1Device,
        factory: ID2D1Factory1,
        d3d: ID3D11Device,
    }

    static RENDERING_RESOURCES: OnceLock<Mutex<Option<RenderingResources>>> = OnceLock::new();
    /// Bumped whenever the shared device pair is replaced, so engines and
    /// caches built from an older device can be identified as stale.
    static GRAPHICS_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn create_d3d11_device() -> WinResult<ID3D11Device> {
        let levels = [
            D3D_FEATURE_LEVEL_11_1,
            D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_10_1,
        ];
        let mut device = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                windows::Win32::Foundation::HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
        }
        device.ok_or_else(|| windows::Win32::Foundation::E_FAIL.into())
    }

    /// Validates the shared device pair and recreates both when the device was
    /// removed (or never created). The caller's guard stays held across
    /// creation so concurrent hosts cannot publish two generations.
    fn ensure_rendering_resources(guard: &mut Option<RenderingResources>) -> WinResult<()> {
        if let Some(resources) = guard.as_ref()
            && unsafe { resources.d3d.GetDeviceRemovedReason() }.is_ok()
        {
            return Ok(());
        }
        // Keep the D3D and D2D devices from the same generation. A new host must
        // never inherit the removed device from a previous graphics session.
        *guard = None;
        let d3d = create_d3d11_device()?;
        let factory: ID2D1Factory1 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)? };
        let dxgi_device: IDXGIDevice = d3d.cast()?;
        let d2d = unsafe { factory.CreateDevice(&dxgi_device)? };
        *guard = Some(RenderingResources { d2d, factory, d3d });
        GRAPHICS_GENERATION.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        Ok(())
    }

    /// Returns the D3D11 device shared with the process-wide D2D resources.
    /// Exposed for DirectComposition surfaces that need the same device generation.
    pub fn shared_d3d11_device() -> WinResult<ID3D11Device> {
        let slot = RENDERING_RESOURCES.get_or_init(|| Mutex::new(None));
        let mut guard = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ensure_rendering_resources(&mut guard)?;
        guard
            .as_ref()
            .map(|resources| resources.d3d.clone())
            .ok_or_else(|| windows::Win32::Foundation::E_FAIL.into())
    }

    /// Returns the process-wide multithreaded Direct2D factory and device.
    // The guard must stay held across device/factory creation so concurrent hosts
    // cannot publish two different generations of the same D3D/D2D pair.
    #[allow(clippy::significant_drop_tightening)]
    pub fn shared_d2d_resources() -> WinResult<(ID2D1Factory1, ID2D1Device)> {
        let resource_slot = RENDERING_RESOURCES.get_or_init(|| Mutex::new(None));
        let mut resource_guard = resource_slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ensure_rendering_resources(&mut resource_guard)?;
        let resources = resource_guard
            .as_ref()
            .ok_or(windows::Win32::Foundation::E_FAIL)?;
        Ok((resources.factory.clone(), resources.d2d.clone()))
    }

    /// Current shared graphics generation. It changes only when the device
    /// pair is recreated, so an engine can detect that its device is stale.
    pub fn graphics_generation() -> u64 {
        GRAPHICS_GENERATION.load(std::sync::atomic::Ordering::Acquire)
    }

    fn ensure_dispatcher_queue() -> WinResult<()> {
        THREAD_DISPATCHER.with(|slot| {
            let mut guard = slot.borrow_mut();
            if guard.is_some() {
                return Ok(());
            }
            let options = DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_STA,
            };
            let controller = unsafe { CreateDispatcherQueueController(options)? };
            *guard = Some(controller);
            Ok(())
        })
    }

    /// Releases the calling thread's WinRT `DispatcherQueueController` before
    /// `CoUninitialize()` / `LdrShutdownProcess`. Call only after every
    /// `SpatialGlassHost` on this thread has already been dropped.
    pub fn release_thread_resources() {
        THREAD_DISPATCHER.with(|slot| {
            if let Ok(mut guard) = slot.try_borrow_mut() {
                *guard = None;
            }
        });
    }

    /// Releases the process-wide shared D3D11/D2D devices once all composition
    /// hosts have been destroyed during process shutdown.
    pub fn release_shared_resources() {
        if let Some(slot) = RENDERING_RESOURCES.get() {
            let mut guard = slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *guard = None;
        }
    }

    #[cfg(test)]
    pub(super) fn ensure_dispatcher_queue_for_test() -> bool {
        ensure_dispatcher_queue().is_ok()
    }

    /// Builds the refraction layer on a windowless compositor and returns the band
    /// counts for the first size, a longer bar and a transposed bar.
    #[cfg(test)]
    pub(super) fn build_refraction_for_test(optics: super::ClearOptics) -> WinResult<[usize; 3]> {
        ensure_dispatcher_queue()?;
        let compositor = Compositor::new()?;
        let _compositor_guard = guard_close!(compositor);
        let backdrop = compositor.CreateHostBackdropBrush()?;
        let factory = refraction::lens_factory(&compositor, optics.blur_sigma)?;
        if optics.blur_sigma > 0.0 {
            refraction::frost_factory(&compositor, optics.blur_sigma)?.CreateBrush()?;
        }
        let root = compositor.CreateContainerVisual()?;
        let body = compositor.CreateSpriteVisual()?;
        root.Children()?.InsertAtTop(&body)?;
        let shadow = compositor.CreateDropShadow()?;
        let mut layer = RefractionLayer::new(&compositor, &body, [&shadow, &shadow])?;
        let mut counts = [0; 3];
        for (count, (w_px, h_px)) in
            counts
                .iter_mut()
                .zip([(692.0, 56.0), (900.0, 56.0), (56.0, 692.0)])
        {
            let place = Placement::new(GlassRect {
                x_px: 20.0,
                y_px: 20.0,
                w_px,
                h_px,
                radius_px: 24.0,
            })
            .expect("valid rect");
            layer.sync(
                &compositor,
                Some((&factory, &backdrop)),
                optics,
                (place, None),
                1.0,
            )?;
            *count = layer.band_count();
        }
        assert_eq!(root.Children()?.Count()?, 2);
        drop(layer);
        assert_eq!(root.Children()?.Count()?, 1, "the layer must detach itself");
        Ok(counts)
    }

    #[cfg(test)]
    pub(super) fn has_thread_dispatcher_for_test() -> bool {
        THREAD_DISPATCHER.with(|slot| slot.borrow().is_some())
    }

    fn rgba_f(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: f32::from(r) / 255.0,
            g: f32::from(g) / 255.0,
            b: f32::from(b) / 255.0,
            a: a.clamp(0.0, 1.0),
        }
    }

    fn ui_color(a: u8, r: u8, g: u8, b: u8) -> Color {
        Color {
            A: a,
            R: r,
            G: g,
            B: b,
        }
    }

    fn blend_with_white(rgb: crate::Rgb, tint_weight: f32) -> (u8, u8, u8) {
        let w = tint_weight.clamp(0.0, 1.0);
        let inv = 1.0 - w;
        let mix =
            |c: u8| -> u8 { (f32::from(c) * w + 255.0 * inv).round().clamp(0.0, 255.0) as u8 };
        (mix(rgb.0), mix(rgb.1), mix(rgb.2))
    }

    fn tint_color(config: SpatialGlassConfig) -> Color {
        if let Some(body) = config.frosted {
            let (r, g, b) = FrostedBody::layer_rgb(config.is_dark);
            let alpha = if body.live { 1.0 } else { body.plain };
            return ui_color((alpha * 255.0).round() as u8, r, g, b);
        }
        if let Some((r, g, b)) = config.tint_rgb {
            ui_color(255, r, g, b)
        } else if config.is_dark {
            ui_color(255, 18, 22, 30)
        } else {
            ui_color(255, 246, 248, 252)
        }
    }

    fn point_light_color(config: SpatialGlassConfig) -> Color {
        if !config.pointer_light {
            return ui_color(0, 0, 0, 0);
        }
        if let Some(rim) = config.rim_rgb {
            let (r, g, b) = blend_with_white(rim, 0.40);
            ui_color(255, r, g, b)
        } else {
            ui_color(255, 255, 255, 255)
        }
    }

    // ---- Pure-Rust Direct2D -> Windows.UI.Composition Effect Wrappers ----

    #[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
    struct GaussianBlurEffect {
        name: RefCell<HSTRING>,
        blur_sigma: f32,
        source: IGraphicsEffectSource,
    }

    impl IGraphicsEffectSource_Impl for GaussianBlurEffect_Impl {}

    impl IGraphicsEffect_Impl for GaussianBlurEffect_Impl {
        fn Name(&self) -> WinResult<HSTRING> {
            Ok(self.name.borrow().clone())
        }
        fn SetName(&self, name: &HSTRING) -> WinResult<()> {
            *self.name.borrow_mut() = name.clone();
            Ok(())
        }
    }

    impl IGraphicsEffectD2D1Interop_Impl for GaussianBlurEffect_Impl {
        fn GetEffectId(&self) -> WinResult<GUID> {
            Ok(CLSID_D2D1GaussianBlur)
        }
        fn GetNamedPropertyMapping(
            &self,
            name: &PCWSTR,
            index: *mut u32,
            mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
        ) -> WinResult<()> {
            let s = unsafe { name.to_string().unwrap_or_default() };
            if s.eq_ignore_ascii_case("BlurAmount") || s.eq_ignore_ascii_case("StandardDeviation") {
                unsafe {
                    *index = 0;
                    *mapping = GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT;
                }
                Ok(())
            } else {
                Err(windows::Win32::Foundation::E_INVALIDARG.into())
            }
        }
        fn GetPropertyCount(&self) -> WinResult<u32> {
            Ok(3)
        }
        fn GetProperty(&self, index: u32) -> WinResult<IPropertyValue> {
            match index {
                0 => PropertyValue::CreateSingle(self.blur_sigma)?.cast(),
                1 => PropertyValue::CreateUInt32(1)?.cast(),
                2 => PropertyValue::CreateUInt32(1)?.cast(),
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

    #[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
    struct SaturationEffect {
        name: RefCell<HSTRING>,
        saturation: f32,
        source: IGraphicsEffectSource,
    }

    impl IGraphicsEffectSource_Impl for SaturationEffect_Impl {}

    impl IGraphicsEffect_Impl for SaturationEffect_Impl {
        fn Name(&self) -> WinResult<HSTRING> {
            Ok(self.name.borrow().clone())
        }
        fn SetName(&self, name: &HSTRING) -> WinResult<()> {
            *self.name.borrow_mut() = name.clone();
            Ok(())
        }
    }

    impl IGraphicsEffectD2D1Interop_Impl for SaturationEffect_Impl {
        fn GetEffectId(&self) -> WinResult<GUID> {
            Ok(CLSID_D2D1Saturation)
        }
        fn GetNamedPropertyMapping(
            &self,
            name: &PCWSTR,
            index: *mut u32,
            mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
        ) -> WinResult<()> {
            let s = unsafe { name.to_string().unwrap_or_default() };
            if s.eq_ignore_ascii_case("Saturation") {
                unsafe {
                    *index = 0;
                    *mapping = GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT;
                }
                Ok(())
            } else {
                Err(windows::Win32::Foundation::E_INVALIDARG.into())
            }
        }
        fn GetPropertyCount(&self) -> WinResult<u32> {
            Ok(1)
        }
        fn GetProperty(&self, index: u32) -> WinResult<IPropertyValue> {
            match index {
                0 => PropertyValue::CreateSingle(self.saturation)?.cast(),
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

    /// Color matrix that keeps the color channels as they are and makes the result opaque.
    /// Straight alpha mode skips the un-premultiply step, so the reshaped backdrop's color
    /// survives while the alpha the arithmetic composite lowered goes back to one.
    #[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
    struct OpaqueAlphaEffect {
        source: IGraphicsEffectSource,
    }

    impl IGraphicsEffectSource_Impl for OpaqueAlphaEffect_Impl {}

    impl IGraphicsEffect_Impl for OpaqueAlphaEffect_Impl {
        fn Name(&self) -> WinResult<HSTRING> {
            Ok(HSTRING::from("ReadabilityOpaque"))
        }
        fn SetName(&self, _name: &HSTRING) -> WinResult<()> {
            Ok(())
        }
    }

    impl IGraphicsEffectD2D1Interop_Impl for OpaqueAlphaEffect_Impl {
        fn GetEffectId(&self) -> WinResult<GUID> {
            Ok(CLSID_D2D1ColorMatrix)
        }
        fn GetNamedPropertyMapping(
            &self,
            _name: &PCWSTR,
            _index: *mut u32,
            _mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
        ) -> WinResult<()> {
            Err(windows::Win32::Foundation::E_INVALIDARG.into())
        }
        fn GetPropertyCount(&self) -> WinResult<u32> {
            Ok(3)
        }
        fn GetProperty(&self, index: u32) -> WinResult<IPropertyValue> {
            // Rows: input red, green, blue, alpha, offset; columns: output red, green, blue,
            // alpha. Alpha mode 2 = D2D1_COLORMATRIX_ALPHA_MODE_STRAIGHT.
            match index {
                0 => PropertyValue::CreateSingleArray(&[
                    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0,
                    0.0, 0.0, 0.0, 1.0,
                ])?
                .cast(),
                1 => PropertyValue::CreateUInt32(2)?.cast(),
                2 => PropertyValue::CreateBoolean(true)?.cast(),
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

    #[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
    struct ArithmeticCompositeEffect {
        name: RefCell<HSTRING>,
        c1: f32,
        c2: f32,
        c3: f32,
        c4: f32,
        source1: IGraphicsEffectSource,
        source2: IGraphicsEffectSource,
    }

    impl IGraphicsEffectSource_Impl for ArithmeticCompositeEffect_Impl {}

    impl IGraphicsEffect_Impl for ArithmeticCompositeEffect_Impl {
        fn Name(&self) -> WinResult<HSTRING> {
            Ok(self.name.borrow().clone())
        }
        fn SetName(&self, name: &HSTRING) -> WinResult<()> {
            *self.name.borrow_mut() = name.clone();
            Ok(())
        }
    }

    impl IGraphicsEffectD2D1Interop_Impl for ArithmeticCompositeEffect_Impl {
        fn GetEffectId(&self) -> WinResult<GUID> {
            Ok(CLSID_D2D1ArithmeticComposite)
        }
        fn GetNamedPropertyMapping(
            &self,
            _name: &PCWSTR,
            _index: *mut u32,
            _mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
        ) -> WinResult<()> {
            Err(windows::Win32::Foundation::E_INVALIDARG.into())
        }
        fn GetPropertyCount(&self) -> WinResult<u32> {
            Ok(2)
        }
        fn GetProperty(&self, index: u32) -> WinResult<IPropertyValue> {
            match index {
                0 => {
                    PropertyValue::CreateSingleArray(&[self.c1, self.c2, self.c3, self.c4])?.cast()
                }
                1 => PropertyValue::CreateBoolean(true)?.cast(),
                _ => Err(windows::Win32::Foundation::E_INVALIDARG.into()),
            }
        }
        fn GetSource(&self, index: u32) -> WinResult<IGraphicsEffectSource> {
            match index {
                0 => Ok(self.source1.clone()),
                1 => Ok(self.source2.clone()),
                _ => Err(windows::Win32::Foundation::E_INVALIDARG.into()),
            }
        }
        fn GetSourceCount(&self) -> WinResult<u32> {
            Ok(2)
        }
    }

    #[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
    struct GlintCoverage {
        source: IGraphicsEffectSource,
    }

    impl IGraphicsEffectSource_Impl for GlintCoverage_Impl {}

    impl IGraphicsEffect_Impl for GlintCoverage_Impl {
        fn Name(&self) -> WinResult<HSTRING> {
            Ok(HSTRING::from("TransparentGlint"))
        }
        fn SetName(&self, _name: &HSTRING) -> WinResult<()> {
            Ok(())
        }
    }

    impl IGraphicsEffectD2D1Interop_Impl for GlintCoverage_Impl {
        fn GetEffectId(&self) -> WinResult<GUID> {
            Ok(CLSID_D2D1ColorMatrix)
        }
        fn GetNamedPropertyMapping(
            &self,
            _name: &PCWSTR,
            _index: *mut u32,
            _mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
        ) -> WinResult<()> {
            Err(windows::Win32::Foundation::E_INVALIDARG.into())
        }
        fn GetPropertyCount(&self) -> WinResult<u32> {
            Ok(3)
        }
        fn GetProperty(&self, index: u32) -> WinResult<IPropertyValue> {
            // Derive alpha from the light intensity so unlit areas do not dim the backdrop.
            match index {
                0 => PropertyValue::CreateSingleArray(&[
                    0.0, 0.0, 0.0, 0.18, 0.0, 0.0, 0.0, 0.38, 0.0, 0.0, 0.0, 0.12, 0.0, 0.0, 0.0,
                    0.0, 1.0, 1.0, 1.0, 0.0,
                ])?
                .cast(),
                1 => PropertyValue::CreateUInt32(1)?.cast(),
                2 => PropertyValue::CreateBoolean(true)?.cast(),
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

    /// Effect of a frosted body: brightness limit, one blur, neutral layer.
    ///
    /// The limit runs before the blur. Its two inputs are then the plain backdrop, so the
    /// whole window needs a single blur pass instead of one per input.
    fn frosted_effect(
        compositor: &Compositor,
        config: SpatialGlassConfig,
        scrim: f32,
        dpi: f32,
    ) -> WinResult<CompositionEffectFactory> {
        let parameter = |name: &str| -> WinResult<IGraphicsEffectSource> {
            CompositionEffectSourceParameter::Create(&HSTRING::from(name))?.cast()
        };
        let shaped = match readability_curve(config.readability, config.is_dark) {
            Some((c1, c2, c3, c4)) => {
                let curve = IGraphicsEffect::from(ArithmeticCompositeEffect {
                    name: RefCell::new(HSTRING::from("FrostLimit")),
                    c1,
                    c2,
                    c3,
                    c4,
                    source1: parameter("Backdrop")?,
                    source2: parameter("Backdrop")?,
                })
                .cast()?;
                // The limit also scales alpha; the body must stay opaque.
                IGraphicsEffect::from(OpaqueAlphaEffect { source: curve }).cast()?
            }
            None => parameter("Backdrop")?,
        };
        let blurred = IGraphicsEffect::from(GaussianBlurEffect {
            name: RefCell::new(HSTRING::from("FrostBlur")),
            blur_sigma: config.blur_sigma * dpi,
            source: shaped,
        })
        .cast()?;
        let saturated = IGraphicsEffect::from(SaturationEffect {
            name: RefCell::new(HSTRING::from("FrostSaturation")),
            saturation: config.saturation,
            source: blurred,
        })
        .cast()?;
        let body: IGraphicsEffect = IGraphicsEffect::from(ArithmeticCompositeEffect {
            name: RefCell::new(HSTRING::from("FrostBody")),
            c1: 0.0,
            c2: 1.0 - scrim,
            c3: scrim,
            c4: 0.0,
            source1: saturated,
            source2: parameter("Tint")?,
        });
        compositor.CreateEffectFactory(&body)
    }

    /// Builds the frosted effect on a windowless compositor.
    #[cfg(test)]
    pub(super) fn build_frosted_for_test(config: SpatialGlassConfig, dpi: f32) -> WinResult<()> {
        ensure_dispatcher_queue()?;
        let compositor = Compositor::new()?;
        let _compositor_guard = guard_close!(compositor);
        let scrim = config.frosted.map_or(0.0, |body| body.scrim);
        let brush = frosted_effect(&compositor, config, scrim, dpi)?.CreateBrush()?;
        let backdrop = compositor.CreateHostBackdropBrush()?;
        brush.SetSourceParameter(&HSTRING::from("Backdrop"), &backdrop)?;
        let tint = compositor.CreateColorBrushWithColor(tint_color(config))?;
        brush.SetSourceParameter(&HSTRING::from("Tint"), &tint)
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    struct SurfaceKey {
        w_px: u32,
        h_px: u32,
        radius_px: u32,
        dpi_pct: u32,
        top_flush: bool,
    }

    /// Scope guard that runs a cleanup closure on early `?` returns unless disarmed.
    struct CloseGuard<F: FnOnce()>(Option<F>);

    impl<F: FnOnce()> CloseGuard<F> {
        fn new(f: F) -> Self {
            Self(Some(f))
        }

        fn disarm(mut self) {
            self.0 = None;
        }
    }

    impl<F: FnOnce()> Drop for CloseGuard<F> {
        fn drop(&mut self) {
            if let Some(f) = self.0.take() {
                f();
            }
        }
    }

    macro_rules! guard_close {
        ($object:ident) => {{
            let object = $object.clone();
            CloseGuard::new(move || {
                let _ = object.Close();
            })
        }};
    }
    // Makes the macro reachable for the child module.
    use guard_close;

    /// Generation tracking for one host: the shared device generation it was
    /// built from and the generation whose refresh was already attempted.
    /// Bounded - a failed refresh is not retried until the generation changes
    /// again, while a later device replacement is never ignored.
    pub(super) struct GenerationGuard {
        generation: u64,
        attempted: Option<u64>,
    }

    impl GenerationGuard {
        pub(super) fn new(generation: u64) -> Self {
            Self {
                generation,
                attempted: None,
            }
        }
        pub(super) fn is_stale(&self, current: u64) -> bool {
            self.generation != current
        }
        pub(super) fn needs_refresh(&self, current: u64) -> bool {
            self.is_stale(current) && self.attempted != Some(current)
        }
        pub(super) fn mark_attempt(&mut self, current: u64) {
            self.attempted = Some(current);
        }
        pub(super) fn mark_recovered(&mut self, current: u64) {
            self.generation = current;
            self.attempted = None;
        }
    }

    /// Bounded retry spacing for a failed rebuild: never every frame, and
    /// never permanent - a broken surface is retried with growing backoff.
    pub(super) struct SurfaceRetry {
        failures: u32,
        wait: u32,
    }

    impl SurfaceRetry {
        /// Frames waited after the first failure, multiplied by the failure count.
        pub(super) const BACKOFF_FRAMES: u32 = 30;
        const MAX_FAILURES: u32 = 5;

        pub(super) fn new() -> Self {
            Self {
                failures: 0,
                wait: 0,
            }
        }
        /// Whether a rebuild may run now; consumes one frame of the backoff.
        pub(super) fn ready(&mut self) -> bool {
            if self.wait == 0 {
                return true;
            }
            self.wait -= 1;
            false
        }
        pub(super) fn on_failure(&mut self) {
            self.failures = (self.failures + 1).min(Self::MAX_FAILURES);
            self.wait = Self::BACKOFF_FRAMES * self.failures;
        }
        pub(super) fn on_success(&mut self) {
            *self = Self::new();
        }
    }

    /// Live `Windows.UI.Composition` Clear Crystal glass host bound to one HWND.
    pub struct SpatialGlassHost {
        // Declared in reverse dependency order (leaves -> root -> target -> compositor)
        // so Rust's post-Drop field teardown releases COM references cleanly.
        primary: GlassSegment,
        secondary: Option<GlassSegment>,
        point_light: PointLight,
        effect_brush: Option<CompositionEffectBrush>,
        effect_factory: Option<CompositionEffectFactory>,
        /// Shared refraction effect of the clear looks; `None` for the original glass.
        lens_factory: Option<CompositionEffectFactory>,
        tint_brush: Option<CompositionColorBrush>,
        backdrop: CompositionBackdropBrush,
        root: ContainerVisual,
        gfx_device: CompositionGraphicsDevice,
        target: DesktopWindowTarget,
        compositor: Compositor,
        _d2d_device: ID2D1Device,
        config: SpatialGlassConfig,
        /// Shared device generation this host's graphics device belongs to.
        generation: GenerationGuard,
        /// Bounded retry state for a failed effect-brush rebuild.
        brush_retry: SurfaceRetry,
        /// Effect-graph inputs of `config` when the graph was last built.
        effect_key: Option<super::EffectGraphKey>,
        brush_dirty: bool,
        last_dpi: f32,
        /// Last successfully committed root slide offset (`&self` setter → `Cell`).
        last_root_offset: Cell<Option<(f32, f32)>>,
        /// Last successfully committed point-light offset (pointer glow dedupe).
        last_pointer: Option<(f32, f32, f32)>,
        /// Last successfully committed point-light intensity.
        last_light_intensity: f32,
        /// Last successfully committed root opacity.
        last_opacity: f32,
        /// Pending visual mutations that should be committed synchronously with the foreground tree.
        dirty: Cell<bool>,
    }

    impl Drop for SpatialGlassHost {
        fn drop(&mut self) {
            // WinRT Composition objects (`Compositor`, `DesktopWindowTarget`,
            // `CompositionGraphicsDevice`, `CompositionDrawingSurface`, brushes, visuals)
            // retain DWM channel/event/section kernel handles and GPU surface memory until
            // `IClosable::Close()` is invoked explicitly. Dropping COM pointers alone leaves
            // the `Compositor` pinned alive by the thread-local `DispatcherQueue`.
            // Detach visual-tree references and close every `IClosable` in reverse dependency
            // order before closing the `Compositor` itself.
            if let Ok(targets) = self.point_light.Targets() {
                let _ = targets.RemoveAll();
            }
            let _ = self.point_light.SetCoordinateSpace(None);
            if let Ok(children) = self.root.Children() {
                let _ = children.RemoveAll();
            }
            let _ = self.target.SetRoot(None);
            drop(self.secondary.take());
            self.primary.close();
            if let Some(brush) = self.effect_brush.take() {
                let _ = brush.Close();
            }
            if let Some(factory) = self.effect_factory.take() {
                let _ = factory.Close();
            }
            if let Some(factory) = self.lens_factory.take() {
                let _ = factory.Close();
            }
            if let Some(brush) = self.tint_brush.take() {
                let _ = brush.Close();
            }
            let _ = self.point_light.Close();
            let _ = self.backdrop.Close();
            let _ = self.root.Close();
            let _ = self.gfx_device.Close();
            let _ = self.target.Close();
            let _ = self.compositor.Close();
        }
    }

    impl SpatialGlassHost {
        /// Attaches a Clear Crystal glass visual tree to `hwnd`.
        /// Pass `is_topmost = false` when an existing `IDCompositionDevice` (`topmost = true`)
        /// renders foreground content on the same HWND (Dock, Dynamic Island).
        pub fn attach(hwnd: usize, is_topmost: bool, config: SpatialGlassConfig) -> Option<Self> {
            if hwnd == 0 {
                return None;
            }
            match Self::try_attach(hwnd, is_topmost, config) {
                Ok(host) => Some(host),
                Err(err) => {
                    opentaskbar_core::log::warn(format!(
                        "SpatialGlassHost attach skipped for HWND {hwnd:#x}: {err}"
                    ));
                    None
                }
            }
        }

        fn try_attach(
            hwnd: usize,
            is_topmost: bool,
            config: SpatialGlassConfig,
        ) -> WinResult<Self> {
            ensure_dispatcher_queue()?;
            let compositor = Compositor::new()?;
            let compositor_guard = {
                let c = compositor.clone();
                CloseGuard::new(move || {
                    let _ = c.Close();
                })
            };
            let desktop_interop: ICompositorDesktopInterop = compositor.cast()?;
            let target = unsafe {
                desktop_interop.CreateDesktopWindowTarget(WinHwnd(hwnd as _), is_topmost)?
            };
            let target_guard = {
                let t = target.clone();
                CloseGuard::new(move || {
                    let _ = t.SetRoot(None);
                    let _ = t.Close();
                })
            };

            let (_, d2d_device) = shared_d2d_resources()?;

            let comp_interop: ICompositorInterop = compositor.cast()?;
            let gfx_device = unsafe { comp_interop.CreateGraphicsDevice(&d2d_device)? };
            let gfx_guard = {
                let g = gfx_device.clone();
                CloseGuard::new(move || {
                    let _ = g.Close();
                })
            };

            let root = compositor.CreateContainerVisual()?;
            let root_guard = guard_close!(root);
            root.SetIsVisible(config.enabled)?;

            let backdrop = compositor.CreateHostBackdropBrush()?;
            let backdrop_guard = guard_close!(backdrop);
            let point_light = compositor.CreatePointLight()?;
            let point_light_guard = guard_close!(point_light);
            point_light.SetCoordinateSpace(&root)?;
            point_light.SetColor(point_light_color(config))?;
            point_light.SetConstantAttenuation(1.0)?;
            point_light.SetLinearAttenuation(0.004)?;
            point_light.SetQuadraticAttenuation(0.000_045)?;
            point_light.SetOffset(Vector3 {
                X: -1000.0,
                Y: -1000.0,
                Z: 58.0,
            })?;
            let mut primary = GlassSegment::new(&compositor, config)?;
            primary.attach_to(&root, &point_light)?;
            target.SetRoot(&root)?;

            gfx_guard.disarm();
            target_guard.disarm();
            compositor_guard.disarm();

            root_guard.disarm();
            backdrop_guard.disarm();
            point_light_guard.disarm();

            Ok(Self {
                effect_brush: None,
                effect_factory: None,
                lens_factory: None,
                tint_brush: None,
                primary,
                secondary: None,
                point_light,
                backdrop,
                root,
                gfx_device,
                target,
                compositor,
                _d2d_device: d2d_device,
                config,
                generation: GenerationGuard::new(super::graphics_generation()),
                brush_retry: SurfaceRetry::new(),
                effect_key: None,
                brush_dirty: true,
                last_dpi: 1.0,
                last_root_offset: Cell::new(None),
                last_pointer: Some((-1000.0, -1000.0, 58.0)),
                last_light_intensity: 1.0,
                last_opacity: 1.0,
                dirty: Cell::new(true),
            })
        }

        /// Fades the whole glass tree (backdrop, shadows, rim) via `Visual::Opacity` with zero
        /// surface reallocation. Clamped to `[0, 1]`; non-finite input is ignored.
        /// Returns `true` when a new opacity was applied.
        pub fn set_opacity(&mut self, alpha: f32) -> bool {
            if !alpha.is_finite() {
                return false;
            }
            let a = alpha.clamp(0.0, 1.0);
            if a == self.last_opacity {
                return false;
            }
            if self.root.SetOpacity(a).is_ok() {
                self.last_opacity = a;
                self.dirty.set(true);
                true
            } else {
                false
            }
        }

        pub fn is_enabled(&self) -> bool {
            self.config.enabled
        }

        pub fn apply_config(&mut self, config: SpatialGlassConfig) {
            if self.config == config {
                return;
            }
            let graph_key = super::effect_graph_key(
                config,
                crate::windows_palette::system_transparency_enabled(),
            );
            let graph_changed = self.effect_key != Some(graph_key);
            self.effect_key = Some(graph_key);
            self.config = config;
            if graph_changed {
                self.brush_dirty = true;
            } else {
                // Only paint inputs (tint / rim colour) changed: update the
                // existing brushes instead of rebuilding the effect graph.
                if let Some(brush) = &self.tint_brush {
                    let _ = brush.SetColor(tint_color(config));
                }
                let _ = self.point_light.SetColor(point_light_color(config));
            }
            self.dirty.set(true);
            let _ = self.root.SetIsVisible(config.enabled);
            self.primary.apply_config(config);
            if let Some(segment) = &mut self.secondary {
                segment.apply_config(config);
            }
            if !config.pointer_light || config.rim_style == GlassRimStyle::None {
                self.clear_pointer();
            }
            // A re-enabled pointer light starts from the stock intensity, not
            // from whatever a previous hover fade left behind.
            if self.last_light_intensity != 1.0 {
                self.last_light_intensity = 1.0;
                let _ = self.point_light.SetIntensity(1.0);
                self.dirty.set(true);
            }
        }

        /// Moves the host onto the current shared graphics generation after the
        /// device pair was replaced (GPU recovery). Only device-bound resources
        /// are renewed: the composition graphics device and every drawing
        /// surface. Compositor objects (visuals, brushes, effect graph) do not
        /// belong to a D3D generation and are kept. Bounded to one attempt per
        /// generation; the old surfaces are replaced by the next sync.
        fn refresh_generation(&mut self) {
            let current = super::graphics_generation();
            if !self.generation.needs_refresh(current) {
                return;
            }
            self.generation.mark_attempt(current);
            let prepared = (|| -> WinResult<(ID2D1Device, CompositionGraphicsDevice)> {
                let (_, d2d) = super::shared_d2d_resources()?;
                let interop: ICompositorInterop = self.compositor.cast()?;
                let gfx = unsafe { interop.CreateGraphicsDevice(&d2d)? };
                Ok((d2d, gfx))
            })();
            match prepared {
                Ok((d2d, gfx)) => {
                    // The host's reference to the old device is dropped here; the
                    // old drawing surfaces keep it alive until the next sync
                    // replaces them, so nothing closed is still in use.
                    let _old = std::mem::replace(&mut self.gfx_device, gfx);
                    self._d2d_device = d2d;
                    self.generation.mark_recovered(current);
                    self.primary.invalidate_surfaces();
                    if let Some(secondary) = &mut self.secondary {
                        secondary.invalidate_surfaces();
                    }
                    opentaskbar_core::log::info(format!(
                        "glass host refreshed for graphics generation {current}"
                    ));
                }
                Err(error) => opentaskbar_core::log::warn(format!(
                    "glass host generation refresh failed: {error}"
                )),
            }
        }

        /// Moves the 3D cursor edge light in window-local pixel coordinates (0 allocations).
        pub fn set_pointer(&mut self, x_px: f32, y_px: f32) {
            if !self.config.enabled || !self.config.pointer_light {
                return;
            }
            self.move_light(x_px, y_px);
        }
        fn move_light(&mut self, x: f32, y: f32) {
            let z = 58.0 * self.last_dpi.max(0.75);
            if x.is_finite()
                && y.is_finite()
                && self.last_pointer != Some((x, y, z))
                && self
                    .point_light
                    .SetOffset(Vector3 { X: x, Y: y, Z: z })
                    .is_ok()
            {
                self.last_pointer = Some((x, y, z));
                self.dirty.set(true);
            }
        }
        pub fn clear_pointer(&mut self) {
            self.move_light(-2000.0, -2000.0);
        }

        /// Whether the pointer-reactive edge light is part of the current
        /// configuration. Callers use this to skip smoothing work entirely
        /// when there is no light to move.
        pub fn pointer_light_enabled(&self) -> bool {
            self.config.enabled && self.config.pointer_light
        }

        /// Dims the 3D cursor edge light to `alpha` (`0.0` = off, `1.0` = stock)
        /// via the light's `Intensity` property: a scalar composition property,
        /// so no glass surface is ever re-rasterized. Returns `true` when a new
        /// intensity was applied (`IPointLight2` is unavailable on pre-1809
        /// systems, where the call degrades to a no-op).
        pub fn set_pointer_light_intensity(&mut self, alpha: f32) -> bool {
            if !self.pointer_light_enabled() {
                return false;
            }
            let a = if alpha.is_finite() {
                alpha.clamp(0.0, 1.0)
            } else {
                0.0
            };
            if (self.last_light_intensity - a).abs() < 0.0005 {
                return false;
            }
            if self.point_light.SetIntensity(a).is_ok() {
                self.last_light_intensity = a;
                self.dirty.set(true);
                true
            } else {
                false
            }
        }
        pub fn set_root_offset(&self, x: f32, y: f32) {
            if x.is_finite()
                && y.is_finite()
                && self.last_root_offset.get() != Some((x, y))
                && self.root.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 }).is_ok()
            {
                self.last_root_offset.set(Some((x, y)));
                self.dirty.set(true);
            }
        }

        /// Flushes pending WinRT Composition mutations via `Compositor::RequestCommitAsync()`
        /// so the glass backdrop presents in sync with a sibling `IDCompositionDevice::Commit()`.
        pub fn commit_if_dirty(&self) {
            if !self.dirty.replace(false) {
                return;
            }
            let _ = self.compositor.RequestCommitAsync();
        }
        /// Synchronizes glass capsule geometry and root slide offset (`offset_x_px`, `offset_y_px`).
        /// Steady-state frames with unchanged dimensions do zero surface redraws.
        #[allow(clippy::too_many_arguments)]
        pub fn sync_rect(
            &mut self,
            x_px: f32,
            y_px: f32,
            w_px: f32,
            h_px: f32,
            radius_px: f32,
            dpi: f32,
            offset_x_px: f32,
            offset_y_px: f32,
        ) {
            self.sync_rect_quantized(
                x_px,
                y_px,
                w_px,
                h_px,
                radius_px,
                dpi,
                offset_x_px,
                offset_y_px,
                false,
            );
        }
        #[allow(clippy::too_many_arguments)]
        pub fn sync_rect_quantized(
            &mut self,
            x_px: f32,
            y_px: f32,
            w_px: f32,
            h_px: f32,
            radius_px: f32,
            dpi: f32,
            offset_x_px: f32,
            offset_y_px: f32,
            animating: bool,
        ) {
            self.sync_rects(
                GlassRect {
                    x_px,
                    y_px,
                    w_px,
                    h_px,
                    radius_px,
                },
                None,
                dpi,
                (offset_x_px, offset_y_px),
                animating,
            );
        }

        pub fn sync_rects(
            &mut self,
            seg0: GlassRect,
            seg1: Option<GlassRect>,
            dpi: f32,
            off: (f32, f32),
            animating: bool,
        ) {
            if !dpi.is_finite() || dpi <= 0.0 {
                return;
            }
            let dpi_changed = self.last_dpi != dpi.max(0.5);
            self.last_dpi = dpi.max(0.5);
            // The frost is as soft on a scaled display as on a 100% one.
            self.brush_dirty |= dpi_changed && self.config.frosted.is_some();
            self.set_root_offset(off.0, off.1);
            if seg1.is_none()
                && let Some(mut segment) = self.secondary.take()
            {
                segment.detach_from(&self.root, &self.point_light);
                self.dirty.set(true);
            }
            if !self.config.enabled {
                return;
            }
            self.refresh_generation();
            if self.brush_dirty {
                if !self.brush_retry.ready() {
                    return;
                }
                if let Err(error) = self.rebuild_glass_brush() {
                    // Kept dirty: retried after the bounded backoff, not suppressed.
                    self.brush_retry.on_failure();
                    opentaskbar_core::log::warn(format!("glass brush rebuild failed: {error}"));
                    return;
                }
                self.brush_retry.on_success();
                self.dirty.set(true);
            }
            self.primary
                .sync(seg0, dpi, animating, &self.compositor, &self.gfx_device);
            if let Some(rect) = seg1 {
                if self.secondary.is_none()
                    && let Ok(mut segment) = GlassSegment::new(&self.compositor, self.config)
                    && segment.bind(self.effect_brush.as_ref()).is_ok()
                    && segment.attach_to(&self.root, &self.point_light).is_ok()
                {
                    self.secondary = Some(segment);
                    self.dirty.set(true);
                }
                if let Some(segment) = &mut self.secondary {
                    segment.sync(rect, dpi, animating, &self.compositor, &self.gfx_device);
                }
            }
            if self.config.optics.is_some() {
                let lens = self
                    .lens_factory
                    .as_ref()
                    .map(|factory| (factory, &self.backdrop));
                self.primary
                    .sync_refraction(seg0, seg1, dpi, &self.compositor, lens);
                if let (Some(segment), Some(rect)) = (&mut self.secondary, seg1) {
                    segment.sync_refraction(rect, Some(seg0), dpi, &self.compositor, lens);
                }
            }
        }

        /// Brushes of a clear look: a blurred middle only when the look is frosted,
        /// plus the shared refraction effect. A system that rejects the frost or the
        /// refraction keeps the clear glass and its rim light.
        fn rebuild_clear_brushes(&mut self, blur_sigma: f32) -> WinResult<()> {
            let build_frost = || -> WinResult<_> {
                let factory = refraction::frost_factory(&self.compositor, blur_sigma)?;
                let factory_guard = guard_close!(factory);
                let brush = factory.CreateBrush()?;
                let brush_guard = guard_close!(brush);
                brush.SetSourceParameter(&HSTRING::from("Backdrop"), &self.backdrop)?;
                brush_guard.disarm();
                factory_guard.disarm();
                Ok((factory, brush))
            };
            let frost = if blur_sigma > 0.0 {
                build_frost()
                    .inspect_err(|error| {
                        opentaskbar_core::log::warn(format!(
                            "glass frost is unavailable; keeping the clear glass: {error}"
                        ));
                    })
                    .ok()
            } else {
                None
            };
            let (factory, brush) = frost.unzip();
            for segment in [Some(&mut self.primary), self.secondary.as_mut()]
                .into_iter()
                .flatten()
            {
                segment.bind(brush.as_ref())?;
                segment.invalidate_refraction();
            }
            let lens = if self.config.optics.is_some_and(|optics| optics.refracts()) {
                refraction::lens_factory(&self.compositor, blur_sigma)
                    .inspect_err(|error| {
                        opentaskbar_core::log::warn(format!(
                            "glass refraction is unavailable; keeping the clear glass: {error}"
                        ));
                    })
                    .ok()
            } else {
                None
            };
            self.replace_brushes(brush, factory, lens, None);
            Ok(())
        }

        /// Body of a frosted look. Without a live backdrop, or when the system rejects the
        /// effect, the neutral layer alone keeps the text readable.
        fn rebuild_frosted_brush(&mut self, body: FrostedBody) -> WinResult<()> {
            if body.live {
                let tint = self
                    .compositor
                    .CreateColorBrushWithColor(tint_color(self.config))?;
                let tint_guard = guard_close!(tint);
                let built =
                    frosted_effect(&self.compositor, self.config, body.scrim, self.last_dpi)
                        .and_then(|factory| {
                            let factory_guard = guard_close!(factory);
                            let brush = factory.CreateBrush()?;
                            let brush_guard = guard_close!(brush);
                            brush.SetSourceParameter(&HSTRING::from("Backdrop"), &self.backdrop)?;
                            brush.SetSourceParameter(&HSTRING::from("Tint"), &tint)?;
                            self.primary.bind(Some(&brush))?;
                            brush_guard.disarm();
                            factory_guard.disarm();
                            Ok((factory, brush))
                        });
                match built {
                    Ok((factory, brush)) => {
                        tint_guard.disarm();
                        self.replace_brushes(Some(brush), Some(factory), None, Some(tint));
                        return Ok(());
                    }
                    Err(error) => opentaskbar_core::log::warn(format!(
                        "frosted glass is unavailable; using the plain layer: {error}"
                    )),
                }
            }
            let layer =
                self.compositor
                    .CreateColorBrushWithColor(tint_color(SpatialGlassConfig {
                        frosted: Some(FrostedBody {
                            live: false,
                            ..body
                        }),
                        ..self.config
                    }))?;
            let layer_guard = guard_close!(layer);
            self.primary.bind(Some(&layer))?;
            layer_guard.disarm();
            self.replace_brushes(None, None, None, Some(layer));
            Ok(())
        }

        /// Installs the brushes of the current look and closes the previous ones.
        fn replace_brushes(
            &mut self,
            effect_brush: Option<CompositionEffectBrush>,
            effect_factory: Option<CompositionEffectFactory>,
            lens_factory: Option<CompositionEffectFactory>,
            tint_brush: Option<CompositionColorBrush>,
        ) {
            if let Some(old) = std::mem::replace(&mut self.effect_brush, effect_brush) {
                let _ = old.Close();
            }
            if let Some(old) = std::mem::replace(&mut self.effect_factory, effect_factory) {
                let _ = old.Close();
            }
            if let Some(old) = std::mem::replace(&mut self.lens_factory, lens_factory) {
                let _ = old.Close();
            }
            if let Some(old) = std::mem::replace(&mut self.tint_brush, tint_brush) {
                let _ = old.Close();
            }
            self.brush_dirty = false;
        }

        fn rebuild_glass_brush(&mut self) -> WinResult<()> {
            let p = self.config;
            if p.optics.is_some() {
                return self.rebuild_clear_brushes(p.blur_sigma);
            }
            if let Some(body) = p.frosted {
                return self.rebuild_frosted_brush(body);
            }
            let tint_rgb = tint_color(p);
            let tint_brush: CompositionColorBrush =
                self.compositor.CreateColorBrushWithColor(tint_rgb)?;
            let tint_brush_guard = {
                let b = tint_brush.clone();
                CloseGuard::new(move || {
                    let _ = b.Close();
                })
            };

            let tint_param: IGraphicsEffectSource =
                CompositionEffectSourceParameter::Create(&HSTRING::from("Tint"))?.cast()?;

            // Blurred, saturated backdrop. Composition only accepts tree-shaped effect graphs,
            // so an effect that needs it on two inputs gets its own branch from the same
            // "Backdrop" parameter.
            let blurred_backdrop = |suffix: &str| -> WinResult<IGraphicsEffectSource> {
                let backdrop_param: IGraphicsEffectSource =
                    CompositionEffectSourceParameter::Create(&HSTRING::from("Backdrop"))?.cast()?;
                let blur: IGraphicsEffectSource = IGraphicsEffect::from(GaussianBlurEffect {
                    name: RefCell::new(HSTRING::from(format!("Blur{suffix}"))),
                    blur_sigma: p.blur_sigma,
                    source: backdrop_param,
                })
                .cast()?;
                IGraphicsEffect::from(SaturationEffect {
                    name: RefCell::new(HSTRING::from(format!("Sat{suffix}"))),
                    saturation: p.saturation,
                    source: blur,
                })
                .cast()
            };
            let sat = blurred_backdrop("")?;
            // Keeps a bright backdrop from washing out the text drawn on the glass.
            let shaped: IGraphicsEffectSource = match readability_curve(p.readability, p.is_dark) {
                Some((c1, c2, c3, c4)) => {
                    let curve: IGraphicsEffectSource =
                        IGraphicsEffect::from(ArithmeticCompositeEffect {
                            name: RefCell::new(HSTRING::from("Readability")),
                            c1,
                            c2,
                            c3,
                            c4,
                            source1: sat,
                            source2: blurred_backdrop("Square")?,
                        })
                        .cast()?;
                    if p.is_dark {
                        // The dark curve also scales alpha by `1 - k`; restore it.
                        IGraphicsEffect::from(OpaqueAlphaEffect { source: curve }).cast()?
                    } else {
                        curve
                    }
                }
                None => sat,
            };

            // Complementary weights keep the glass opaque to unblurred backdrop pixels.
            let (c2, c3) =
                glass_body_weights(p, crate::windows_palette::system_transparency_enabled());
            let tinted_glass: IGraphicsEffect = IGraphicsEffect::from(ArithmeticCompositeEffect {
                name: RefCell::new(HSTRING::from("GlassBody")),
                c1: 0.0,
                c2,
                c3,
                c4: 0.0,
                source1: shaped,
                source2: tint_param,
            });

            let factory = self.compositor.CreateEffectFactory(&tinted_glass)?;
            let factory_guard = {
                let f = factory.clone();
                CloseGuard::new(move || {
                    let _ = f.Close();
                })
            };
            let effect_brush = factory.CreateBrush()?;
            let effect_brush_guard = {
                let b = effect_brush.clone();
                CloseGuard::new(move || {
                    let _ = b.Close();
                })
            };
            effect_brush.SetSourceParameter(&HSTRING::from("Backdrop"), &self.backdrop)?;
            effect_brush.SetSourceParameter(&HSTRING::from("Tint"), &tint_brush)?;
            self.point_light.SetColor(point_light_color(p))?;
            self.primary.bind(Some(&effect_brush))?;
            if let Some(segment) = &self.secondary
                && let Err(err) = segment.bind(Some(&effect_brush))
            {
                let _ = self.primary.bind(self.effect_brush.as_ref());
                return Err(err);
            }
            effect_brush_guard.disarm();
            factory_guard.disarm();
            tint_brush_guard.disarm();

            self.replace_brushes(Some(effect_brush), Some(factory), None, Some(tint_brush));
            Ok(())
        }
    }

    struct GlassSegment {
        /// Refracting rim of the clear looks, built on first use.
        refraction: Option<RefractionLayer>,
        refraction_retry: SurfaceRetry,
        glint_brush: Option<CompositionEffectBrush>,
        glint_factory: Option<CompositionEffectFactory>,
        // Segment resources retain the single capsule dependency order.
        rim_mask_brush: Option<CompositionSurfaceBrush>,
        pill_brush: Option<CompositionSurfaceBrush>,
        overlay_brush: Option<CompositionSurfaceBrush>,
        pill_mask_surface: Option<CompositionDrawingSurface>,
        rim_mask_surface: Option<CompositionDrawingSurface>,
        rim_overlay_surface: Option<CompositionDrawingSurface>,
        drop_shadow_lift: DropShadow,
        drop_shadow_contact: DropShadow,
        clip: CompositionGeometricClip,
        geom: CompositionRoundedRectangleGeometry,
        rim_overlay_visual: SpriteVisual,
        glint_visual: SpriteVisual,
        glass_visual: SpriteVisual,
        shadow_contact_visual: SpriteVisual,
        shadow_lift_visual: SpriteVisual,
        /// Last successfully committed visual size + position (`w, h, x, y`).
        last_layout: Option<(f32, f32, f32, f32, f32)>,
        /// Last successfully committed clip geometry (`w, h, radius, top_flush`).
        last_geom: Option<(u32, u32, u32, bool)>,
        surface_key: Option<SurfaceKey>,
        /// Bounded retry state for a failed surface rebuild.
        retry: SurfaceRetry,
        config: SpatialGlassConfig,
        closed: bool,
    }

    impl Drop for GlassSegment {
        fn drop(&mut self) {
            self.close();
        }
    }

    impl GlassSegment {
        fn close(&mut self) {
            if self.closed {
                return;
            }
            self.closed = true;
            self.refraction = None;
            let _ = self.glint_visual.SetBrush(None);
            let _ = self.glint_visual.SetClip(None);
            self.close_glint();
            let _ = self.glass_visual.SetBrush(None);
            let _ = self.glass_visual.SetClip(None);
            let _ = self.rim_overlay_visual.SetBrush(None);
            let _ = self.rim_overlay_visual.SetClip(None);
            let _ = self.shadow_lift_visual.SetShadow(None);
            let _ = self.shadow_contact_visual.SetShadow(None);
            let _ = self.drop_shadow_lift.SetMask(None);
            let _ = self.drop_shadow_contact.SetMask(None);
            let _ = self.clip.SetGeometry(None);

            if let Some(brush) = self.pill_brush.take() {
                let _ = brush.SetSurface(None);
                let _ = brush.Close();
            }
            if let Some(brush) = self.overlay_brush.take() {
                let _ = brush.SetSurface(None);
                let _ = brush.Close();
            }

            if let Some(surf) = self.pill_mask_surface.take() {
                let _ = surf.Close();
            }
            if let Some(surf) = self.rim_overlay_surface.take() {
                let _ = surf.Close();
            }

            let _ = self.drop_shadow_lift.Close();
            let _ = self.drop_shadow_contact.Close();
            let _ = self.clip.Close();
            let _ = self.geom.Close();
            let _ = self.rim_overlay_visual.Close();
            let _ = self.glint_visual.Close();
            let _ = self.glass_visual.Close();
            let _ = self.shadow_contact_visual.Close();
            let _ = self.shadow_lift_visual.Close();
        }

        fn new(compositor: &Compositor, config: SpatialGlassConfig) -> WinResult<Self> {
            let geom = compositor.CreateRoundedRectangleGeometry()?;
            let geom_guard = guard_close!(geom);
            let clip = compositor.CreateGeometricClip()?;
            let clip_guard = guard_close!(clip);
            clip.SetGeometry(&geom)?;

            let drop_shadow_lift = compositor.CreateDropShadow()?;
            let drop_shadow_lift_guard = guard_close!(drop_shadow_lift);
            drop_shadow_lift.SetColor(ui_color(72, 0, 4, 12))?;
            let shadow_lift_visual = compositor.CreateSpriteVisual()?;
            let shadow_lift_visual_guard = guard_close!(shadow_lift_visual);
            shadow_lift_visual.SetShadow(&drop_shadow_lift)?;
            shadow_lift_visual.SetIsVisible(config.shadows_visible())?;

            let drop_shadow_contact = compositor.CreateDropShadow()?;
            let drop_shadow_contact_guard = guard_close!(drop_shadow_contact);
            drop_shadow_contact.SetColor(ui_color(42, 0, 2, 8))?;
            let shadow_contact_visual = compositor.CreateSpriteVisual()?;
            let shadow_contact_visual_guard = guard_close!(shadow_contact_visual);
            shadow_contact_visual.SetShadow(&drop_shadow_contact)?;
            shadow_contact_visual.SetIsVisible(config.shadows_visible())?;

            let glass_visual = compositor.CreateSpriteVisual()?;
            let glass_visual_guard = guard_close!(glass_visual);
            glass_visual.SetClip(&clip)?;

            let glint_visual = compositor.CreateSpriteVisual()?;
            let glint_visual_guard = guard_close!(glint_visual);
            glint_visual.SetClip(&clip)?;
            let rim_overlay_visual = compositor.CreateSpriteVisual()?;
            let rim_overlay_visual_guard = guard_close!(rim_overlay_visual);

            geom_guard.disarm();
            clip_guard.disarm();
            drop_shadow_lift_guard.disarm();
            shadow_lift_visual_guard.disarm();
            drop_shadow_contact_guard.disarm();
            shadow_contact_visual_guard.disarm();
            glass_visual_guard.disarm();
            glint_visual_guard.disarm();
            rim_overlay_visual_guard.disarm();

            Ok(Self {
                refraction: None,
                refraction_retry: SurfaceRetry::new(),
                glint_brush: None,
                glint_factory: None,
                rim_mask_brush: None,
                pill_brush: None,
                overlay_brush: None,
                pill_mask_surface: None,
                rim_mask_surface: None,
                rim_overlay_surface: None,
                drop_shadow_lift,
                drop_shadow_contact,
                clip,
                geom,
                rim_overlay_visual,
                glint_visual,
                glass_visual,
                shadow_contact_visual,
                shadow_lift_visual,
                last_geom: None,
                last_layout: None,
                surface_key: None,
                retry: SurfaceRetry::new(),
                config,
                closed: false,
            })
        }

        fn visuals(&self) -> [&SpriteVisual; 5] {
            [
                &self.shadow_lift_visual,
                &self.shadow_contact_visual,
                &self.glass_visual,
                &self.glint_visual,
                &self.rim_overlay_visual,
            ]
        }

        fn attach_to(&mut self, root: &ContainerVisual, light: &PointLight) -> WinResult<()> {
            let children = root.Children()?;
            let result = (|| {
                children.InsertAtBottom(&self.shadow_contact_visual)?;
                children.InsertAtBottom(&self.shadow_lift_visual)?;
                children.InsertAtTop(&self.glass_visual)?;
                children.InsertAtTop(&self.glint_visual)?;
                children.InsertAtTop(&self.rim_overlay_visual)?;
                light.Targets()?.Add(&self.glint_visual)
            })();
            if result.is_err() {
                self.detach_from(root, light);
            }
            result
        }

        fn detach_from(&mut self, root: &ContainerVisual, light: &PointLight) {
            self.refraction = None;
            if let Ok(targets) = light.Targets() {
                let _ = targets.Remove(&self.glint_visual);
            }
            if let Ok(children) = root.Children() {
                for visual in self.visuals() {
                    let _ = children.Remove(visual);
                }
            }
        }

        fn apply_config(&mut self, config: SpatialGlassConfig) {
            let previous = self.config;
            self.config = config;
            let _ = self.sync_shadow_visibility();
            if previous.top_flush != config.top_flush
                || previous.is_dark != config.is_dark
                || previous.rim_style != config.rim_style
                || previous.rim_rgb != config.rim_rgb
                || previous.edge_glow != config.edge_glow
                || previous.noise != config.noise
                || previous.pointer_light != config.pointer_light
                || previous.optics != config.optics
                || previous.frosted != config.frosted
            {
                self.surface_key = None;
                self.retry = SurfaceRetry::new();
            }
            if config.optics.is_none() {
                self.refraction = None;
            }
        }

        /// Rebuilds the refraction bands with the next sync.
        fn invalidate_refraction(&mut self) {
            self.refraction_retry = SurfaceRetry::new();
            if let Some(layer) = &mut self.refraction {
                layer.invalidate_bands();
            }
        }

        /// Follows the glass geometry with the refracting rim of a clear look.
        fn sync_refraction(
            &mut self,
            rect: GlassRect,
            neighbour: Option<GlassRect>,
            dpi: f32,
            compositor: &Compositor,
            lens: Option<(&CompositionEffectFactory, &CompositionBackdropBrush)>,
        ) {
            let (Some(optics), Some(place)) = (self.config.optics, Placement::new(rect)) else {
                return;
            };
            if !self.refraction_retry.ready() {
                return;
            }
            let result = (|| {
                let layer = match self.refraction.take() {
                    Some(layer) => layer,
                    None => RefractionLayer::new(
                        compositor,
                        &self.glass_visual,
                        [&self.drop_shadow_lift, &self.drop_shadow_contact],
                    )?,
                };
                self.refraction.insert(layer).sync(
                    compositor,
                    lens,
                    optics,
                    (place, neighbour.and_then(Placement::new)),
                    dpi,
                )
            })();
            match result {
                Ok(()) => self.refraction_retry.on_success(),
                Err(error) => {
                    self.refraction_retry.on_failure();
                    opentaskbar_core::log::warn(format!("glass refraction sync failed: {error}"));
                }
            }
        }

        /// Forces the next sync to rebuild every drawing surface on the
        /// (possibly new) composition graphics device.
        fn invalidate_surfaces(&mut self) {
            self.surface_key = None;
            self.retry = SurfaceRetry::new();
        }

        fn bind<B: Interface>(&self, brush: Option<&B>) -> WinResult<()> {
            let brush = brush.map(Interface::cast::<CompositionBrush>).transpose()?;
            self.glass_visual.SetBrush(brush.as_ref())
        }

        fn overlay_padding(&self, dpi: f32) -> f32 {
            if self.config.optics.is_none()
                && self.config.rim_style == GlassRimStyle::SoftHalo
                && !self.config.top_flush
                && self.config.edge_glow > 0.01
            {
                (6.0 * dpi).ceil()
            } else {
                0.0
            }
        }

        fn sync(
            &mut self,
            rect: GlassRect,
            dpi: f32,
            animating: bool,
            compositor: &Compositor,
            gfx: &CompositionGraphicsDevice,
        ) {
            let GlassRect {
                x_px,
                y_px,
                w_px,
                h_px,
                radius_px,
            } = rect;
            if ![x_px, y_px, w_px, h_px, radius_px]
                .iter()
                .all(|n| n.is_finite())
                || w_px < 2.0
                || h_px < 2.0
            {
                return;
            }
            let rw = w_px.round().max(2.0);
            let rh = h_px.round().max(2.0);
            let rr = super::glass_radius_px(radius_px, rw, rh);
            let size = Vector2 { X: rw, Y: rh };
            let pos = Vector3 {
                X: x_px.round(),
                Y: y_px.round(),
                Z: 0.0,
            };

            let key = SurfaceKey {
                w_px: rw as u32,
                h_px: rh as u32,
                radius_px: rr.to_bits(),
                dpi_pct: (dpi * 100.0).round() as u32,
                top_flush: self.config.top_flush,
            };

            let pad = self.overlay_padding(dpi);
            let layout = (rw, rh, pos.X, pos.Y, pad);
            if self.last_layout != Some(layout) {
                self.last_layout = None;
                for v in self.visuals() {
                    if v.SetSize(size).is_err() || v.SetOffset(pos).is_err() {
                        return;
                    }
                }
                if pad > 0.0
                    && (self
                        .rim_overlay_visual
                        .SetSize(Vector2 {
                            X: rw + 2.0 * pad,
                            Y: rh + 2.0 * pad,
                        })
                        .is_err()
                        || self
                            .rim_overlay_visual
                            .SetOffset(Vector3 {
                                X: pos.X - pad,
                                Y: pos.Y - pad,
                                Z: 0.0,
                            })
                            .is_err())
                {
                    return;
                }

                self.last_layout = Some(layout);
            }
            if self.apply_geometry(rw, rh, rr).is_err() {
                return;
            }
            if self.surface_key != Some(key)
                && (!animating || self.surface_key.is_none())
                && self.retry.ready()
            {
                match self.rebuild_geometry_surfaces(compositor, gfx, rw, rh, rr, dpi) {
                    Ok(()) => {
                        self.surface_key = Some(key);
                        self.retry.on_success();
                    }
                    Err(error) => {
                        // Keep the previous surfaces and retry with backoff:
                        // neither every frame nor suppressed forever.
                        self.retry.on_failure();
                        opentaskbar_core::log::warn(format!(
                            "glass surface rebuild failed: {error}"
                        ));
                    }
                }
            }
        }

        /// Applies the rounded clip geometry only when it changed (cheap, no surface work).
        fn apply_geometry(&mut self, w_px: f32, h_px: f32, radius_px: f32) -> WinResult<()> {
            let key = (
                w_px as u32,
                h_px as u32,
                radius_px.to_bits(),
                self.config.top_flush,
            );
            if self.last_geom == Some(key) {
                return Ok(());
            }
            self.last_geom = None;
            if self.config.top_flush {
                // Top-flush capsule (Dynamic Island): shift the rounded rect upward by `radius_px`
                // so the top edge is crisp & flat against the monitor bezel while bottom corners curve.
                self.geom.SetOffset(Vector2 {
                    X: 0.0,
                    Y: -radius_px,
                })?;
                self.geom.SetSize(Vector2 {
                    X: w_px,
                    Y: h_px + radius_px,
                })?;
            } else {
                self.geom.SetOffset(Vector2 { X: 0.0, Y: 0.0 })?;
                self.geom.SetSize(Vector2 { X: w_px, Y: h_px })?;
            }
            self.geom.SetCornerRadius(Vector2 {
                X: radius_px,
                Y: radius_px,
            })?;
            self.last_geom = Some(key);
            Ok(())
        }

        fn sync_shadow_visibility(&self) -> WinResult<()> {
            // Top-flush capsules (Dynamic Island) occupy an exact `w_px × h_px` HWND:
            // hiding both drop-shadow visuals eliminates the halo that would otherwise bleed
            // into the transparent bottom corner cutouts and get hard-clipped by DWM.
            let visible = self.config.shadows_visible();
            self.shadow_lift_visual.SetIsVisible(visible)?;
            self.shadow_contact_visual.SetIsVisible(visible)?;
            Ok(())
        }

        fn rebuild_geometry_surfaces(
            &mut self,
            compositor: &Compositor,
            gfx: &CompositionGraphicsDevice,
            w_px: f32,
            h_px: f32,
            radius_px: f32,
            dpi: f32,
        ) -> WinResult<()> {
            let sz = Size {
                Width: w_px,
                Height: h_px,
            };
            let pill_surf = gfx.CreateDrawingSurface(
                sz,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                DirectXAlphaMode::Premultiplied,
            )?;
            let pill_surf_guard = {
                let s = pill_surf.clone();
                CloseGuard::new(move || {
                    let _ = s.Close();
                })
            };
            upload_pill_mask(&pill_surf, w_px, h_px, radius_px, self.config.top_flush)?;
            let pill_brush = compositor.CreateSurfaceBrushWithSurface(&pill_surf)?;
            let pill_brush_guard = {
                let b = pill_brush.clone();
                CloseGuard::new(move || {
                    let _ = b.SetSurface(None);
                    let _ = b.Close();
                })
            };
            pill_brush.SetStretch(CompositionStretch::Fill)?;

            self.drop_shadow_lift.SetMask(&pill_brush)?;
            self.drop_shadow_lift.SetBlurRadius(28.0 * dpi)?;
            self.drop_shadow_lift.SetOffset(Vector3 {
                X: 0.0,
                Y: if self.config.top_flush {
                    8.0 * dpi
                } else {
                    10.0 * dpi
                },
                Z: 0.0,
            })?;

            self.drop_shadow_contact.SetMask(&pill_brush)?;
            self.drop_shadow_contact.SetBlurRadius(6.0 * dpi)?;
            self.drop_shadow_contact.SetOffset(Vector3 {
                X: 0.0,
                Y: 2.0 * dpi,
                Z: 0.0,
            })?;
            self.sync_shadow_visibility()?;
            pill_brush_guard.disarm();
            pill_surf_guard.disarm();
            if let Some(old_brush) = self.pill_brush.replace(pill_brush) {
                let _ = old_brush.SetSurface(None);
                let _ = old_brush.Close();
            }
            if let Some(old_surf) = self.pill_mask_surface.replace(pill_surf) {
                let _ = old_surf.Close();
            }

            let pad = self.overlay_padding(dpi);
            let overlay_surf = gfx.CreateDrawingSurface(
                Size {
                    Width: w_px + 2.0 * pad,
                    Height: h_px + 2.0 * pad,
                },
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                DirectXAlphaMode::Premultiplied,
            )?;
            let overlay_surf_guard = {
                let s = overlay_surf.clone();
                CloseGuard::new(move || {
                    let _ = s.Close();
                })
            };
            let overlay_brush = compositor.CreateSurfaceBrushWithSurface(&overlay_surf)?;
            let overlay_brush_guard = {
                let b = overlay_brush.clone();
                CloseGuard::new(move || {
                    let _ = b.SetSurface(None);
                    let _ = b.Close();
                })
            };
            overlay_brush.SetStretch(CompositionStretch::Fill)?;
            self.redraw_static_rim(&overlay_surf, w_px, h_px, radius_px, dpi)?;
            self.rim_overlay_visual.SetBrush(&overlay_brush)?;
            overlay_brush_guard.disarm();
            overlay_surf_guard.disarm();
            if let Some(old_brush) = self.overlay_brush.replace(overlay_brush) {
                let _ = old_brush.SetSurface(None);
                let _ = old_brush.Close();
            }
            if let Some(old_surf) = self.rim_overlay_surface.replace(overlay_surf) {
                let _ = old_surf.Close();
            }
            if self
                .rebuild_glint(compositor, gfx, sz, radius_px, dpi)
                .is_err()
            {
                let _ = self.glint_visual.SetBrush(None);
                self.close_glint();
            }
            Ok(())
        }

        fn close_glint(&mut self) {
            if let Some(brush) = self.glint_brush.take() {
                let _ = brush.Close();
            }
            if let Some(factory) = self.glint_factory.take() {
                let _ = factory.Close();
            }
            if let Some(brush) = self.rim_mask_brush.take() {
                let _ = brush.SetSurface(None);
                let _ = brush.Close();
            }
            if let Some(surf) = self.rim_mask_surface.take() {
                let _ = surf.Close();
            }
        }

        fn rebuild_glint(
            &mut self,
            compositor: &Compositor,
            gfx: &CompositionGraphicsDevice,
            sz: Size,
            radius_px: f32,
            dpi: f32,
        ) -> WinResult<()> {
            let p = self.config;
            if !p.pointer_light || p.edge_glow <= 0.05 || p.rim_style == GlassRimStyle::None {
                self.glint_visual.SetBrush(None)?;
                self.close_glint();
                return Ok(());
            }
            let Size {
                Width: w_px,
                Height: h_px,
            } = sz;
            let rim_surf = gfx.CreateDrawingSurface(
                sz,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                DirectXAlphaMode::Premultiplied,
            )?;
            let rim_surf_guard = {
                let s = rim_surf.clone();
                CloseGuard::new(move || {
                    let _ = s.Close();
                })
            };
            upload_razor_rim_mask(&rim_surf, w_px, h_px, radius_px, dpi, self.config.top_flush)?;
            let mask = compositor.CreateSurfaceBrushWithSurface(&rim_surf)?;
            let mask_guard = {
                let b = mask.clone();
                CloseGuard::new(move || {
                    let _ = b.SetSurface(None);
                    let _ = b.Close();
                })
            };
            mask.SetStretch(CompositionStretch::Fill)?;
            let rim_mask_param: IGraphicsEffectSource =
                CompositionEffectSourceParameter::Create(&HSTRING::from("RimMask"))?.cast()?;
            let edge_light = SceneLightingEffect::new()?;
            edge_light.SetName(&HSTRING::from("RazorEdgeLight"))?;
            edge_light.SetAmbientAmount(0.0)?;
            edge_light.SetDiffuseAmount(0.85 * p.edge_glow)?;
            edge_light.SetSpecularAmount(0.80 * p.edge_glow)?;
            edge_light.SetSpecularShine(28.0)?;
            edge_light.SetReflectanceModel(SceneLightingEffectReflectanceModel::BlinnPhong)?;
            let light_src: IGraphicsEffectSource = edge_light.cast()?;

            let masked_light: IGraphicsEffect = IGraphicsEffect::from(ArithmeticCompositeEffect {
                name: RefCell::new(HSTRING::from("MaskedEdgeLight")),
                c1: 1.0,
                c2: 0.0,
                c3: 0.0,
                c4: 0.0,
                source1: IGraphicsEffect::from(GlintCoverage { source: light_src }).cast()?,
                source2: rim_mask_param,
            });

            let factory = compositor.CreateEffectFactory(&masked_light)?;
            let factory_guard = {
                let f = factory.clone();
                CloseGuard::new(move || {
                    let _ = f.Close();
                })
            };
            let brush = factory.CreateBrush()?;
            let brush_guard = {
                let b = brush.clone();
                CloseGuard::new(move || {
                    let _ = b.Close();
                })
            };
            brush.SetSourceParameter(&HSTRING::from("RimMask"), &mask)?;
            let visual_brush: CompositionBrush = brush.cast()?;
            self.glint_visual.SetBrush(&visual_brush)?;
            self.close_glint();
            self.glint_brush = Some(brush);
            self.glint_factory = Some(factory);
            self.rim_mask_brush = Some(mask);
            self.rim_mask_surface = Some(rim_surf);
            brush_guard.disarm();
            factory_guard.disarm();
            mask_guard.disarm();
            rim_surf_guard.disarm();
            Ok(())
        }

        fn redraw_static_rim(
            &self,
            surf: &CompositionDrawingSurface,
            w: f32,
            h: f32,
            r: f32,
            dpi: f32,
        ) -> WinResult<()> {
            let interop: ICompositionDrawingSurfaceInterop = surf.cast()?;
            let mut offset = WinPoint::default();
            let dc: ID2D1DeviceContext = unsafe { interop.BeginDraw(None, &mut offset)? };
            let pad = self.overlay_padding(dpi);
            let ox = offset.x as f32 + pad;
            let oy = offset.y as f32 + pad;
            let style = self.config.rim_style;
            let noise = self.config.noise;
            let optics = self.config.optics;
            let frosted_rim = self.config.frosted.and_then(|body| body.rim);
            let is_dark = self.config.is_dark;
            let top_flush = self.config.top_flush;
            let edge_scale = (self.config.edge_glow / 0.88).clamp(0.0, 1.35);
            let (rim_r, rim_g, rim_b) = match self.config.rim_rgb {
                Some(rim) => blend_with_white(rim, 0.65),
                None => (255, 255, 255),
            };

            // EndDraw must run even if a gradient/brush creation fails below,
            // otherwise the surface stays locked and every later repaint fails.
            // Move `dc` into the draw closure so it is released before `EndDraw`.
            crate::d2d::with_surface_draw(
                move || unsafe {
                    let dc = dc;
                    dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    dc.Clear(Some(&rgba_f(0, 0, 0, 0.0)));

                    if let Some(optics) = optics.or(frosted_rim) {
                        if edge_scale > 0.01 && style != GlassRimStyle::None {
                            draw_rim_light(&dc, (ox, oy), (w, h), r, dpi, optics, edge_scale)?;
                        }
                        return Ok(());
                    }
                    if noise > 0.01 {
                        draw_frosted_grain(&dc, (ox, oy), (w, h), r, top_flush, noise)?;
                    }
                    if edge_scale > 0.01 && style != GlassRimStyle::None {
                        let top_shift = if top_flush { -r } else { 0.0 };
                        // Subtle whisper of top atmospheric glass sheen.
                        let sheen_stops = [
                            D2D1_GRADIENT_STOP {
                                position: 0.0,
                                color: rgba_f(
                                    rim_r,
                                    rim_g,
                                    rim_b,
                                    if is_dark { 0.055 } else { 0.18 } * edge_scale,
                                ),
                            },
                            D2D1_GRADIENT_STOP {
                                position: 0.34,
                                color: rgba_f(rim_r, rim_g, rim_b, 0.0),
                            },
                            D2D1_GRADIENT_STOP {
                                position: 1.0,
                                color: rgba_f(0, 0, 0, 0.0),
                            },
                        ];
                        let sheen_coll = dc.CreateGradientStopCollection(
                            &sheen_stops,
                            D2D1_COLOR_SPACE_SRGB,
                            D2D1_COLOR_SPACE_SRGB,
                            D2D1_BUFFER_PRECISION_8BPC_UNORM,
                            D2D1_EXTEND_MODE_CLAMP,
                            D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
                        )?;
                        let sheen_brush = dc.CreateLinearGradientBrush(
                            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                                startPoint: Vector2 { X: ox, Y: oy },
                                endPoint: Vector2 { X: ox, Y: oy + h },
                            },
                            None,
                            &sheen_coll,
                        )?;
                        let body_rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: ox,
                                top: oy + top_shift,
                                right: ox + w,
                                bottom: oy + h,
                            },
                            radiusX: r,
                            radiusY: r,
                        };
                        if r == 0.0 {
                            dc.FillRectangle(&body_rr.rect, &sheen_brush);
                        } else {
                            dc.FillRoundedRectangle(&body_rr, &sheen_brush);
                        }

                        // Razor-clean 1.0 px architectural glass cut.
                        let rim_stops = [
                            D2D1_GRADIENT_STOP {
                                position: 0.0,
                                color: rgba_f(
                                    rim_r,
                                    rim_g,
                                    rim_b,
                                    if is_dark { 0.54 } else { 0.88 } * edge_scale,
                                ),
                            },
                            D2D1_GRADIENT_STOP {
                                position: 0.30,
                                color: rgba_f(
                                    rim_r,
                                    rim_g,
                                    rim_b,
                                    if is_dark { 0.18 } else { 0.42 } * edge_scale,
                                ),
                            },
                            D2D1_GRADIENT_STOP {
                                position: 0.65,
                                color: rgba_f(
                                    rim_r,
                                    rim_g,
                                    rim_b,
                                    if is_dark { 0.12 } else { 0.28 } * edge_scale,
                                ),
                            },
                            D2D1_GRADIENT_STOP {
                                position: 1.0,
                                color: rgba_f(
                                    rim_r,
                                    rim_g,
                                    rim_b,
                                    if is_dark { 0.32 } else { 0.64 } * edge_scale,
                                ),
                            },
                        ];
                        let gradient_stops = [
                            D2D1_GRADIENT_STOP {
                                position: 0.0,
                                color: rgba_f(255, 255, 255, 216.0 / 255.0),
                            },
                            D2D1_GRADIENT_STOP {
                                position: 0.32,
                                color: rgba_f(255, 255, 255, 80.0 / 255.0),
                            },
                            D2D1_GRADIENT_STOP {
                                position: 1.0,
                                color: rgba_f(255, 255, 255, 36.0 / 255.0),
                            },
                        ];
                        if pad > 0.0 {
                            for (width, alpha) in
                                [(2.0, 0.018), (1.45, 0.026), (0.9, 0.048), (0.45, 0.075)]
                            {
                                let glow = dc.CreateSolidColorBrush(
                                    &rgba_f(rim_r, rim_g, rim_b, alpha * edge_scale),
                                    None,
                                )?;
                                dc.DrawRoundedRectangle(&body_rr, &glow, pad * width, None);
                            }
                        }
                        let gradient_rim = style == GlassRimStyle::GradientRim;
                        let stroke_dips = if gradient_rim { 1.25 } else { 1.0 };
                        let stroke_w = (stroke_dips * dpi).max(1.0);
                        let inset = stroke_w * 0.5;
                        let rim_coll = dc.CreateGradientStopCollection(
                            if gradient_rim {
                                &gradient_stops[..]
                            } else {
                                &rim_stops[..]
                            },
                            D2D1_COLOR_SPACE_SRGB,
                            D2D1_COLOR_SPACE_SRGB,
                            D2D1_BUFFER_PRECISION_8BPC_UNORM,
                            D2D1_EXTEND_MODE_CLAMP,
                            D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
                        )?;
                        let rim_brush = dc.CreateLinearGradientBrush(
                            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                                startPoint: Vector2 {
                                    X: ox,
                                    Y: if gradient_rim {
                                        oy + top_shift + inset
                                    } else {
                                        oy
                                    },
                                },
                                endPoint: Vector2 {
                                    X: if gradient_rim { ox } else { ox + w * 0.45 },
                                    Y: oy + h - if gradient_rim { inset } else { 0.0 },
                                },
                            },
                            None,
                            &rim_coll,
                        )?;
                        let rim_rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: ox + inset,
                                top: oy + top_shift + inset,
                                right: ox + w - inset,
                                bottom: oy + h - inset,
                            },
                            radiusX: (r - inset).max(0.0),
                            radiusY: (r - inset).max(0.0),
                        };
                        if r == 0.0 {
                            dc.DrawRectangle(&rim_rr.rect, &rim_brush, stroke_w, None);
                        } else {
                            dc.DrawRoundedRectangle(&rim_rr, &rim_brush, stroke_w, None);
                        }
                    }
                    Ok(())
                },
                || unsafe { interop.EndDraw() },
            )
        }
    }

    /// Uploads the directional rim light of a clear look. Runs once per size change.
    fn draw_rim_light(
        dc: &ID2D1DeviceContext,
        (ox, oy): (f32, f32),
        (w, h): (f32, f32),
        radius: f32,
        dpi: f32,
        optics: super::ClearOptics,
        strength: f32,
    ) -> WinResult<()> {
        let size = D2D_SIZE_U {
            width: w as u32,
            height: h as u32,
        };
        let pixels =
            super::optics::rim_light_bgra((size.width, size.height), radius, dpi, optics, strength);
        let properties = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let target: &ID2D1RenderTarget = dc;
        // SAFETY: `pixels` holds `width * height` BGRA values and the caller owns an
        // active BeginDraw session for this context.
        unsafe {
            let bitmap = target.CreateBitmap(
                size,
                Some(pixels.as_ptr().cast()),
                size.width * 4,
                &properties,
            )?;
            target.DrawBitmap(
                &bitmap,
                Some(&D2D_RECT_F {
                    left: ox,
                    top: oy,
                    right: ox + w,
                    bottom: oy + h,
                }),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                None,
            );
        }
        Ok(())
    }

    fn draw_frosted_grain(
        dc: &ID2D1DeviceContext,
        (ox, oy): (f32, f32),
        (w, h): (f32, f32),
        radius: f32,
        top_flush: bool,
        noise: f32,
    ) -> WinResult<()> {
        // SAFETY: the caller holds an active BeginDraw session for this context.
        unsafe {
            let white = dc.CreateSolidColorBrush(&rgba_f(255, 255, 255, 0.16 * noise), None)?;
            let black = dc.CreateSolidColorBrush(&rgba_f(0, 0, 0, 0.16 * noise), None)?;
            let mut seed = 0x8e31_bca7_u32;
            for row in (0..h as u32).step_by(3) {
                for column in (0..w as u32).step_by(3) {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    let x = (column + seed % 3) as f32;
                    let y = (row + (seed >> 4) % 3) as f32;
                    if x + 1.0 > w || y + 1.0 > h {
                        continue;
                    }
                    let dx = (radius - x.min(w - x - 1.0)).max(0.0);
                    let dy = (radius
                        - if top_flush {
                            h - y - 1.0
                        } else {
                            y.min(h - y - 1.0)
                        })
                    .max(0.0);
                    if dx * dx + dy * dy <= radius * radius {
                        let brush = if seed & 0x100 == 0 { &white } else { &black };
                        dc.FillRectangle(
                            &D2D_RECT_F {
                                left: ox + x,
                                top: oy + y,
                                right: ox + x + 1.0,
                                bottom: oy + y + 1.0,
                            },
                            brush,
                        );
                    }
                }
            }
        }
        Ok(())
    }

    fn upload_pill_mask(
        surface: &CompositionDrawingSurface,
        w_px: f32,
        h_px: f32,
        radius_px: f32,
        top_flush: bool,
    ) -> WinResult<()> {
        let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
        let mut offset = WinPoint::default();
        let dc: ID2D1DeviceContext = unsafe { interop.BeginDraw(None, &mut offset)? };
        let ox = offset.x as f32;
        let oy = offset.y as f32;
        let top_shift = if top_flush { -radius_px } else { 0.0 };
        crate::d2d::with_surface_draw(
            move || unsafe {
                let dc = dc;
                dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                dc.Clear(Some(&rgba_f(0, 0, 0, 0.0)));
                let white = dc.CreateSolidColorBrush(&rgba_f(255, 255, 255, 1.0), None)?;
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: ox,
                        top: oy + top_shift,
                        right: ox + w_px,
                        bottom: oy + h_px,
                    },
                    radiusX: radius_px,
                    radiusY: radius_px,
                };
                if radius_px == 0.0 {
                    dc.FillRectangle(&rr.rect, &white);
                } else {
                    dc.FillRoundedRectangle(&rr, &white);
                }
                Ok(())
            },
            || unsafe { interop.EndDraw() },
        )
    }

    fn upload_razor_rim_mask(
        surface: &CompositionDrawingSurface,
        w_px: f32,
        h_px: f32,
        radius_px: f32,
        dpi: f32,
        top_flush: bool,
    ) -> WinResult<()> {
        let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
        let mut offset = WinPoint::default();
        let dc: ID2D1DeviceContext = unsafe { interop.BeginDraw(None, &mut offset)? };
        let ox = offset.x as f32;
        let oy = offset.y as f32;
        let stroke_w = (1.35 * dpi).max(1.25);
        let inset = stroke_w * 0.5;
        let top_shift = if top_flush { -radius_px } else { 0.0 };
        crate::d2d::with_surface_draw(
            move || unsafe {
                let dc = dc;
                dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                dc.Clear(Some(&rgba_f(0, 0, 0, 0.0)));
                let white = dc.CreateSolidColorBrush(&rgba_f(255, 255, 255, 1.0), None)?;
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: ox + inset,
                        top: oy + top_shift + inset,
                        right: ox + w_px - inset,
                        bottom: oy + h_px - inset,
                    },
                    radiusX: (radius_px - inset).max(0.0),
                    radiusY: (radius_px - inset).max(0.0),
                };
                if radius_px == 0.0 {
                    dc.DrawRectangle(&rr.rect, &white, stroke_w, None);
                } else {
                    dc.DrawRoundedRectangle(&rr, &white, stroke_w, None);
                }
                Ok(())
            },
            || unsafe { interop.EndDraw() },
        )
    }

    /// Configures a `WS_EX_NOREDIRECTIONBITMAP` HWND so `HostBackdropBrush` samples the live
    /// desktop cleanly without DWM system-backdrop conflicts.
    pub fn configure_host_backdrop_window(hwnd: usize, is_dark: bool, glass_enabled: bool) {
        if hwnd == 0 {
            return;
        }
        use windows_sys::Win32::Foundation::HWND as SysHwnd;
        use windows_sys::Win32::Graphics::Dwm::{
            DWMWA_USE_IMMERSIVE_DARK_MODE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
        };
        use windows_sys::Win32::UI::Controls::MARGINS;
        const DWMWA_USE_HOSTBACKDROPBRUSH: u32 = 17;

        let hwnd = hwnd as SysHwnd;
        unsafe {
            let dark: u32 = u32::from(is_dark);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&dark as *const u32).cast(),
                size_of::<u32>() as u32,
            );
            let host_backdrop: u32 = u32::from(glass_enabled);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                (&host_backdrop as *const u32).cast(),
                size_of::<u32>() as u32,
            );
            let margins = if glass_enabled {
                MARGINS {
                    cxLeftWidth: -1,
                    cxRightWidth: -1,
                    cyTopHeight: -1,
                    cyBottomHeight: -1,
                }
            } else {
                MARGINS {
                    cxLeftWidth: 0,
                    cxRightWidth: 0,
                    cyTopHeight: 0,
                    cyBottomHeight: 0,
                }
            };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        }
    }

    /// Lightweight `IDCompositionDevice` (`topmost = true`) foreground surface paired with
    /// [`SpatialGlassHost`] (`topmost = false`) on popup windows (Menus, Flyouts, Previews).
    ///
    /// Draws premultiplied-alpha Direct2D content directly onto an `IDCompositionSurface` so the
    /// live Clear Crystal glass backdrop underneath shines through untouched.
    pub struct DCompForeground {
        // Declared in reverse dependency order so surfaces, visuals, and target
        // release before the owning `IDCompositionDevice`.
        spare: Option<windows::Win32::Graphics::DirectComposition::IDCompositionSurface>,
        surface: Option<windows::Win32::Graphics::DirectComposition::IDCompositionSurface>,
        opacity: Option<windows::Win32::Graphics::DirectComposition::IDCompositionVisual3>,
        root: windows::Win32::Graphics::DirectComposition::IDCompositionVisual,
        target: windows::Win32::Graphics::DirectComposition::IDCompositionTarget,
        device: windows::Win32::Graphics::DirectComposition::IDCompositionDevice,
        alpha: Option<f32>,
        surface_size: (u32, u32),
    }

    impl Drop for DCompForeground {
        fn drop(&mut self) {
            // Detach the foreground surface and visual tree from DWM and commit
            // before dropping the COM objects so DWM drops server-side surface and
            // target references immediately instead of holding them until HWND teardown.
            unsafe {
                let _ = self.root.SetContent(None);
                let _ = self.target.SetRoot(None);
                let _ = self.device.Commit();
            }
            self.surface = None;
            self.spare = None;
            self.opacity = None;
        }
    }

    impl DCompForeground {
        pub fn new(hwnd: usize) -> Option<Self> {
            if hwnd == 0 {
                return None;
            }
            Self::try_new(hwnd).ok()
        }

        fn try_new(hwnd: usize) -> WinResult<Self> {
            use windows::Win32::Graphics::DirectComposition::{
                DCompositionCreateDevice2, IDCompositionDevice,
            };

            let (_, d2d_device) = shared_d2d_resources()?;
            let device: IDCompositionDevice = unsafe { DCompositionCreateDevice2(&d2d_device)? };
            let target = unsafe { device.CreateTargetForHwnd(WinHwnd(hwnd as _), true)? };
            let root = unsafe { device.CreateVisual()? };
            unsafe {
                target.SetRoot(&root)?;
                device.Commit()?;
            }
            Ok(Self {
                spare: None,
                surface: None,
                opacity: root.cast().ok(),
                root,
                target,
                device,
                alpha: Some(1.0),
                surface_size: (0, 0),
            })
        }

        pub fn set_opacity(&mut self, alpha: f32) -> bool {
            if !alpha.is_finite() {
                return false;
            }
            let alpha = alpha.clamp(0.0, 1.0);
            if self.alpha == Some(alpha) {
                return false;
            }
            let Some(v) = &self.opacity else { return false };
            unsafe {
                if v.SetOpacity2(alpha).is_err() {
                    return false;
                }
                self.alpha = None;
                if self.device.Commit().is_err() {
                    return false;
                }
            }
            self.alpha = Some(alpha);
            true
        }
        /// Draws one premultiplied-alpha frame using `ID2D1DeviceContext` and commits to DWM.
        /// Keeps the device context DPI at `96.0` (matching `dock/dcomp.rs`) and applies `dpi`
        /// via the 2D transform matrix (`dpi` for DIP coordinates, or `1.0` for pixels) so
        /// `IDCompositionSurface::BeginDraw`'s pixel clip rect and `offset` are never corrupted.
        pub fn draw<F>(&mut self, w_px: u32, h_px: u32, dpi: f32, draw_fn: F) -> WinResult<()>
        where
            F: FnOnce(&ID2D1DeviceContext) -> WinResult<()>,
        {
            use windows::Win32::Graphics::Direct2D::D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE;
            use windows::Win32::Graphics::Dxgi::Common::{
                DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
            };
            use windows_numerics::Matrix3x2;

            let w = w_px.max(1);
            let h = h_px.max(1);
            let same_size = self.surface_size == (w, h);
            let surface = if same_size && let Some(spare) = self.spare.take() {
                spare
            } else {
                unsafe {
                    self.device.CreateSurface(
                        w,
                        h,
                        DXGI_FORMAT_B8G8R8A8_UNORM,
                        DXGI_ALPHA_MODE_PREMULTIPLIED,
                    )?
                }
            };
            let mut offset = WinPoint { x: 0, y: 0 };
            let dc: ID2D1DeviceContext = unsafe { surface.BeginDraw(None, &mut offset)? };
            unsafe {
                let scale = dpi.max(0.5);
                dc.SetDpi(96.0, 96.0);
                dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                dc.SetTransform(&Matrix3x2 {
                    M11: scale,
                    M12: 0.0,
                    M21: 0.0,
                    M22: scale,
                    M31: offset.x as f32,
                    M32: offset.y as f32,
                });
                dc.Clear(Some(&D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                }));
            }
            let draw_res = draw_fn(&dc);
            drop(dc);
            unsafe {
                surface.EndDraw()?;
                draw_res?;
                self.root.SetContent(&surface)?;
                if let Err(err) = self.device.Commit() {
                    match self.surface.as_ref() {
                        Some(old) => {
                            let _ = self.root.SetContent(old);
                        }
                        None => {
                            let _ = self.root.SetContent(None);
                        }
                    }
                    return Err(err);
                }
            }
            let previous = self.surface.replace(surface);
            self.spare = if same_size { previous } else { None };
            self.surface_size = (w, h);
            Ok(())
        }

        /// Uploads an already-rendered 32-bit premultiplied BGRA pixel buffer onto the DComp
        /// surface and commits to DWM. Handy for existing `ID2D1DCRenderTarget` DIB pipelines
        /// (Flyouts, Previews) so zero block-drawing code has to be duplicated.
        pub fn upload_bgra(&mut self, w_px: u32, h_px: u32, pixels: &[u8]) -> WinResult<()> {
            use windows::Win32::Graphics::Direct2D::Common::{
                D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
            };
            use windows::Win32::Graphics::Direct2D::{
                D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_BITMAP_PROPERTIES,
            };
            use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

            let pitch = w_px
                .checked_mul(4)
                .ok_or(windows::Win32::Foundation::E_INVALIDARG)?;
            let expected = (pitch as usize)
                .checked_mul(h_px as usize)
                .ok_or(windows::Win32::Foundation::E_INVALIDARG)?;
            if expected == 0 || pixels.len() < expected {
                return Err(windows::Win32::Foundation::E_INVALIDARG.into());
            }
            self.draw(w_px, h_px, 1.0, |dc| {
                let rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget = dc;
                let props = D2D1_BITMAP_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                };
                let size = windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                    width: w_px,
                    height: h_px,
                };
                let bmp =
                    unsafe { rt.CreateBitmap(size, Some(pixels.as_ptr().cast()), pitch, &props)? };
                let dst = D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w_px as f32,
                    bottom: h_px as f32,
                };
                unsafe {
                    rt.DrawBitmap(
                        &bmp,
                        Some(&dst),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                        None,
                    );
                }
                Ok(())
            })
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::SpatialGlassConfig;

    pub fn configure_host_backdrop_window(_hwnd: usize, _is_dark: bool, _glass_enabled: bool) {}

    pub struct DCompForeground;
    impl DCompForeground {
        pub fn set_opacity(&mut self, _alpha: f32) -> bool {
            false
        }
        pub fn new(_hwnd: usize) -> Option<Self> {
            None
        }
        pub fn upload_bgra(&mut self, _w_px: u32, _h_px: u32, _pixels: &[u8]) -> Result<(), ()> {
            Ok(())
        }
    }

    pub struct SpatialGlassHost {
        config: SpatialGlassConfig,
    }

    impl SpatialGlassHost {
        pub fn sync_rects(
            &mut self,
            _seg0: super::GlassRect,
            _seg1: Option<super::GlassRect>,
            _dpi: f32,
            _off: (f32, f32),
            _animating: bool,
        ) {
        }

        pub fn sync_rect_quantized(
            &mut self,
            x_px: f32,
            y_px: f32,
            w_px: f32,
            h_px: f32,
            radius_px: f32,
            dpi: f32,
            offset_x_px: f32,
            offset_y_px: f32,
            animating: bool,
        ) {
            let _ = (
                x_px,
                y_px,
                w_px,
                h_px,
                radius_px,
                dpi,
                offset_x_px,
                offset_y_px,
                animating,
            );
        }
        pub fn set_opacity(&mut self, _alpha: f32) -> bool {
            false
        }
        pub fn attach(_hwnd: usize, _is_topmost: bool, config: SpatialGlassConfig) -> Option<Self> {
            Some(Self { config })
        }
        pub fn is_enabled(&self) -> bool {
            self.config.enabled
        }
        pub fn apply_config(&mut self, config: SpatialGlassConfig) {
            self.config = config;
        }
        pub fn set_pointer(&mut self, _x_px: f32, _y_px: f32) {}
        pub fn clear_pointer(&mut self) {}
        pub fn pointer_light_enabled(&self) -> bool {
            self.config.enabled && self.config.pointer_light
        }
        pub fn set_pointer_light_intensity(&mut self, _alpha: f32) -> bool {
            false
        }
        pub fn set_root_offset(&self, _offset_x_px: f32, _offset_y_px: f32) {}
        #[allow(clippy::too_many_arguments)]
        pub fn sync_rect(
            &mut self,
            _x_px: f32,
            _y_px: f32,
            _w_px: f32,
            _h_px: f32,
            _radius_px: f32,
            _dpi: f32,
            _offset_x_px: f32,
            _offset_y_px: f32,
        ) {
        }
    }
}

pub use imp::{DCompForeground, SpatialGlassHost, configure_host_backdrop_window};
#[cfg(windows)]
pub use imp::{
    graphics_generation, release_shared_resources, release_thread_resources, shared_d2d_resources,
    shared_d3d11_device,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod diff_tests {
    use super::*;

    #[test]
    fn glass_rect_diff_tracks_position_size_and_radius() {
        let rect = GlassRect {
            x_px: 8.0,
            y_px: 16.0,
            w_px: 240.0,
            h_px: 56.0,
            radius_px: 28.0,
        };
        assert_eq!(rect, rect);
        assert_ne!(rect, GlassRect { x_px: 9.0, ..rect });
        assert_ne!(rect, GlassRect { y_px: 17.0, ..rect });
        assert_ne!(
            rect,
            GlassRect {
                w_px: 241.0,
                ..rect
            }
        );
        assert_ne!(rect, GlassRect { h_px: 57.0, ..rect });
        assert_ne!(
            rect,
            GlassRect {
                radius_px: 15.0,
                ..rect
            }
        );
    }

    #[test]
    fn glass_config_diff_tracks_rim_and_noise() {
        let config = SpatialGlassConfig::default_glass(true, 0.25);
        assert_eq!(config, SpatialGlassConfig::default_glass(true, 0.25));
        assert_ne!(
            config,
            SpatialGlassConfig {
                rim_style: GlassRimStyle::GradientRim,
                ..config
            }
        );
        assert_ne!(
            config,
            SpatialGlassConfig {
                noise: 0.12,
                ..config
            }
        );
        assert_ne!(
            config,
            SpatialGlassConfig {
                readability: 0.9,
                ..config
            }
        );
    }
}
