//! GPU-accelerated atmospheric background effects and palettes for Dynamic Island's
//! Weather and Clock widgets.
//!
//! Renders subtle, bounded-frame-rate Direct2D particle & celestial layers (rain +
//! splashes, storm lightning, rotating crystal snow + frost, time-of-day sun/moon arc,
//! stars + shooting star, layered cumulus clouds) that sit behind the foreground UI
//! and respect Notch/Floating corner clipping, Glass/Solid/Light contrast, and
//! reduced-motion policies.

use std::f32::consts::TAU;
use std::time::Instant;

use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_GRADIENT_STOP,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
    D2D1_COLOR_SPACE_SRGB, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, ID2D1Device,
    ID2D1DeviceContext, ID2D1GradientStopCollection1, ID2D1LinearGradientBrush, ID2D1PathGeometry,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectComposition::IDCompositionSurface;
use windows::core::Result;
use windows_numerics::{Matrix3x2, Vector2};

// Scene types, moods, and palettes now live in `opentaskbar-ui` (shared with
// the flyout layer); re-exported here so every `dynamic_island::*` path and
// the engine code below keep resolving unchanged.
use crate::design::Rgb;
use crate::dock::dcomp::DcompEngine;
use crate::widgets::media_ambient::{AmbientPalette, AmbientRenderMode};
pub use crate::widgets::telemetry::MarketTrend;
use crate::widgets::{WeatherKind, ai_provider_color_for_theme};
use opentaskbar_core::settings::SurfaceBackground;
pub use opentaskbar_ui::atmosphere::*;

/// Live pages and dock chips share Media's speed, intensity and idle policy.
/// Offline pages have no mesh, even if animation while paused is enabled.
pub(crate) fn live_ambient_mode(
    live: Option<crate::widgets::LiveAmbient>,
    settings: &opentaskbar_core::settings::DockSettings,
    visible: bool,
    os_animations: bool,
) -> crate::widgets::media_ambient::AmbientRenderMode {
    use crate::widgets::media_ambient::{AmbientModeInput, resolve_ambient_mode};
    resolve_ambient_mode(
        settings,
        AmbientModeInput {
            has_palette: live.is_some(),
            playing: live.is_some_and(|source| source.playing),
            os_animations,
            visible,
        },
    )
}

/// Ambient mesh and sky behind one full-size card outside the Island window.
pub(crate) struct CardBackdrop {
    pub(crate) palette: Option<AmbientPalette>,
    pub(crate) mode: AmbientRenderMode,
    pub(crate) scene: Option<AtmosphereScene>,
}

/// Opacity multiplier of the ambient mesh for a capsule background.
fn ambient_surface_scale(background: SurfaceBackground, is_dark: bool) -> f32 {
    match (background, is_dark) {
        (SurfaceBackground::Glass | SurfaceBackground::Unknown, true) => 0.56,
        (SurfaceBackground::Glass | SurfaceBackground::Unknown, false) => 0.38,
        (SurfaceBackground::Solid, true) => 0.62,
        (SurfaceBackground::Solid, false) => 0.40,
        (SurfaceBackground::TrueBlack, _) => 0.48,
        (SurfaceBackground::None, _) => 0.45,
    }
}

/// Picks the backdrop of `widget_id` with the policy the Island window applies to the same
/// expanded page (`DynamicIslandWindow::sync_media_ambient`), so the Dock's card matches it.
pub(crate) fn card_backdrop(
    runtime: &mut crate::widgets::WidgetRuntime,
    widget_id: &str,
    settings: &opentaskbar_core::settings::DockSettings,
    is_dark: bool,
    os_animations: bool,
) -> CardBackdrop {
    use crate::widgets::media_ambient::{AmbientModeInput, resolve_ambient_mode};

    let none = CardBackdrop {
        palette: None,
        mode: AmbientRenderMode::Disabled,
        scene: None,
    };
    if crate::platform::win32::forced_colors_enabled() {
        return none;
    }
    if crate::widgets::LivePlatform::from_widget_id(widget_id).is_some() {
        let live = runtime
            .chip_spec(widget_id, settings, is_dark)
            .live_ambient();
        // Live cards draw their own contrast veil, so their mesh is not dimmed further.
        return CardBackdrop {
            palette: live.map(|source| source.palette),
            mode: live_ambient_mode(live, settings, true, os_animations),
            scene: None,
        };
    }
    let dark_family = is_dark || settings.dynamic_island_background == SurfaceBackground::TrueBlack;
    let info = crate::widgets::telemetry::local_clock_info();
    let minutes_of_day = info.hour * 60 + info.minute;
    let (palette, scene) = match crate::widgets::registry::canonical_widget_id(widget_id) {
        "media" => (runtime.media_ambient_palette(), None),
        "weather" => {
            let kind = runtime
                .weather
                .lock()
                .map(|snapshot| snapshot.kind)
                .unwrap_or_default();
            (
                Some(weather_ambient_palette(kind, minutes_of_day)),
                Some(AtmosphereScene::Weather {
                    kind,
                    minutes_of_day,
                }),
            )
        }
        "clock" => (
            Some(clock_sky_palette(minutes_of_day)),
            Some(AtmosphereScene::Clock { minutes_of_day }),
        ),
        "prayer" => match runtime.prayer_period(settings) {
            Some(period) => (
                Some(prayer_ambient_palette(period, dark_family)),
                Some(AtmosphereScene::Prayer { period }),
            ),
            None => return none,
        },
        "awake" => {
            let mood = runtime.awake.snapshot(settings, Instant::now()).mood;
            (
                Some(caffeine_ambient_palette(mood, dark_family)),
                Some(AtmosphereScene::Caffeine { mood }),
            )
        }
        "calendar" => match crate::widgets::calendar::current_mood(settings) {
            Some(mood) => (
                Some(calendar_ambient_palette(mood, dark_family)),
                Some(AtmosphereScene::Calendar { mood }),
            ),
            None => return none,
        },
        _ => return none,
    };
    let mode = match scene {
        None => resolve_ambient_mode(
            settings,
            AmbientModeInput {
                has_palette: palette.is_some(),
                playing: runtime.is_media_playing(),
                os_animations,
                visible: true,
            },
        ),
        Some(scene)
            if scene.is_animated()
                && os_animations
                && crate::dock::layout::effective_animations_enabled(
                    settings.animations_enabled,
                    settings.focus_mode,
                ) =>
        {
            AmbientRenderMode::Animated {
                opacity: 0.92,
                cycle_secs: 20.0,
            }
        }
        Some(_) => AmbientRenderMode::Static { opacity: 0.85 },
    };
    let scale = ambient_surface_scale(settings.dynamic_island_background, is_dark);
    let dim = |opacity: f32| (opacity * scale).clamp(0.14, 0.64);
    let mode = match mode {
        AmbientRenderMode::Animated {
            opacity,
            cycle_secs,
        } => AmbientRenderMode::Animated {
            opacity: dim(opacity),
            cycle_secs,
        },
        AmbientRenderMode::Static { opacity } => AmbientRenderMode::Static {
            opacity: dim(opacity),
        },
        AmbientRenderMode::Disabled => AmbientRenderMode::Disabled,
    };
    CardBackdrop {
        palette,
        mode,
        scene,
    }
}

/// Active atmospheric scene behind the Dynamic Island Weather, Clock or Prayer page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtmosphereScene {
    Weather {
        kind: WeatherKind,
        minutes_of_day: u32,
    },
    Clock {
        minutes_of_day: u32,
    },
    /// Static six-period prayer sky: a fully cached single-draw surface with no particle
    /// simulation, timer ticks or per-frame redraws (see [`AtmosphereScene::is_animated`]).
    Prayer {
        period: crate::widgets::telemetry::PrayerPeriod,
    },
    /// Static Keep Awake espresso sky: like Prayer, drawn once per (mood, size, theme).
    Caffeine {
        mood: CaffeineMood,
    },
    /// Static four-mood calendar schedule backdrop: single-draw cached surface with zero idle
    /// timer ticks or per-frame redraws.
    Calendar {
        mood: crate::widgets::telemetry::CalendarMood,
    },
}

impl AtmosphereScene {
    /// Whether the scene needs the periodic animation timer and per-frame redraws.
    /// Weather and Clock keep their existing animation; Prayer, Caffeine and Calendar
    /// are static scenes drawn once per (state, size, theme) and reused so they never burn idle
    /// GPU/CPU on redraws.
    pub fn is_animated(&self) -> bool {
        !matches!(
            self,
            AtmosphereScene::Prayer { .. }
                | AtmosphereScene::Caffeine { .. }
                | AtmosphereScene::Calendar { .. }
        )
    }
}

fn cloud_colors(is_dark: bool) -> (Rgb, Rgb, Rgb) {
    let top_col = if is_dark {
        (0xf1, 0xf5, 0xf9)
    } else {
        (0xff, 0xff, 0xff)
    };
    let mid_col = if is_dark {
        (0xcb, 0xd5, 0xe1)
    } else {
        (0xdb, 0xea, 0xfe)
    };
    (top_col, mid_col, (0x64, 0x74, 0x8b))
}

/// Lightweight deterministic particle & celestial simulator for Dynamic Island.
pub(crate) struct IslandAtmosphereState {
    rng: u64,
    elapsed_secs: f32,
    last_tick: Option<Instant>,
    size_dips: (f32, f32),
    surface: Option<(IDCompositionSurface, u32, u32)>,
    /// Key of the last successfully drawn static (Prayer) sky: identical key means the
    /// retained surface already holds the exact pixels, so redraws are skipped entirely.
    static_cache: Option<(AtmosphereScene, u32, u32, bool)>,
    particles: Vec<Particle>,
    splashes: Vec<Splash>,
    meteor: Option<Meteor>,
    next_meteor_secs: f32,
    flash: f32,
    flash_stage: u8,
    next_flash_secs: f32,
    /// Reused cloud silhouettes and fills, so the 30 FPS cloudy sky stops
    /// rebuilding path geometries and gradient brushes every frame.
    clouds: CloudCache,
}

impl Default for IslandAtmosphereState {
    fn default() -> Self {
        Self {
            rng: 0x5EED_CAFE_1234_9876,
            elapsed_secs: 0.0,
            last_tick: None,
            size_dips: (0.0, 0.0),
            surface: None,
            static_cache: None,
            particles: Vec::new(),
            splashes: Vec::new(),
            meteor: None,
            next_meteor_secs: 4.5,
            flash: 0.0,
            flash_stage: 0,
            next_flash_secs: 3.5,
            clouds: CloudCache::default(),
        }
    }
}

impl IslandAtmosphereState {
    fn next_f32(&mut self) -> f32 {
        // SplitMix64 step -> [0.0, 1.0).
        self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        ((z >> 40) as f32) / ((1u32 << 24) as f32)
    }

    pub(crate) fn reset_clock(&mut self) {
        self.last_tick = None;
    }

    pub(crate) fn release_surface(&mut self) {
        self.surface = None;
        self.static_cache = None;
        self.last_tick = None;
        self.clouds = CloudCache::default();
    }

    fn ensure_particles(&mut self, w: f32, h: f32) {
        if (self.size_dips.0 - w).abs() < 1.0
            && (self.size_dips.1 - h).abs() < 1.0
            && !self.particles.is_empty()
        {
            return;
        }
        self.size_dips = (w, h);
        self.splashes.clear();
        let count = if h < 80.0 { 22 } else { 42 };
        self.particles.clear();
        self.particles.reserve(count);
        for i in 0..count {
            let depth = if i % 3 == 0 {
                1.0
            } else if i % 2 == 0 {
                0.65
            } else {
                0.38
            };
            let x = self.next_f32() * w;
            let y = self.next_f32() * h;
            let speed = 0.55 + depth * 0.75 + self.next_f32() * 0.25;
            let phase = self.next_f32() * TAU;
            self.particles.push(Particle {
                x,
                y,
                depth,
                radius: 0.7 + depth * 1.5,
                speed,
                phase,
                length: 7.0 + depth * 10.0,
            });
        }
    }

    pub(crate) fn step(&mut self, scene: AtmosphereScene, w: f32, h: f32) {
        if !scene.is_animated() {
            // Static prayer skies never simulate particles or advance time; their
            // surface is drawn once and cached by `render_surface`.
            return;
        }
        self.ensure_particles(w, h);
        let now = Instant::now();
        let dt = self
            .last_tick
            .map_or(1.0 / 30.0, |prev| now.duration_since(prev).as_secs_f32())
            .clamp(0.001, 0.05);
        self.last_tick = Some(now);
        self.elapsed_secs += dt;

        match scene {
            AtmosphereScene::Weather {
                kind: kind @ (WeatherKind::Rain | WeatherKind::Storm),
                ..
            } => {
                let is_storm = kind == WeatherKind::Storm;
                let compact_scale = if h < 80.0 { 0.55 } else { 1.0 };
                let base_speed = (if is_storm { 165.0 } else { 115.0 }) * compact_scale;
                let slant = if is_storm { 0.26 } else { 0.19 };
                for idx in 0..self.particles.len() {
                    let mut p = self.particles[idx];
                    p.x -= base_speed * slant * p.speed * dt;
                    p.y += base_speed * p.speed * dt;
                    if p.y > h {
                        if p.depth > 0.8 && self.splashes.len() < 12 && self.next_f32() < 0.38 {
                            let max_r = 4.5 + self.next_f32() * 4.5;
                            self.splashes.push(Splash {
                                x: p.x,
                                r: 1.0,
                                max_r,
                                alpha: 0.34,
                            });
                        }
                        p.y = -14.0;
                        p.x = self.next_f32() * (w + 56.0);
                    }
                    if p.x < -16.0 {
                        p.x = w + 14.0;
                    }
                    self.particles[idx] = p;
                }
                self.splashes.retain_mut(|s| {
                    s.r += 11.0 * dt;
                    s.alpha *= 0.14_f32.powf(dt);
                    s.alpha >= 0.02 && s.r <= s.max_r
                });
                if is_storm {
                    self.next_flash_secs -= dt;
                    if self.next_flash_secs <= 0.0 {
                        self.flash = 0.26;
                        self.flash_stage = 1;
                        self.next_flash_secs = 4.0 + self.next_f32() * 5.0;
                    }
                    if self.flash_stage == 1 && self.flash < 0.08 {
                        self.flash = 0.18;
                        self.flash_stage = 0;
                    }
                    if self.flash > 0.004 {
                        self.flash *= 0.015_f32.powf(dt);
                    } else {
                        self.flash = 0.0;
                    }
                } else {
                    self.flash = 0.0;
                }
            }
            AtmosphereScene::Weather {
                kind: WeatherKind::Snow,
                ..
            } => {
                let compact_scale = if h < 80.0 { 0.65 } else { 1.0 };
                for idx in 0..self.particles.len() {
                    let mut p = self.particles[idx];
                    p.phase += dt * (0.45 + p.depth * 0.35);
                    p.y += (7.0 + p.depth * 10.0) * compact_scale * dt;
                    p.x += (2.8 + p.phase.sin() * (4.5 + p.depth * 4.5)) * dt;
                    if p.y > h + 12.0 {
                        p.y = -12.0;
                        p.x = self.next_f32() * w;
                    }
                    if p.x > w + 12.0 {
                        p.x = -12.0;
                    }
                    self.particles[idx] = p;
                }
            }
            AtmosphereScene::Weather {
                kind: WeatherKind::Clear | WeatherKind::Cloudy,
                ..
            } => {
                for p in &mut self.particles {
                    p.phase += dt * (0.45 + p.speed * 0.30);
                }
            }
            AtmosphereScene::Clock { minutes_of_day } => {
                let hour = (minutes_of_day % 1440) as f32 / 60.0;
                let is_night = !(5.5..20.0).contains(&hour);
                for p in &mut self.particles {
                    p.phase += dt * (0.45 + p.speed * 0.35);
                    if !is_night {
                        p.x += 2.6 * p.speed * dt;
                        if p.x > w + 10.0 {
                            p.x = -10.0;
                        }
                    }
                }
                if is_night && h > 80.0 {
                    self.next_meteor_secs -= dt;
                    if self.meteor.is_none() && self.next_meteor_secs <= 0.0 {
                        let mx = w * (0.55 + self.next_f32() * 0.35);
                        let my = 12.0 + self.next_f32() * 38.0;
                        self.meteor = Some(Meteor {
                            x: mx,
                            y: my,
                            vx: -140.0,
                            vy: 54.0,
                            life: 0.75,
                        });
                        self.next_meteor_secs = 5.5 + self.next_f32() * 5.5;
                    }
                    if let Some(mut m) = self.meteor {
                        m.x += m.vx * dt;
                        m.y += m.vy * dt;
                        m.life -= dt;
                        self.meteor = (m.life > 0.0).then_some(m);
                    }
                } else {
                    self.meteor = None;
                }
            }
            // Prayer, Caffeine and Calendar skies are static: the early `is_animated`
            // return above keeps these arms unreachable, but they stay explicit so the scene set
            // stays exhaustive.
            AtmosphereScene::Prayer { .. }
            | AtmosphereScene::Caffeine { .. }
            | AtmosphereScene::Calendar { .. } => {}
        }
    }

    /// Renders the current atmospheric frame onto a reused DirectComposition surface
    /// (preserving DirectComposition's atlas `offset` in the DPI transform so frames
    /// never disappear into off-tile atlas coordinates).
    pub(crate) fn render_surface(
        &mut self,
        dcomp: &DcompEngine,
        scene: AtmosphereScene,
        width_dips: f32,
        height_dips: f32,
        dpi: f32,
        is_dark: bool,
    ) -> Result<IDCompositionSurface> {
        let w = width_dips.max(1.0);
        let h = height_dips.max(1.0);
        let is_static = !scene.is_animated();
        let dpi = dpi.max(0.5);
        let w_px = (w * dpi).ceil().max(1.0) as u32;
        let h_px = (h * dpi).ceil().max(1.0) as u32;
        // Static prayer skies: on a key match the retained surface already holds the
        // exact pixels, so skip BeginDraw/EndDraw and every redundant D2D stroke. Only
        // a key miss (period change, resize, DPI or theme flip, device replacement) pays
        // for one redraw.
        if is_static
            && self.static_cache.is_some_and(|(cached, sw, sh, dark)| {
                cached == scene && sw == w_px && sh == h_px && dark == is_dark
            })
            && let Some((existing, sw, sh)) = &self.surface
            && *sw == w_px
            && *sh == h_px
        {
            return Ok(existing.clone());
        }
        if !is_static {
            self.ensure_particles(w, h);
        }
        let surface = match &self.surface {
            Some((existing, sw, sh)) if *sw == w_px && *sh == h_px => existing.clone(),
            _ => {
                // SAFETY: `dcomp.dcomp_device` is live on the owning UI thread.
                let created = unsafe {
                    dcomp.dcomp_device.CreateSurface(
                        w_px,
                        h_px,
                        windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
                        windows::Win32::Graphics::Dxgi::Common::DXGI_ALPHA_MODE_PREMULTIPLIED,
                    )?
                };
                self.surface = Some((created.clone(), w_px, h_px));
                created
            }
        };

        let elapsed = self.elapsed_secs;
        let particles = &self.particles;
        let splashes = &self.splashes;
        let meteor = self.meteor;
        let flash = self.flash;
        let clouds = &mut self.clouds;

        // SAFETY: `surface` is a valid DComp surface created by `dcomp.dcomp_device`.
        let mut offset = windows::Win32::Foundation::POINT::default();
        let dc: ID2D1DeviceContext = unsafe { surface.BeginDraw(None, &raw mut offset)? };
        let draw_res = unsafe {
            dc.SetDpi(96.0, 96.0);
            dc.SetTransform(&Matrix3x2 {
                M11: dpi,
                M12: 0.0,
                M21: 0.0,
                M22: dpi,
                M31: offset.x as f32,
                M32: offset.y as f32,
            });
            dc.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            // One solid brush per frame, recoloured per particle with `SetColor`,
            // instead of one COM brush allocation per drop, flake, star or mote.
            match dc.CreateSolidColorBrush(&rgba(0, 0, 0, 0.0), None) {
                Err(error) => Err(error),
                Ok(brush) => match scene {
                    AtmosphereScene::Weather {
                        kind: kind @ (WeatherKind::Rain | WeatherKind::Storm),
                        ..
                    } => draw_rain(
                        &dc,
                        &brush,
                        w,
                        h,
                        is_dark,
                        kind == WeatherKind::Storm,
                        particles,
                        splashes,
                        flash,
                    ),
                    AtmosphereScene::Weather {
                        kind: WeatherKind::Snow,
                        ..
                    } => draw_snow(&dc, &brush, w, h, is_dark, particles),
                    AtmosphereScene::Weather {
                        kind: WeatherKind::Clear,
                        minutes_of_day,
                    } => draw_clear_weather(
                        dcomp,
                        &dc,
                        &brush,
                        w,
                        h,
                        is_dark,
                        minutes_of_day,
                        elapsed,
                        particles,
                    ),
                    AtmosphereScene::Weather {
                        kind: WeatherKind::Cloudy,
                        minutes_of_day,
                    } => draw_clouds(
                        dcomp,
                        &dc,
                        &brush,
                        clouds,
                        w,
                        h,
                        is_dark,
                        minutes_of_day,
                        elapsed,
                    ),
                    AtmosphereScene::Clock { minutes_of_day } => draw_clock_sky(
                        dcomp,
                        &dc,
                        &brush,
                        w,
                        h,
                        is_dark,
                        minutes_of_day,
                        particles,
                        meteor,
                    ),
                    AtmosphereScene::Prayer { period } => {
                        draw_prayer_sky(dcomp, &dc, w, h, is_dark, period)
                    }
                    AtmosphereScene::Caffeine { mood } => {
                        draw_caffeine_sky(dcomp, &dc, w, h, is_dark, mood)
                    }
                    AtmosphereScene::Calendar { mood } => {
                        draw_calendar_sky(dcomp, &dc, w, h, is_dark, mood)
                    }
                },
            }
        };
        let end_res = unsafe { surface.EndDraw() };
        draw_res?;
        end_res?;
        if is_static {
            // Mark the static sky valid only after a fully successful draw.
            self.static_cache = Some((scene, w_px, h_px, is_dark));
        }
        Ok(surface)
    }
}

unsafe fn make_stops(
    dc: &ID2D1DeviceContext,
    stops: &[D2D1_GRADIENT_STOP],
) -> Result<ID2D1GradientStopCollection1> {
    unsafe {
        dc.CreateGradientStopCollection(
            stops,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_BUFFER_PRECISION_8BPC_UNORM,
            D2D1_EXTEND_MODE_CLAMP,
            D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
        )
    }
}

/// Keep Awake island sky: a warm crema bloom plus the espresso motif enlarged in the
/// trailing pocket. Static, so it is drawn once per mood/size/theme and then reused.
unsafe fn draw_caffeine_sky(
    dcomp: &DcompEngine,
    dc: &ID2D1DeviceContext,
    w: f32,
    h: f32,
    is_dark: bool,
    mood: CaffeineMood,
) -> Result<()> {
    let pal = caffeine_ambient_palette(mood, is_dark);
    let compact = h < 80.0;
    let scale = if compact { 1.35 } else { 2.6 };
    let cx = w - (if compact { 22.0 } else { 46.0 });
    let cy = if compact {
        h * 0.5
    } else {
        (h * 0.42).min(64.0)
    };
    // SAFETY: drawing happens inside the caller's BeginDraw/EndDraw on `dc`, and the
    // transform is restored before returning, including on motif failure.
    unsafe {
        let bloom = if mood.is_active() {
            if is_dark { 0.30 } else { 0.24 }
        } else if is_dark {
            0.14
        } else {
            0.10
        };
        draw_radial_glow(
            dc,
            cx,
            cy,
            11.0 * scale * 1.6,
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(pal.accent.0, pal.accent.1, pal.accent.2, bloom),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(pal.accent.0, pal.accent.1, pal.accent.2, 0.0),
                },
            ],
        )?;
        let mut previous = Matrix3x2::default();
        dc.GetTransform(&raw mut previous);
        // The island transform is a pure scale + translation (DPI and atlas offset).
        dc.SetTransform(&Matrix3x2 {
            M11: previous.M11 * scale,
            M12: 0.0,
            M21: 0.0,
            M22: previous.M22 * scale,
            M31: previous.M31 + cx * previous.M11,
            M32: previous.M32 + cy * previous.M22,
        });
        let motif = crate::dock::dcomp::draw_atmosphere_motif(
            &dcomp.d2d_factory,
            dc,
            0.0,
            0.0,
            SurfaceAtmosphere::Caffeine(mood),
            pal,
            is_dark,
            0.26,
        );
        dc.SetTransform(&raw const previous);
        motif
    }
}

unsafe fn draw_radial_glow(
    dc: &ID2D1DeviceContext,
    cx: f32,
    cy: f32,
    radius: f32,
    stops: &[D2D1_GRADIENT_STOP],
) -> Result<()> {
    unsafe {
        let col = make_stops(dc, stops)?;
        let brush = dc.CreateRadialGradientBrush(
            &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 { X: cx, Y: cy },
                gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                radiusX: radius,
                radiusY: radius,
            },
            None,
            &col,
        )?;
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: radius,
                radiusY: radius,
            },
            &brush,
        );
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_rain(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    w: f32,
    h: f32,
    is_dark: bool,
    is_storm: bool,
    particles: &[Particle],
    splashes: &[Splash],
    flash: f32,
) -> Result<()> {
    unsafe {
        let slant = if is_storm { 0.28 } else { 0.20 };
        let drop_rgb = if is_dark {
            (0xba, 0xe6, 0xfd)
        } else {
            (0x25, 0x63, 0xeb)
        };
        for p in particles {
            let alpha = (if is_dark { 0.16 } else { 0.14 }) + p.depth * 0.18;
            brush.SetColor(&rgba(drop_rgb.0, drop_rgb.1, drop_rgb.2, alpha));
            dc.DrawLine(
                Vector2 { X: p.x, Y: p.y },
                Vector2 {
                    X: p.x - p.length * slant,
                    Y: p.y + p.length,
                },
                brush,
                0.75 + p.depth * 0.65,
                None,
            );
        }
        for s in splashes {
            brush.SetColor(&rgba(drop_rgb.0, drop_rgb.1, drop_rgb.2, s.alpha));
            dc.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: s.x, Y: h - 2.0 },
                    radiusX: s.r,
                    radiusY: s.r * 0.32,
                },
                brush,
                0.9,
                None,
            );
        }
        if is_storm && flash > 0.005 {
            draw_radial_glow(
                dc,
                w * 0.72,
                0.0,
                w * 0.72,
                &[
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: rgba(0xe0, 0xe7, 0xff, flash),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: rgba(0xe0, 0xe7, 0xff, 0.0),
                    },
                ],
            )?;
        }
        Ok(())
    }
}

unsafe fn draw_snow(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    w: f32,
    h: f32,
    is_dark: bool,
    particles: &[Particle],
) -> Result<()> {
    unsafe {
        // Soft frosted bottom snow-mist glow.
        let frost_stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: rgba(0xe0, 0xf2, 0xfe, 0.0),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: if is_dark {
                    rgba(0xe0, 0xf2, 0xfe, 0.14)
                } else {
                    rgba(0xba, 0xe6, 0xfd, 0.24)
                },
            },
        ];
        let stop_col = make_stops(dc, &frost_stops)?;
        let frost_brush = dc.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 {
                    X: 0.0,
                    Y: h * 0.55,
                },
                endPoint: Vector2 { X: 0.0, Y: h },
            },
            None,
            &stop_col,
        )?;
        dc.FillRectangle(
            &D2D_RECT_F {
                left: 0.0,
                top: h * 0.55,
                right: w,
                bottom: h,
            },
            &frost_brush,
        );

        let crystal_count = if h < 80.0 { 4 } else { 9 };
        let base_rgb = if is_dark {
            (0xf0, 0xf9, 0xff)
        } else {
            (0x3b, 0x82, 0xf6)
        };
        for (i, p) in particles.iter().enumerate() {
            if i < crystal_count {
                let half = (if h < 80.0 { 4.2 } else { 5.8 }) + p.depth * 2.5;
                let alpha = if is_dark { 0.22 + p.depth * 0.34 } else { 0.40 };
                brush.SetColor(&rgba(base_rgb.0, base_rgb.1, base_rgb.2, alpha));
                let angle = p.phase * 0.45;
                // 3 crossed axes (60° apart) with small crystalline tips.
                for axis in 0..3 {
                    let theta = angle + (axis as f32) * (std::f32::consts::PI / 3.0);
                    let dx = theta.cos() * half;
                    let dy = theta.sin() * half;
                    dc.DrawLine(
                        Vector2 {
                            X: p.x - dx,
                            Y: p.y - dy,
                        },
                        Vector2 {
                            X: p.x + dx,
                            Y: p.y + dy,
                        },
                        brush,
                        0.95,
                        None,
                    );
                    // Short chevron barbs near both tips.
                    let bx = theta.cos() * (half * 0.65);
                    let by = theta.sin() * (half * 0.65);
                    let b_len = half * 0.34;
                    for sign in [-1.0_f32, 1.0_f32] {
                        let px = p.x + bx * sign;
                        let py = p.y + by * sign;
                        for side in [-0.65_f32, 0.65_f32] {
                            let bt = theta + side;
                            dc.DrawLine(
                                Vector2 { X: px, Y: py },
                                Vector2 {
                                    X: px + bt.cos() * b_len * sign,
                                    Y: py + bt.sin() * b_len * sign,
                                },
                                brush,
                                0.75,
                                None,
                            );
                        }
                    }
                }
            } else {
                let alpha = (if is_dark { 0.18 } else { 0.22 }) + p.depth * 0.36;
                brush.SetColor(&rgba(base_rgb.0, base_rgb.1, base_rgb.2, alpha));
                let r = 0.7 + p.depth * 1.4;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: p.x, Y: p.y },
                        radiusX: r,
                        radiusY: r,
                    },
                    brush,
                );
            }
        }
        Ok(())
    }
}

unsafe fn draw_crescent_moon(
    dcomp: &DcompEngine,
    dc: &ID2D1DeviceContext,
    cx: f32,
    cy: f32,
    radius: f32,
    alpha: f32,
) -> Result<()> {
    unsafe {
        // Outer luminous circle clipped by an offset circle using D2D CombineWithGeometry(EXCLUDE).
        let outer = dcomp.d2d_factory.CreateEllipseGeometry(&D2D1_ELLIPSE {
            point: Vector2 { X: cx, Y: cy },
            radiusX: radius,
            radiusY: radius,
        })?;
        let cutout = dcomp.d2d_factory.CreateEllipseGeometry(&D2D1_ELLIPSE {
            point: Vector2 {
                X: cx + radius * 0.44,
                Y: cy - radius * 0.24,
            },
            radiusX: radius * 0.86,
            radiusY: radius * 0.86,
        })?;
        let crescent: ID2D1PathGeometry = dcomp.d2d_factory.CreatePathGeometry()?.into();
        let sink = crescent.Open()?;
        outer.CombineWithGeometry(
            &cutout,
            windows::Win32::Graphics::Direct2D::D2D1_COMBINE_MODE_EXCLUDE,
            None,
            0.25,
            &sink,
        )?;
        sink.Close()?;
        let brush = dc.CreateSolidColorBrush(&rgba(0xe8, 0xf0, 0xff, alpha), None)?;
        dc.FillGeometry(&crescent, &brush, None);
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_clear_weather(
    dcomp: &DcompEngine,
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    w: f32,
    h: f32,
    is_dark: bool,
    minutes_of_day: u32,
    elapsed: f32,
    particles: &[Particle],
) -> Result<()> {
    unsafe {
        let hour = (minutes_of_day % 1440) as f32 / 60.0;
        let is_night = !(5.4..20.2).contains(&hour);
        if is_night {
            let night_t = if hour >= 20.2 {
                (hour - 20.2) / 9.2
            } else {
                (hour + 3.8) / 9.2
            }
            .clamp(0.0, 1.0);
            let mx = w * (0.15 + night_t * 0.70);
            let my = if h < 80.0 {
                12.0
            } else {
                h * (0.62 - (night_t * std::f32::consts::PI).sin() * 0.44)
            };
            draw_radial_glow(
                dc,
                mx,
                my,
                if h < 80.0 { 44.0 } else { 82.0 },
                &[
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: rgba(0xe2, 0xe8, 0xf0, 0.34),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.45,
                        color: rgba(0x94, 0xa3, 0xb8, 0.11),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: rgba(0x94, 0xa3, 0xb8, 0.0),
                    },
                ],
            )?;
            draw_crescent_moon(dcomp, dc, mx, my, if h < 80.0 { 6.5 } else { 11.0 }, 0.74)?;
            let count = if h < 80.0 { 14 } else { 28 };
            for p in particles.iter().take(count) {
                let a = 0.12 + 0.32 * (0.5 + 0.5 * p.phase.sin());
                brush.SetColor(&rgba(0xe0, 0xe7, 0xff, a));
                let r = p.radius * 0.58;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: p.x, Y: p.y },
                        radiusX: r,
                        radiusY: r,
                    },
                    brush,
                );
            }
            return Ok(());
        }

        // Daytime sun arc following local time.
        let day_t = ((hour - 5.4) / 14.8).clamp(0.0, 1.0);
        let arc_sin = (day_t * std::f32::consts::PI).sin();
        let sx = w * (0.10 + day_t * 0.80);
        let sy = if h < 80.0 {
            18.0 - arc_sin * 16.0
        } else {
            h * (0.78 - arc_sin * 0.68)
        };
        let low_sun = 1.0 - arc_sin;
        let breathe = 0.5 + 0.5 * (elapsed * 0.9).sin();
        let outer_r = (if h < 80.0 { 95.0 } else { 170.0 }) + breathe * 10.0;
        let mid_col: Rgb = if low_sun > 0.55 {
            (0xfb, 0x92, 0x3c)
        } else {
            (0xfd, 0xe0, 0x47)
        };
        draw_radial_glow(
            dc,
            sx,
            sy,
            outer_r,
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(0xff, 0xfb, 0xe8, if is_dark { 0.54 } else { 0.72 }),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.22,
                    color: rgba(
                        mid_col.0,
                        mid_col.1,
                        mid_col.2,
                        if is_dark { 0.28 } else { 0.34 },
                    ),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.58,
                    color: rgba(mid_col.0, mid_col.1, mid_col.2, 0.08 + low_sun * 0.07),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(mid_col.0, mid_col.1, mid_col.2, 0.0),
                },
            ],
        )?;
        let disc_r = if h < 80.0 { 15.0 } else { 26.0 };
        draw_radial_glow(
            dc,
            sx,
            sy,
            disc_r,
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(0xff, 0xff, 0xf8, 0.84),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.55,
                    color: rgba(mid_col.0, mid_col.1, mid_col.2, 0.32),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(mid_col.0, mid_col.1, mid_col.2, 0.0),
                },
            ],
        )?;
        if h > 80.0 {
            let tx = w - sx;
            let ty = h * 0.92;
            for (t, r, a) in [
                (0.28_f32, 20.0_f32, 0.06_f32),
                (0.48, 11.0, 0.05),
                (0.68, 26.0, 0.036),
            ] {
                let fx = sx + (tx - sx) * t;
                let fy = sy + (ty - sy) * t;
                draw_radial_glow(
                    dc,
                    fx,
                    fy,
                    r,
                    &[
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: rgba(0xff, 0xfb, 0xeb, a),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: rgba(0xff, 0xfb, 0xeb, 0.0),
                        },
                    ],
                )?;
            }
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_cumulus_cloud(
    dcomp: &DcompEngine,
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    cache: &mut CloudCache,
    x: f32,
    y: f32,
    scale_x: f32,
    scale_y: f32,
    alpha: f32,
    is_dark: bool,
) -> Result<()> {
    unsafe {
        // Normalized 220x96 organic cumulus silhouette, built once in local space
        // and translated to (x, y) through the world transform. A translation
        // keeps the 5 DIP feather stroke exactly as wide as before.
        let geo = cache.geometry(dcomp, scale_x, scale_y)?;
        let fill = cache.fill(dc, alpha, scale_y, is_dark)?;
        let (top_col, _, _) = cloud_colors(is_dark);
        let mut base = Matrix3x2::default();
        dc.GetTransform(&raw mut base);
        let translated = Matrix3x2::translation(x, y) * base;
        dc.SetTransform(&raw const translated);
        // Soft outer feather + main top-lit cloud fill.
        brush.SetColor(&rgba(top_col.0, top_col.1, top_col.2, alpha * 0.28));
        dc.DrawGeometry(&geo, brush, 5.0, None);
        dc.FillGeometry(&geo, &fill, None);
        dc.SetTransform(&raw const base);
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_clouds(
    dcomp: &DcompEngine,
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    cache: &mut CloudCache,
    w: f32,
    h: f32,
    is_dark: bool,
    minutes_of_day: u32,
    elapsed: f32,
) -> Result<()> {
    unsafe {
        let hour = (minutes_of_day % 1440) as f32 / 60.0;
        if (5.4..20.2).contains(&hour) {
            let day_t = ((hour - 5.4) / 14.8).clamp(0.0, 1.0);
            let sx = w * (0.12 + day_t * 0.76);
            let sy = if h < 80.0 {
                10.0
            } else {
                h * (0.68 - (day_t * std::f32::consts::PI).sin() * 0.56)
            };
            draw_radial_glow(
                dc,
                sx,
                sy,
                if h < 80.0 { 64.0 } else { 115.0 },
                &[
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: rgba(0xff, 0xf8, 0xdc, 0.26),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.45,
                        color: rgba(0xfd, 0xe0, 0x47, 0.09),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: rgba(0xfd, 0xe0, 0x47, 0.0),
                    },
                ],
            )?;
        }

        let compact = h < 80.0;
        let specs: &[(f32, f32, f32, f32, f32)] = if compact {
            &[
                (0.10, -0.18, 122.0, 2.8, 0.24),
                (0.54, 0.02, 98.0, 4.2, 0.28),
                (0.86, -0.10, 130.0, 3.4, 0.22),
            ]
        } else {
            &[
                (0.04, -0.02, 210.0, 2.2, 0.24),
                (0.46, 0.08, 195.0, 3.4, 0.28),
                (0.80, 0.26, 170.0, 4.6, 0.22),
                (0.24, 0.42, 200.0, 5.2, 0.20),
            ]
        };
        for &(x0, y_frac, cw, speed, base_a) in specs {
            let wrap_w = w + cw + 36.0;
            let x = ((x0 * wrap_w + elapsed * speed) % wrap_w) - cw - 18.0;
            let sx = cw / 220.0;
            let sy = (cw * (96.0 / 220.0)) / 96.0;
            let alpha = if is_dark {
                base_a
            } else {
                (base_a * 1.45).min(0.55)
            };
            draw_cumulus_cloud(
                dcomp,
                dc,
                brush,
                cache,
                x,
                y_frac * h,
                sx,
                sy,
                alpha,
                is_dark,
            )?;
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_clock_sky(
    dcomp: &DcompEngine,
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    w: f32,
    h: f32,
    is_dark: bool,
    minutes_of_day: u32,
    particles: &[Particle],
    meteor: Option<Meteor>,
) -> Result<()> {
    unsafe {
        let hour = (minutes_of_day % 1440) as f32 / 60.0;
        let is_day = (5.5..20.0).contains(&hour);
        let is_dawn_dusk = (5.2..8.0).contains(&hour) || (17.0..20.3).contains(&hour);

        if is_day {
            let day_t = ((hour - 5.5) / 14.5).clamp(0.0, 1.0);
            let arc_sin = (day_t * std::f32::consts::PI).sin();
            let sx = w * (0.12 + day_t * 0.76);
            let sy = if h < 80.0 {
                20.0 - arc_sin * 14.0
            } else {
                h * (0.76 - arc_sin * 0.60)
            };
            let halo_r = if h < 80.0 { 56.0 } else { 108.0 };
            let col: Rgb = if is_dawn_dusk {
                (0xfb, 0x92, 0x3c)
            } else {
                (0xfd, 0xe0, 0x47)
            };
            draw_radial_glow(
                dc,
                sx,
                sy,
                halo_r,
                &[
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: rgba(0xff, 0xfb, 0xeb, if is_dark { 0.42 } else { 0.56 }),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.25,
                        color: rgba(col.0, col.1, col.2, if is_dark { 0.22 } else { 0.28 }),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.62,
                        color: rgba(col.0, col.1, col.2, 0.06),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: rgba(col.0, col.1, col.2, 0.0),
                    },
                ],
            )?;
            let disc_r = if h < 80.0 { 7.5 } else { 13.5 };
            draw_radial_glow(
                dc,
                sx,
                sy,
                disc_r,
                &[
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: rgba(0xff, 0xff, 0xf8, 0.90),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.65,
                        color: rgba(col.0, col.1, col.2, 0.52),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: rgba(col.0, col.1, col.2, 0.0),
                    },
                ],
            )?;
            let mote_col: Rgb = if is_dark {
                (0xff, 0xff, 0xff)
            } else {
                (0x25, 0x63, 0xeb)
            };
            for p in particles.iter().take(12) {
                let a = 0.06 + 0.10 * (0.5 + 0.5 * p.phase.sin());
                brush.SetColor(&rgba(mote_col.0, mote_col.1, mote_col.2, a));
                let r = p.radius * 0.78;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: p.x, Y: p.y },
                        radiusX: r,
                        radiusY: r,
                    },
                    brush,
                );
            }
            return Ok(());
        }

        // Nighttime: silver moon aura + Crescent Moon + twinkling stars + occasional shooting star.
        let star_strength = if hour < 5.5 {
            1.0
        } else {
            ((hour - 20.0) / 1.2).clamp(0.0, 1.0)
        };
        let night_t = if hour >= 20.0 {
            (hour - 20.0) / 9.5
        } else {
            (hour + 4.0) / 9.5
        }
        .clamp(0.0, 1.0);
        let mx = w * (0.16 + night_t * 0.68);
        let my = if h < 80.0 {
            18.0 - (night_t * std::f32::consts::PI).sin() * 10.0
        } else {
            h * (0.64 - (night_t * std::f32::consts::PI).sin() * 0.46)
        };
        draw_radial_glow(
            dc,
            mx,
            my,
            if h < 80.0 { 38.0 } else { 68.0 },
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(0xe0, 0xe7, 0xff, 0.24 * star_strength),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.52,
                    color: rgba(0x93, 0xc5, 0xfd, 0.08 * star_strength),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(0x93, 0xc5, 0xfd, 0.0),
                },
            ],
        )?;
        draw_crescent_moon(
            dcomp,
            dc,
            mx,
            my,
            if h < 80.0 { 6.5 } else { 11.5 },
            (if is_dark { 0.76 } else { 0.52 }) * star_strength,
        )?;
        let count = if h < 80.0 { 16 } else { 32 };
        for p in particles.iter().take(count) {
            let a = star_strength * (0.10 + 0.34 * (0.5 + 0.5 * p.phase.sin()));
            if is_dark {
                brush.SetColor(&rgba(0xe0, 0xe7, 0xff, a));
            } else {
                brush.SetColor(&rgba(0x4f, 0x46, 0xe5, a * 0.45));
            }
            let r = p.radius * 0.62;
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: p.x, Y: p.y },
                    radiusX: r,
                    radiusY: r,
                },
                brush,
            );
        }
        if let Some(m) = meteor {
            let alpha = (m.life * 2.2).min(1.0) * if is_dark { 0.55 } else { 0.35 };
            let tail_x = m.x - m.vx * 0.18;
            let tail_y = m.y - m.vy * 0.18;
            let stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(0xe0, 0xe7, 0xff, alpha),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(0xe0, 0xe7, 0xff, 0.0),
                },
            ];
            let stop_col = make_stops(dc, &stops)?;
            let brush = dc.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { X: m.x, Y: m.y },
                    endPoint: Vector2 {
                        X: tail_x,
                        Y: tail_y,
                    },
                },
                None,
                &stop_col,
            )?;
            dc.DrawLine(
                Vector2 { X: m.x, Y: m.y },
                Vector2 {
                    X: tail_x,
                    Y: tail_y,
                },
                &brush,
                1.3,
                None,
            );
        }
        let _ = D2D1_ALPHA_MODE_PREMULTIPLIED;
        Ok(())
    }
}

// ---- Static six-period prayer sky (photometric sun / moon optics) ----

/// Wide, flat soft glow: like [`draw_radial_glow`] but with independent x/y radii,
/// used for horizon haze bands and reflection shimmer.
unsafe fn draw_flat_glow(
    dc: &ID2D1DeviceContext,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    stops: &[D2D1_GRADIENT_STOP],
) -> Result<()> {
    unsafe {
        let col = make_stops(dc, stops)?;
        let brush = dc.CreateRadialGradientBrush(
            &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 { X: cx, Y: cy },
                gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                radiusX: rx,
                radiusY: ry,
            },
            None,
            &col,
        )?;
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: rx,
                radiusY: ry,
            },
            &brush,
        );
        Ok(())
    }
}

/// Horizontal mist line whose alpha tapers to zero at both ends (first-light line,
/// horizon sheen): never a hard 1px stick.
unsafe fn draw_tapered_line(
    dc: &ID2D1DeviceContext,
    x1: f32,
    x2: f32,
    y: f32,
    thickness: f32,
    color: Rgb,
    peak_alpha: f32,
) -> Result<()> {
    unsafe {
        let col = make_stops(
            dc,
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(color.0, color.1, color.2, 0.0),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.5,
                    color: rgba(color.0, color.1, color.2, peak_alpha),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(color.0, color.1, color.2, 0.0),
                },
            ],
        )?;
        let brush = dc.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: x1, Y: y },
                endPoint: Vector2 { X: x2, Y: y },
            },
            None,
            &col,
        )?;
        dc.FillRectangle(
            &D2D_RECT_F {
                left: x1,
                top: y - thickness * 0.5,
                right: x2,
                bottom: y + thickness * 0.5,
            },
            &brush,
        );
        Ok(())
    }
}

/// Per-period solar optics tint triple: (atmospheric scatter bloom, Mie corona, limb).
fn solar_tints(period: crate::widgets::telemetry::PrayerPeriod) -> (Rgb, Rgb, Rgb) {
    use crate::widgets::telemetry::PrayerPeriod;
    match period {
        PrayerPeriod::Sunrise => ((0xf5, 0x91, 0x19), (0xff, 0xe9, 0xb8), (0xff, 0x9b, 0x42)),
        PrayerPeriod::Dhuhr => ((0xbf, 0xe8, 0xff), (0xff, 0xff, 0xff), (0xff, 0xd5, 0x7a)),
        PrayerPeriod::Asr => ((0xd9, 0xc7, 0x6a), (0xff, 0xf3, 0xc4), (0xff, 0xd5, 0x7a)),
        // Maghrib melts into molten coral dusk.
        PrayerPeriod::Maghrib => ((0xf2, 0x5e, 0x50), (0xff, 0xd1, 0x9e), (0xff, 0x9b, 0x42)),
        PrayerPeriod::Fajr | PrayerPeriod::Isha => {
            ((0xe0, 0xe7, 0xff), (0xe8, 0xf0, 0xff), (0xe8, 0xf0, 0xff))
        }
    }
}

/// Layered photometric solar rendering per the approved spec: outer atmospheric
/// scatter bloom (r ~ 5.4x core), inner Mie forward-scattering corona (r ~ 2.2x core)
/// and a limb-darkened incandescent core fading softly at the edge. No flat vector
/// circles, no hard cutouts.
unsafe fn draw_solar_optics(
    dc: &ID2D1DeviceContext,
    cx: f32,
    cy: f32,
    core_r: f32,
    is_dark: bool,
    period: crate::widgets::telemetry::PrayerPeriod,
    corona_scale: f32,
) -> Result<()> {
    unsafe {
        let (bloom, corona, limb) = solar_tints(period);
        let tight = period == crate::widgets::telemetry::PrayerPeriod::Dhuhr;
        // 1. Outer atmospheric scatter bloom.
        draw_radial_glow(
            dc,
            cx,
            cy,
            core_r * (if tight { 4.8 } else { 5.6 }),
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(bloom.0, bloom.1, bloom.2, if is_dark { 0.28 } else { 0.22 }),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.52,
                    color: rgba(bloom.0, bloom.1, bloom.2, if is_dark { 0.09 } else { 0.07 }),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(bloom.0, bloom.1, bloom.2, 0.0),
                },
            ],
        )?;
        // 2. Inner Mie forward-scattering corona.
        draw_radial_glow(
            dc,
            cx,
            cy,
            core_r * 2.2 * corona_scale,
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(
                        corona.0,
                        corona.1,
                        corona.2,
                        if is_dark { 0.52 } else { 0.42 },
                    ),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.5,
                    color: rgba(
                        corona.0,
                        corona.1,
                        corona.2,
                        if is_dark { 0.16 } else { 0.12 },
                    ),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(corona.0, corona.1, corona.2, 0.0),
                },
            ],
        )?;
        // 3. Limb-darkened incandescent solar core.
        draw_radial_glow(
            dc,
            cx,
            cy,
            core_r,
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(0xff, 0xfd, 0xf2, if is_dark { 0.90 } else { 0.78 }),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.72,
                    color: rgba(limb.0, limb.1, limb.2, 0.55),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(limb.0, limb.1, limb.2, 0.0),
                },
            ],
        )?;
        Ok(())
    }
}

/// Feathered horizon haze: a wide flat elliptical mist band that tapers to zero at
/// every edge, plus a soft specular sheen along the horizon boundary.
unsafe fn draw_haze_band(
    dc: &ID2D1DeviceContext,
    cx: f32,
    horizon_y: f32,
    span_x: f32,
    band_h: f32,
    color: Rgb,
    is_dark: bool,
) -> Result<()> {
    unsafe {
        let peak = if is_dark { 0.30 } else { 0.22 };
        draw_flat_glow(
            dc,
            cx,
            horizon_y,
            span_x,
            band_h,
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(color.0, color.1, color.2, peak),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.55,
                    color: rgba(color.0, color.1, color.2, peak * 0.45),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(color.0, color.1, color.2, 0.0),
                },
            ],
        )?;
        draw_tapered_line(
            dc,
            cx - span_x * 0.62,
            cx + span_x * 0.62,
            horizon_y,
            1.4,
            color,
            peak * 0.75,
        )?;
        Ok(())
    }
}

/// Soft light reflection shimmer beneath a solar period (Sunrise, Asr, Maghrib).
unsafe fn draw_reflection_shimmer(
    dc: &ID2D1DeviceContext,
    cx: f32,
    below_y: f32,
    length: f32,
    color: Rgb,
    is_dark: bool,
) -> Result<()> {
    unsafe {
        draw_flat_glow(
            dc,
            cx,
            below_y,
            length * 0.5,
            length * 0.18,
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(color.0, color.1, color.2, if is_dark { 0.20 } else { 0.14 }),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.6,
                    color: rgba(color.0, color.1, color.2, if is_dark { 0.08 } else { 0.05 }),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(color.0, color.1, color.2, 0.0),
                },
            ],
        )
    }
}

/// One softly glowing pinpoint star (multi-opacity glow + crisp core).
unsafe fn draw_star(dc: &ID2D1DeviceContext, x: f32, y: f32, r: f32, is_dark: bool) -> Result<()> {
    unsafe {
        draw_radial_glow(
            dc,
            x,
            y,
            r * 3.2,
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(0xe8, 0xf0, 0xff, if is_dark { 0.55 } else { 0.42 }),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(0xe8, 0xf0, 0xff, 0.0),
                },
            ],
        )?;
        let brush = dc.CreateSolidColorBrush(
            &rgba(0xf4, 0xf7, 0xff, if is_dark { 0.92 } else { 0.72 }),
            None,
        )?;
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: x, Y: y },
                radiusX: r,
                radiusY: r,
            },
            &brush,
        );
        Ok(())
    }
}

/// The still six-period prayer sky: layered photometric sun/moon optics in clean
/// monochrome celestial geometry. Static by design - `render_surface` draws it once
/// per (period, size, theme) key and then reuses the cached surface.
unsafe fn draw_prayer_sky(
    dcomp: &DcompEngine,
    dc: &ID2D1DeviceContext,
    w: f32,
    h: f32,
    is_dark: bool,
    period: crate::widgets::telemetry::PrayerPeriod,
) -> Result<()> {
    use crate::widgets::telemetry::PrayerPeriod;
    unsafe {
        let compact = h < 80.0;
        let scale = if compact { 0.5 } else { 1.0 };
        let (fx, fy, core_r) = match period {
            PrayerPeriod::Fajr => (0.17, 0.65, 7.0),
            PrayerPeriod::Sunrise => (0.26, 0.68, 9.0),
            PrayerPeriod::Dhuhr => (0.53, 0.15, 6.0),
            PrayerPeriod::Asr => (0.72, 0.39, 7.0),
            PrayerPeriod::Maghrib => (0.82, 0.70, 9.0),
            PrayerPeriod::Isha => (0.73, 0.23, 9.0),
        };
        let cx = fx * w;
        let cy = if compact {
            (fy * h).clamp(8.0, 30.0)
        } else {
            fy * h
        };
        let r = core_r * scale;
        let pal = prayer_ambient_palette(period, is_dark);

        match period {
            PrayerPeriod::Fajr => {
                // Low eastern crescent with a cool lunar halo, glowing twilight mist
                // and the tapered lilac first-light line beneath.
                draw_radial_glow(
                    dc,
                    cx,
                    cy,
                    r * 3.4,
                    &[
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: rgba(0xe0, 0xe7, 0xff, if is_dark { 0.24 } else { 0.18 }),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: rgba(0xe0, 0xe7, 0xff, 0.0),
                        },
                    ],
                )?;
                draw_crescent_moon(dcomp, dc, cx, cy, r, if is_dark { 0.84 } else { 0.68 })?;
                let horizon = cy + r * 1.7;
                draw_haze_band(
                    dc,
                    cx,
                    horizon,
                    w * 0.42,
                    if compact { 3.0 } else { 8.0 },
                    pal.accent,
                    is_dark,
                )?;
                draw_tapered_line(
                    dc,
                    cx - 20.0 * scale,
                    cx + 20.0 * scale,
                    horizon + 2.0 * scale,
                    1.1,
                    pal.accent,
                    if is_dark { 0.50 } else { 0.38 },
                )?;
            }
            PrayerPeriod::Sunrise => {
                // Rising half-disc clipped softly into the dawn haze, gold horizon
                // mist and a reflection shimmer beneath.
                draw_haze_band(
                    dc,
                    cx,
                    cy,
                    w * 0.46,
                    if compact { 3.4 } else { 10.0 },
                    pal.accent,
                    is_dark,
                )?;
                dc.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: 0.0,
                        top: 0.0,
                        right: w,
                        bottom: cy,
                    },
                    windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                let solar_res = draw_solar_optics(dc, cx, cy, r, is_dark, period, 1.0);
                dc.PopAxisAlignedClip();
                solar_res?;
                draw_reflection_shimmer(
                    dc,
                    cx,
                    cy + r * 1.2,
                    if compact { 12.0 } else { 26.0 },
                    pal.accent,
                    is_dark,
                )?;
            }
            PrayerPeriod::Dhuhr => {
                // High full disc with a tight white corona over a clear horizon.
                draw_solar_optics(dc, cx, cy, r, is_dark, period, 0.72)?;
            }
            PrayerPeriod::Asr => {
                // Westward full disc with a warm glint and a lower reflection.
                draw_solar_optics(dc, cx, cy, r, is_dark, period, 1.0)?;
                draw_reflection_shimmer(
                    dc,
                    cx,
                    cy + 12.0 * scale,
                    if compact { 11.0 } else { 22.0 },
                    pal.accent,
                    is_dark,
                )?;
            }
            PrayerPeriod::Maghrib => {
                // Setting sliver melting into a molten coral horizon: only the top
                // of the disc stays above the haze band.
                let horizon = cy - (r - 3.0 * scale);
                dc.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: 0.0,
                        top: 0.0,
                        right: w,
                        bottom: horizon,
                    },
                    windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                let solar_res = draw_solar_optics(dc, cx, cy, r, is_dark, period, 1.0);
                dc.PopAxisAlignedClip();
                solar_res?;
                draw_haze_band(
                    dc,
                    cx,
                    horizon,
                    w * 0.44,
                    if compact { 5.0 } else { 14.0 },
                    pal.accent,
                    is_dark,
                )?;
                draw_reflection_shimmer(
                    dc,
                    cx,
                    horizon + if compact { 4.0 } else { 9.0 },
                    if compact { 12.0 } else { 28.0 },
                    pal.accent,
                    is_dark,
                )?;
            }
            PrayerPeriod::Isha => {
                // High crescent with a lunar halo and two fixed softly glowing stars.
                draw_radial_glow(
                    dc,
                    cx,
                    cy,
                    r * 3.4,
                    &[
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: rgba(0xe0, 0xe7, 0xff, if is_dark { 0.24 } else { 0.18 }),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: rgba(0xe0, 0xe7, 0xff, 0.0),
                        },
                    ],
                )?;
                draw_crescent_moon(dcomp, dc, cx, cy, r, if is_dark { 0.84 } else { 0.68 })?;
                draw_star(dc, cx - 16.0 * scale, cy - 4.0 * scale, 1.0, is_dark)?;
                if !compact {
                    draw_star(dc, cx + 13.0 * scale, cy + 6.0 * scale, 1.0, is_dark)?;
                }
            }
        }
        Ok(())
    }
}

/// Static cached Dynamic Island backdrop for the Calendar widget (zero idle timer burn).
unsafe fn draw_calendar_sky(
    dcomp: &DcompEngine,
    dc: &ID2D1DeviceContext,
    w: f32,
    h: f32,
    is_dark: bool,
    mood: crate::widgets::telemetry::CalendarMood,
) -> Result<()> {
    let pal = calendar_ambient_palette(mood, is_dark);
    let compact = h < 64.0;
    let cx = w - if compact { 24.0 } else { 44.0 };
    let cy = if compact { h * 0.5 } else { 36.0 };
    let scale = if compact { 1.15 } else { 1.95 };
    // SAFETY: `dc` is live between BeginDraw/EndDraw and the transform is restored before exit.
    unsafe {
        draw_radial_glow(
            dc,
            cx,
            cy,
            if compact { 28.0 } else { 62.0 },
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(
                        pal.accent.0,
                        pal.accent.1,
                        pal.accent.2,
                        if is_dark { 0.24 } else { 0.16 },
                    ),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(pal.accent.0, pal.accent.1, pal.accent.2, 0.0),
                },
            ],
        )?;
        let mut previous = Matrix3x2::default();
        dc.GetTransform(&raw mut previous);
        let local = Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: cx,
            M32: cy,
        };
        let combined = Matrix3x2 {
            M11: local.M11 * previous.M11,
            M12: 0.0,
            M21: 0.0,
            M22: local.M22 * previous.M22,
            M31: local.M31 * previous.M11 + previous.M31,
            M32: local.M32 * previous.M22 + previous.M32,
        };
        dc.SetTransform(&raw const combined);
        let rt: windows::Win32::Graphics::Direct2D::ID2D1RenderTarget = dc.clone().into();
        let res = crate::dock::dcomp::draw_atmosphere_motif(
            &dcomp.d2d_factory,
            &rt,
            0.0,
            0.0,
            SurfaceAtmosphere::Calendar(mood),
            pal,
            is_dark,
            0.22,
        );
        dc.SetTransform(&raw const previous);
        res
    }
}

/// Returns the value cached under `key`, creating and remembering it on a miss.
pub(super) fn cached_or_insert<K: PartialEq, V: Clone>(
    entries: &mut Vec<(K, V)>,
    key: K,
    make: impl FnOnce() -> Result<V>,
) -> Result<V> {
    if let Some((_, value)) = entries.iter().find(|(cached, _)| *cached == key) {
        return Ok(value.clone());
    }
    let value = make()?;
    entries.push((key, value.clone()));
    Ok(value)
}

/// Cached cumulus resources. The few cloud layers have fixed scales and alphas,
/// so both lists stay tiny (one entry per layer and theme).
#[derive(Default)]
struct CloudCache {
    /// Device-independent local-space silhouettes keyed by their scale bits;
    /// each cloud is placed with a translation instead of a rebuilt path.
    geometries: Vec<((u32, u32), ID2D1PathGeometry)>,
    /// Device the cached fills belong to; a different device drops them.
    device: Option<ID2D1Device>,
    /// Top-lit fills keyed by (alpha bits, scale_y bits, dark theme).
    fills: Vec<((u32, u32, bool), ID2D1LinearGradientBrush)>,
}

impl CloudCache {
    /// Normalized 220x96 organic cumulus silhouette scaled into local space.
    unsafe fn geometry(
        &mut self,
        dcomp: &DcompEngine,
        scale_x: f32,
        scale_y: f32,
    ) -> Result<ID2D1PathGeometry> {
        cached_or_insert(
            &mut self.geometries,
            (scale_x.to_bits(), scale_y.to_bits()),
            || unsafe {
                let pt = |px: f32, py: f32| Vector2 {
                    X: px * scale_x,
                    Y: py * scale_y,
                };
                let geo: ID2D1PathGeometry = dcomp.d2d_factory.CreatePathGeometry()?.into();
                let sink = geo.Open()?;
                sink.BeginFigure(pt(36.0, 78.0), D2D1_FIGURE_BEGIN_FILLED);
                let segs = [
                    (18.0, 78.0, 10.0, 66.0, 14.0, 55.0),
                    (17.0, 46.0, 26.0, 42.0, 35.0, 43.0),
                    (38.0, 27.0, 54.0, 16.0, 72.0, 19.0),
                    (83.0, 9.0, 102.0, 8.0, 115.0, 17.0),
                    (127.0, 12.0, 145.0, 17.0, 151.0, 30.0),
                    (166.0, 29.0, 180.0, 39.0, 182.0, 52.0),
                    (194.0, 54.0, 202.0, 64.0, 198.0, 73.0),
                    (195.0, 79.0, 186.0, 80.0, 176.0, 80.0),
                ];
                for (c1x, c1y, c2x, c2y, ex, ey) in segs {
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: pt(c1x, c1y),
                        point2: pt(c2x, c2y),
                        point3: pt(ex, ey),
                    });
                }
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                sink.Close()?;
                Ok(geo)
            },
        )
    }

    /// Top-lit vertical fill in the cloud's local space.
    unsafe fn fill(
        &mut self,
        dc: &ID2D1DeviceContext,
        alpha: f32,
        scale_y: f32,
        is_dark: bool,
    ) -> Result<ID2D1LinearGradientBrush> {
        let device = unsafe { dc.GetDevice()? };
        if self.device.as_ref() != Some(&device) {
            self.fills.clear();
            self.device = Some(device);
        }
        cached_or_insert(
            &mut self.fills,
            (alpha.to_bits(), scale_y.to_bits(), is_dark),
            || unsafe {
                let (top_col, mid_col, bot_col) = cloud_colors(is_dark);
                let stops = [
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: rgba(top_col.0, top_col.1, top_col.2, alpha),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.58,
                        color: rgba(mid_col.0, mid_col.1, mid_col.2, alpha * 0.62),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: rgba(bot_col.0, bot_col.1, bot_col.2, alpha * 0.06),
                    },
                ];
                let stop_col = make_stops(dc, &stops)?;
                dc.CreateLinearGradientBrush(
                    &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: Vector2 {
                            X: 0.0,
                            Y: 8.0 * scale_y,
                        },
                        endPoint: Vector2 {
                            X: 0.0,
                            Y: 82.0 * scale_y,
                        },
                    },
                    None,
                    &stop_col,
                )
            },
        )
    }
}

#[derive(Clone, Copy)]
struct Particle {
    x: f32,
    y: f32,
    depth: f32,
    radius: f32,
    speed: f32,
    phase: f32,
    length: f32,
}

#[derive(Clone, Copy)]
struct Splash {
    x: f32,
    r: f32,
    max_r: f32,
    alpha: f32,
}

#[derive(Clone, Copy)]
struct Meteor {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: f32,
}
