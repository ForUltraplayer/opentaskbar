//! Static atmosphere motif painters shared by dock chips and flyout heroes:
//! weather/celestial silhouettes plus the developer/analytics brand motifs.
//!
//! Extracted from the dock's chip painter so the flyout layer can draw the
//! same motifs without depending on dock internals.
// Legacy Win32/Direct2D FFI glue; new code must satisfy the workspace lints.
#![allow(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::too_many_arguments)]

use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL,
    D2D1_CAP_STYLE_ROUND, D2D1_COMBINE_MODE_EXCLUDE, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_LINE_JOIN_ROUND, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES1,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, ID2D1Brush, ID2D1Factory1, ID2D1PathGeometry,
    ID2D1RenderTarget, ID2D1StrokeStyle,
};
use windows::core::Result;
use windows_numerics::{Matrix3x2, Vector2};

use opentaskbar_design::Rgb;
use opentaskbar_widgets::media_ambient::AmbientPalette;

use std::f32::consts::{PI, TAU};

use crate::atmosphere::{
    AnalyticsAtmosphereKind, AudioMood, BrightnessMood, CaffeineMood, CountdownMood, DayArcPhase,
    DevAtmosphereKind, FocusMood, StorageMood, SurfaceAtmosphere, TimerMood,
};

fn color_rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    opentaskbar_design::d2d::d2d_color_channels(r, g, b, a)
}

fn rect(l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F {
    opentaskbar_design::d2d::d2d_rect(l, t, r, b)
}

fn rrect(l: f32, t: f32, r: f32, b: f32, rad: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect(l, t, r, b),
        radiusX: rad,
        radiusY: rad,
    }
}

/// Antialiased crescent moon built from two combined ellipse geometries, used as the
/// leading Prayer chip glyph and inside the trailing micro-celestial motif.
///
/// # Safety
/// `factory` and `dc` must be live Direct2D objects usable from the calling
/// thread, and `dc` must be between `BeginDraw` and `EndDraw`.
pub unsafe fn draw_chip_crescent(
    factory: &ID2D1Factory1,
    dc: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    radius: f32,
    color: Rgb,
    alpha: f32,
) -> Result<()> {
    unsafe {
        let outer = factory.CreateEllipseGeometry(&D2D1_ELLIPSE {
            point: Vector2 { X: cx, Y: cy },
            radiusX: radius,
            radiusY: radius,
        })?;
        let cutout = factory.CreateEllipseGeometry(&D2D1_ELLIPSE {
            point: Vector2 {
                X: cx + radius * 0.44,
                Y: cy - radius * 0.24,
            },
            radiusX: radius * 0.86,
            radiusY: radius * 0.86,
        })?;
        let crescent: ID2D1PathGeometry = factory.CreatePathGeometry()?.into();
        let sink = crescent.Open()?;
        outer.CombineWithGeometry(&cutout, D2D1_COMBINE_MODE_EXCLUDE, None, 0.25, &sink)?;
        sink.Close()?;
        let brush =
            dc.CreateSolidColorBrush(&color_rgba(color.0, color.1, color.2, alpha), None)?;
        dc.FillGeometry(&crescent, &brush, None);
        Ok(())
    }
}

/// Fills an ellipse with an existing radial brush (shared by the legacy
/// gamma-2.2 glows below and the dock's sRGB island skies).
///
/// # Safety
/// `dc` must be live and between `BeginDraw` and `EndDraw`, and `brush` must
/// have been created from it for use on the calling thread.
pub unsafe fn fill_radial_glow(
    dc: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    brush: &ID2D1Brush,
) {
    // SAFETY: forwards the caller's live target and brush to FillEllipse.
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: rx,
                radiusY: ry,
            },
            brush,
        );
    }
}

/// Radial gradient glow (legacy gamma-2.2 stop collection) filling an ellipse.
///
/// # Safety
/// `dc` must be live and between `BeginDraw` and `EndDraw`.
pub unsafe fn draw_radial_glow(
    dc: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    stops: &[D2D1_GRADIENT_STOP],
) -> Result<()> {
    // SAFETY: brushes are created from and used on the caller's live target.
    unsafe {
        let collection = dc.CreateGradientStopCollection(
            stops,
            windows::Win32::Graphics::Direct2D::D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )?;
        let brush = dc.CreateRadialGradientBrush(
            &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 { X: cx, Y: cy },
                gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                radiusX: rx,
                radiusY: ry,
            },
            None,
            &collection,
        )?;
        fill_radial_glow(dc, cx, cy, rx, ry, &brush);
        Ok(())
    }
}

/// Draws the motif at (0, 0) under a scale transform about (`cx`, `cy`), then
/// restores the previous transform (also on failure). With `relative`, the
/// scale/offset compose with the previous transform (the island's DPI +
/// atlas-offset transform); without it, the transform is absolute (the flyout
/// header's physical-pixel space).
///
/// # Safety
/// `factory` and `dc` must be live and usable from the calling thread, and
/// `dc` must be between `BeginDraw` and `EndDraw`.
#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_atmosphere_motif_scaled(
    factory: &ID2D1Factory1,
    dc: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    scale: f32,
    relative: bool,
    scene: SurfaceAtmosphere,
    pal: AmbientPalette,
    is_dark: bool,
    halo_alpha: f32,
    progress: f32,
) -> Result<()> {
    // SAFETY: forwards to draw_atmosphere_motif_with_progress on the caller's target.
    unsafe {
        let mut previous = Matrix3x2::default();
        dc.GetTransform(&raw mut previous);
        let transform = if relative {
            Matrix3x2 {
                M11: previous.M11 * scale,
                M12: 0.0,
                M21: 0.0,
                M22: previous.M22 * scale,
                M31: previous.M31 + cx * previous.M11,
                M32: previous.M32 + cy * previous.M22,
            }
        } else {
            Matrix3x2 {
                M11: scale,
                M22: scale,
                M31: cx,
                M32: cy,
                ..Default::default()
            }
        };
        dc.SetTransform(&transform);
        let motif = draw_atmosphere_motif_with_progress(
            factory, dc, 0.0, 0.0, scene, pal, is_dark, halo_alpha, progress,
        );
        dc.SetTransform(&raw const previous);
        motif
    }
}

/// A static 22 DIP halo and weather, celestial, or reactive built-in silhouette,
/// shared by chips and flyout heroes.
///
/// # Safety
/// `factory` and `dc` must be live Direct2D objects usable from the calling
/// thread, and `dc` must be between `BeginDraw` and `EndDraw`.
#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_atmosphere_motif(
    factory: &ID2D1Factory1,
    dc: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    scene: SurfaceAtmosphere,
    pal: AmbientPalette,
    is_dark: bool,
    halo_alpha: f32,
) -> Result<()> {
    // SAFETY: forwards to draw_atmosphere_motif_with_progress with the caller's live target.
    unsafe {
        draw_atmosphere_motif_with_progress(
            factory, dc, cx, cy, scene, pal, is_dark, halo_alpha, 0.0,
        )
    }
}

/// Variant of [`draw_atmosphere_motif`] accepting normalized progress (`0.0..=1.0`)
/// for Countdown and DayProgress motifs.
///
/// # Safety
/// `factory` and `dc` must be live Direct2D objects usable from the calling
/// thread, and `dc` must be between `BeginDraw` and `EndDraw`.
#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_atmosphere_motif_with_progress(
    factory: &ID2D1Factory1,
    dc: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    scene: SurfaceAtmosphere,
    pal: AmbientPalette,
    is_dark: bool,
    halo_alpha: f32,
    progress: f32,
) -> Result<()> {
    use opentaskbar_widgets::telemetry::{PrayerPeriod, WeatherKind};
    use windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush;
    // SAFETY: all brushes and geometry are used on the caller's live render target.
    unsafe {
        let body_a = if is_dark { 0.55 } else { 0.45 };
        // Soft accent halo (22 DIP wide on chip / 44 DIP on flyout when scaled 2x).
        draw_radial_glow(
            dc,
            cx,
            cy,
            11.0,
            11.0,
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, halo_alpha),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, 0.0),
                },
            ],
        )?;
        // Use a crisp solar disc inside the soft halo, even at chip size.
        let draw_mini_sun = |cx: f32, cy: f32, r: f32, brush: &ID2D1SolidColorBrush| {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy },
                    radiusX: r,
                    radiusY: r,
                },
                brush,
            );
        };
        let draw_sun_with_rays = |brush: &ID2D1SolidColorBrush| {
            draw_mini_sun(cx, cy, 3.4, brush);
            for (dx, dy) in [
                (1.0, 0.0),
                (0.0, 1.0),
                (-1.0, 0.0),
                (0.0, -1.0),
                (0.707, 0.707),
                (-0.707, 0.707),
                (-0.707, -0.707),
                (0.707, -0.707),
            ] {
                dc.DrawLine(
                    Vector2 {
                        X: cx + dx * 5.0,
                        Y: cy + dy * 5.0,
                    },
                    Vector2 {
                        X: cx + dx * 7.5,
                        Y: cy + dy * 7.5,
                    },
                    brush,
                    0.9,
                    None,
                );
            }
        };
        // Flat miniature glow behind the market equilibrium line.
        let draw_mini_band = |cx: f32, cy: f32, rx: f32, ry: f32| -> Result<()> {
            draw_radial_glow(
                dc,
                cx,
                cy,
                rx,
                ry,
                &[
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a * 0.7),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, 0.0),
                    },
                ],
            )
        };
        // Twitch broadcast-reactive motif: an on-air dot with radiating signal-wave
        // arcs while live, or a dim standby antenna dot while every channel is offline.
        if let SurfaceAtmosphere::LiveStream { live_count } = scene {
            if live_count > 0 {
                draw_radial_glow(
                    dc,
                    cx - 2.0,
                    cy,
                    6.5,
                    6.5,
                    &[
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: color_rgba(0xf4, 0x3f, 0x5e, body_a * 0.62),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: color_rgba(0xf4, 0x3f, 0x5e, 0.0),
                        },
                    ],
                )?;
                let dot =
                    dc.CreateSolidColorBrush(&color_rgba(0xf4, 0x3f, 0x5e, body_a.max(0.9)), None)?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx - 2.0, Y: cy },
                        radiusX: 2.2,
                        radiusY: 2.2,
                    },
                    &dot,
                );
                // Right-facing concentric arcs read as a broadcast signal.
                // Create the brush before pushing the clip so an error never leaves the
                // D2D clip stack unbalanced.
                let arc = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a * 0.9),
                    None,
                )?;
                dc.PushAxisAlignedClip(
                    &rect(cx - 2.0, cy - 9.0, cx + 10.0, cy + 9.0),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                for r in [4.0_f32, 6.5, 9.0] {
                    dc.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: cx - 2.0, Y: cy },
                            radiusX: r,
                            radiusY: r,
                        },
                        &arc,
                        1.0,
                        None,
                    );
                }
                dc.PopAxisAlignedClip();
            } else {
                let muted = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a * 0.62),
                    None,
                )?;
                dc.DrawLine(
                    Vector2 { X: cx, Y: cy + 1.5 },
                    Vector2 { X: cx, Y: cy - 5.0 },
                    &muted,
                    1.0,
                    None,
                );
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy + 2.0 },
                        radiusX: 1.5,
                        radiusY: 1.5,
                    },
                    &muted,
                );
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy - 6.0 },
                        radiusX: 1.6,
                        radiusY: 1.6,
                    },
                    &muted,
                    0.9,
                    None,
                );
            }
            return Ok(());
        }
        // Analytics headers carry their own bespoke geometric brand motif.
        if let SurfaceAtmosphere::Analytics(kind) = scene {
            return draw_analytics_motif(dc, cx, cy, kind, pal, body_a);
        }
        // Kick broadcast-reactive motif: glowing neon-green live beacon + concentric
        // broadcast signal arcs while live, or a quiet standby dot when offline.
        if let SurfaceAtmosphere::KickLive { live_count } = scene {
            if live_count > 0 {
                let beacon = if is_dark {
                    (0x53u8, 0xfc, 0x18)
                } else {
                    pal.accent
                };
                draw_radial_glow(
                    dc,
                    cx - 2.0,
                    cy,
                    6.5,
                    6.5,
                    &[
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: color_rgba(beacon.0, beacon.1, beacon.2, body_a * 0.65),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: color_rgba(beacon.0, beacon.1, beacon.2, 0.0),
                        },
                    ],
                )?;
                let dot = dc.CreateSolidColorBrush(
                    &color_rgba(beacon.0, beacon.1, beacon.2, body_a.max(0.92)),
                    None,
                )?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx - 2.0, Y: cy },
                        radiusX: 2.2,
                        radiusY: 2.2,
                    },
                    &dot,
                );
                // Right-facing concentric broadcast signal arcs.
                // Create the brush before pushing the clip so an error never leaves the
                // D2D clip stack unbalanced.
                let arc = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a * 0.9),
                    None,
                )?;
                dc.PushAxisAlignedClip(
                    &rect(cx - 2.0, cy - 9.0, cx + 10.0, cy + 9.0),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                for r in [4.0_f32, 6.5, 9.0] {
                    dc.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: cx - 2.0, Y: cy },
                            radiusX: r,
                            radiusY: r,
                        },
                        &arc,
                        1.0,
                        None,
                    );
                }
                dc.PopAxisAlignedClip();
            } else {
                let ring = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a * 0.42),
                    None,
                )?;
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: 4.2,
                        radiusY: 4.2,
                    },
                    &ring,
                    0.9,
                    None,
                );
                let dot = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a * 0.65),
                    None,
                )?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: 1.9,
                        radiusY: 1.9,
                    },
                    &dot,
                );
            }
            return Ok(());
        }
        // Clock and clear weather reuse the six established celestial silhouettes.
        let period = match scene {
            SurfaceAtmosphere::Caffeine(mood) => {
                return draw_caffeine_motif(factory, dc, cx, cy, mood, pal, is_dark, halo_alpha);
            }
            SurfaceAtmosphere::Calendar(mood) => {
                use opentaskbar_widgets::telemetry::CalendarMood;
                use windows::Win32::Graphics::Direct2D::Common::{
                    D2D_SIZE_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
                };
                use windows::Win32::Graphics::Direct2D::{
                    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL,
                    D2D1_SWEEP_DIRECTION_CLOCKWISE,
                };
                let stroke_a = if is_dark { 0.72 } else { 0.62 };
                let soft_a = if is_dark { 0.24 } else { 0.18 };
                let accent_brush = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, stroke_a),
                    None,
                )?;
                let track_brush = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, soft_a),
                    None,
                )?;
                let fill_brush = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a * 0.48),
                    None,
                )?;

                // Orbital countdown ring around the desk calendar leaf.
                let ring_r = 9.0_f32;
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: ring_r,
                        radiusY: ring_r,
                    },
                    &track_brush,
                    1.0,
                    None,
                );
                match mood {
                    CalendarMood::InMeeting => {
                        dc.DrawEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { X: cx, Y: cy },
                                radiusX: ring_r,
                                radiusY: ring_r,
                            },
                            &accent_brush,
                            1.35,
                            None,
                        );
                        // Glowing live beacon at top-right of the orbit.
                        let beacon_a = if is_dark { 0.95 } else { 0.85 };
                        let beacon = dc.CreateSolidColorBrush(
                            &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, beacon_a),
                            None,
                        )?;
                        dc.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 {
                                    X: cx + ring_r * 0.707,
                                    Y: cy - ring_r * 0.707,
                                },
                                radiusX: 1.8,
                                radiusY: 1.8,
                            },
                            &beacon,
                        );
                    }
                    CalendarMood::UpcomingSoon
                    | CalendarMood::UpcomingLater
                    | CalendarMood::Free => {
                        let sweep_deg: f32 = match mood {
                            CalendarMood::UpcomingSoon => 270.0,
                            CalendarMood::UpcomingLater => 150.0,
                            CalendarMood::Free => 95.0,
                            CalendarMood::InMeeting => 360.0,
                        };
                        let start_rad = -std::f32::consts::FRAC_PI_2;
                        let end_rad = start_rad + sweep_deg.to_radians();
                        let start_pt = Vector2 {
                            X: cx + ring_r * start_rad.cos(),
                            Y: cy + ring_r * start_rad.sin(),
                        };
                        let end_pt = Vector2 {
                            X: cx + ring_r * end_rad.cos(),
                            Y: cy + ring_r * end_rad.sin(),
                        };
                        let geo = factory.CreatePathGeometry()?;
                        let sink = geo.Open()?;
                        sink.BeginFigure(start_pt, D2D1_FIGURE_BEGIN_HOLLOW);
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: end_pt,
                            size: D2D_SIZE_F {
                                width: ring_r,
                                height: ring_r,
                            },
                            rotationAngle: 0.0,
                            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                            arcSize: if sweep_deg > 180.0 {
                                D2D1_ARC_SIZE_LARGE
                            } else {
                                D2D1_ARC_SIZE_SMALL
                            },
                        });
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        sink.Close()?;
                        let stroke_w = if mood == CalendarMood::UpcomingSoon {
                            1.35
                        } else {
                            1.1
                        };
                        dc.DrawGeometry(&geo, &accent_brush, stroke_w, None);
                        if mood == CalendarMood::UpcomingSoon {
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: end_pt,
                                    radiusX: 1.4,
                                    radiusY: 1.4,
                                },
                                &accent_brush,
                            );
                        }
                    }
                }

                // Minimalist geometric desk calendar leaf inside the orbit:
                // rounded frame, twin top binding rings, header strip, and grid dots / check.
                let leaf = rrect(cx - 4.5, cy - 3.3, cx + 4.5, cy + 4.7, 1.5);
                dc.FillRoundedRectangle(
                    &rrect(cx - 4.5, cy - 3.3, cx + 4.5, cy - 1.1, 1.2),
                    &fill_brush,
                );
                dc.DrawRoundedRectangle(&leaf, &accent_brush, 0.95, None);
                dc.DrawLine(
                    Vector2 {
                        X: cx - 4.3,
                        Y: cy - 1.1,
                    },
                    Vector2 {
                        X: cx + 4.3,
                        Y: cy - 1.1,
                    },
                    &accent_brush,
                    0.75,
                    None,
                );
                // Twin top binding rings.
                for rx in [-2.1_f32, 2.1_f32] {
                    dc.DrawLine(
                        Vector2 {
                            X: cx + rx,
                            Y: cy - 4.8,
                        },
                        Vector2 {
                            X: cx + rx,
                            Y: cy - 2.3,
                        },
                        &accent_brush,
                        1.0,
                        None,
                    );
                }
                if mood == CalendarMood::Free {
                    // Calm minimalist checkmark inside the calendar leaf when schedule is clear.
                    dc.DrawLine(
                        Vector2 {
                            X: cx - 2.1,
                            Y: cy + 1.8,
                        },
                        Vector2 {
                            X: cx - 0.5,
                            Y: cy + 3.2,
                        },
                        &accent_brush,
                        1.05,
                        None,
                    );
                    dc.DrawLine(
                        Vector2 {
                            X: cx - 0.5,
                            Y: cy + 3.2,
                        },
                        Vector2 {
                            X: cx + 2.3,
                            Y: cy + 0.4,
                        },
                        &accent_brush,
                        1.05,
                        None,
                    );
                } else {
                    // Subtle 3x2 grid dots inside the desk calendar body.
                    for dy in [0.7_f32, 2.7_f32] {
                        for dx in [-2.2_f32, 0.0_f32, 2.2_f32] {
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 {
                                        X: cx + dx,
                                        Y: cy + dy,
                                    },
                                    radiusX: 0.6,
                                    radiusY: 0.6,
                                },
                                &accent_brush,
                            );
                        }
                    }
                }
                return Ok(());
            }
            SurfaceAtmosphere::Prayer(period) => period,
            SurfaceAtmosphere::Developer(kind) => {
                return draw_developer_motif(dc, cx, cy, kind, pal, is_dark, body_a);
            }
            // Handled by the dedicated broadcast-reactive block above.
            SurfaceAtmosphere::KickLive { .. } => PrayerPeriod::Dhuhr,
            // Handled by the dedicated broadcast-reactive block above.
            SurfaceAtmosphere::LiveStream { .. } => PrayerPeriod::Dhuhr,
            SurfaceAtmosphere::Clock(time) => match time.minutes() {
                300..390 => PrayerPeriod::Fajr,
                390..495 => PrayerPeriod::Sunrise,
                495..960 => PrayerPeriod::Dhuhr,
                960..1065 => PrayerPeriod::Asr,
                1065..1200 => PrayerPeriod::Maghrib,
                1200..1290 => PrayerPeriod::Fajr,
                _ => PrayerPeriod::Isha,
            },
            SurfaceAtmosphere::Weather(WeatherKind::Clear, time)
                if crate::atmosphere::clear_weather_is_night(time.minutes()) =>
            {
                PrayerPeriod::Isha
            }
            SurfaceAtmosphere::WorldClock {
                active_is_night, ..
            } => {
                // Bespoke cartographic globe wireframe + curved meridian arcs + glowing city pin dot.
                let wire_col = pal.accent;
                let wire_outer = dc.CreateSolidColorBrush(
                    &color_rgba(wire_col.0, wire_col.1, wire_col.2, body_a * 0.92),
                    None,
                )?;
                let wire_inner = dc.CreateSolidColorBrush(
                    &color_rgba(wire_col.0, wire_col.1, wire_col.2, body_a * 0.62),
                    None,
                )?;
                let r = 6.8_f32;
                // Outer globe circle.
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: r,
                        radiusY: r,
                    },
                    &wire_outer,
                    0.95,
                    None,
                );
                // Curved longitude meridian ellipse + central meridian axis.
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: 3.1,
                        radiusY: r,
                    },
                    &wire_inner,
                    0.75,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx, Y: cy - r },
                    Vector2 { X: cx, Y: cy + r },
                    &wire_inner,
                    0.60,
                    None,
                );
                // Curved equator latitude ellipse + upper/lower parallels.
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: r,
                        radiusY: 2.35,
                    },
                    &wire_inner,
                    0.75,
                    None,
                );
                let lat_y = 3.7_f32;
                let lat_hw = (r * r - lat_y * lat_y).sqrt();
                for dy in [-lat_y, lat_y] {
                    dc.DrawLine(
                        Vector2 {
                            X: cx - lat_hw,
                            Y: cy + dy,
                        },
                        Vector2 {
                            X: cx + lat_hw,
                            Y: cy + dy,
                        },
                        &wire_inner,
                        0.60,
                        None,
                    );
                }
                // Glowing city pin dot (golden for daytime city, silver-indigo for nighttime).
                let (pin_x, pin_y) = (cx + 2.9, cy - 2.3);
                let (glow_rgb, core_rgb) = if active_is_night {
                    ((0xc7, 0xd2, 0xfe), (0xf8, 0xfa, 0xff))
                } else {
                    ((0xfb, 0xbf, 0x24), (0xff, 0xf7, 0xd6))
                };
                draw_radial_glow(
                    dc,
                    pin_x,
                    pin_y,
                    3.4,
                    3.4,
                    &[
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: color_rgba(glow_rgb.0, glow_rgb.1, glow_rgb.2, body_a * 1.15),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: color_rgba(glow_rgb.0, glow_rgb.1, glow_rgb.2, 0.0),
                        },
                    ],
                )?;
                let pin_core = dc.CreateSolidColorBrush(
                    &color_rgba(
                        core_rgb.0,
                        core_rgb.1,
                        core_rgb.2,
                        (body_a + 0.35).min(0.96),
                    ),
                    None,
                )?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: pin_x, Y: pin_y },
                        radiusX: 1.35,
                        radiusY: 1.35,
                    },
                    &pin_core,
                );
                return Ok(());
            }
            SurfaceAtmosphere::Market(trend) => {
                use opentaskbar_widgets::telemetry::MarketTrend;
                let body_brush = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a),
                    None,
                )?;
                let line_brush = dc.CreateSolidColorBrush(
                    &color_rgba(
                        pal.accent.0,
                        pal.accent.1,
                        pal.accent.2,
                        (body_a * 1.28).min(0.92),
                    ),
                    None,
                )?;
                let rail_brush = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a * 0.45),
                    None,
                )?;
                let draw_seg = |x1: f32,
                                y1: f32,
                                x2: f32,
                                y2: f32,
                                w: f32,
                                brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush| {
                    dc.DrawLine(
                        Vector2 {
                            X: cx + x1,
                            Y: cy + y1,
                        },
                        Vector2 {
                            X: cx + x2,
                            Y: cy + y2,
                        },
                        brush,
                        w,
                        None,
                    );
                };
                match trend {
                    MarketTrend::Bullish => {
                        // Rising 3-candlestick formation + upward trajectory arrow.
                        for (x, wick_top, body_top, body_bot, wick_bot) in [
                            (-5.2_f32, 0.2_f32, 1.4_f32, 4.4_f32, 5.8_f32),
                            (0.0, -3.2, -1.7, 1.7, 3.3),
                            (5.2, -6.4, -4.8, -1.2, 0.2),
                        ] {
                            draw_seg(x, wick_top, x, wick_bot, 0.9, &body_brush);
                            dc.FillRoundedRectangle(
                                &rrect(
                                    cx + x - 1.35,
                                    cy + body_top,
                                    cx + x + 1.35,
                                    cy + body_bot,
                                    0.6,
                                ),
                                &body_brush,
                            );
                        }
                        for (x1, y1, x2, y2) in [
                            (-7.4, 5.2, -2.0, 2.0),
                            (-2.0, 2.0, 2.4, -1.2),
                            (2.4, -1.2, 7.4, -6.2),
                            (7.4, -6.2, 4.7, -6.2),
                            (7.4, -6.2, 7.4, -3.5),
                        ] {
                            draw_seg(x1, y1, x2, y2, 1.05, &line_brush);
                        }
                    }
                    MarketTrend::Bearish => {
                        // Falling 3-candlestick selloff formation + downward trajectory arrow.
                        for (x, wick_top, body_top, body_bot, wick_bot) in [
                            (-5.2_f32, -5.8_f32, -4.4_f32, -1.4_f32, -0.2_f32),
                            (0.0, -3.3, -1.7, 1.7, 3.2),
                            (5.2, -0.2, 1.2, 4.8, 6.4),
                        ] {
                            draw_seg(x, wick_top, x, wick_bot, 0.9, &body_brush);
                            dc.FillRoundedRectangle(
                                &rrect(
                                    cx + x - 1.35,
                                    cy + body_top,
                                    cx + x + 1.35,
                                    cy + body_bot,
                                    0.6,
                                ),
                                &body_brush,
                            );
                        }
                        for (x1, y1, x2, y2) in [
                            (-7.4, -5.2, -2.0, -2.0),
                            (-2.0, -2.0, 2.4, 1.2),
                            (2.4, 1.2, 7.4, 6.2),
                            (7.4, 6.2, 4.7, 6.2),
                            (7.4, 6.2, 7.4, 3.5),
                        ] {
                            draw_seg(x1, y1, x2, y2, 1.05, &line_brush);
                        }
                    }
                    MarketTrend::Flat => {
                        // Balanced equilibrium band + upper/lower channel rails + calm wave.
                        draw_mini_band(cx, cy, 8.6, 2.6)?;
                        draw_seg(-7.2, -3.5, 7.2, -3.5, 0.75, &rail_brush);
                        draw_seg(-7.2, 3.5, 7.2, 3.5, 0.75, &rail_brush);
                        for (x1, y1, x2, y2) in [
                            (-7.2, 0.0, -3.6, -1.1),
                            (-3.6, -1.1, 0.0, 0.2),
                            (0.0, 0.2, 3.6, 1.1),
                            (3.6, 1.1, 7.2, 0.0),
                        ] {
                            draw_seg(x1, y1, x2, y2, 1.05, &line_brush);
                        }
                        for (nx, ny) in [(-3.6_f32, -1.1_f32), (0.0, 0.2), (3.6, 1.1)] {
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 {
                                        X: cx + nx,
                                        Y: cy + ny,
                                    },
                                    radiusX: 1.05,
                                    radiusY: 1.05,
                                },
                                &line_brush,
                            );
                        }
                    }
                }
                return Ok(());
            }
            SurfaceAtmosphere::Weather(kind, _) => {
                let ink = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a),
                    None,
                )?;
                let line = |x, y, x2, y2, brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush| {
                    dc.DrawLine(Vector2 { X: cx + x, Y: cy + y }, Vector2 { X: cx + x2, Y: cy + y2 }, brush, 0.9, None);
                };
                if kind == WeatherKind::Clear {
                    // Match the crisp cloud silhouette with a solid solar disc and short rays.
                    draw_sun_with_rays(&ink);
                } else if kind == WeatherKind::Snow {
                    for (x, y, r) in [(-3.0, -2.0, 3.2), (3.5, 3.0, 2.3)] {
                        for (dx, dy) in [(0.0, r), (0.866 * r, 0.5 * r), (0.866 * r, -0.5 * r)] {
                            line(x - dx, y - dy, x + dx, y + dy, &ink);
                        }
                    }
                } else {
                    // Keep the halo soft, but give the small cloud a distinct silhouette.
                    let cloud = factory.CreatePathGeometry()?;
                    let sink = cloud.Open()?;
                    let point = |x: f32, y: f32| Vector2 {
                        X: cx + x,
                        Y: cy + y,
                    };
                    sink.BeginFigure(point(-4.5, 2.0), D2D1_FIGURE_BEGIN_FILLED);
                    for (x1, y1, x2, y2, x3, y3) in [
                        (-9.0, 2.0, -8.5, -4.0, -4.5, -3.5),
                        (-3.5, -7.5, 2.0, -8.0, 3.5, -3.5),
                        (8.5, -4.5, 9.5, 2.0, 5.0, 2.0),
                    ] {
                        sink.AddBezier(
                            &windows::Win32::Graphics::Direct2D::Common::D2D1_BEZIER_SEGMENT {
                                point1: point(x1, y1),
                                point2: point(x2, y2),
                                point3: point(x3, y3),
                            },
                        );
                    }
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    sink.Close()?;
                    dc.FillGeometry(&cloud, &ink, None);
                    if matches!(kind, WeatherKind::Rain | WeatherKind::Storm) {
                        for x in [-4.0, 0.0, 4.0] {
                            line(x, 2.2, x - 1.5, 5.5, &ink);
                        }
                    }
                    if kind == WeatherKind::Storm {
                        let flash =
                            dc.CreateSolidColorBrush(&color_rgba(255, 202, 104, 0.85), None)?;
                        for (x, y, x2, y2) in [
                            (2.0, -3.0, -0.5, 0.8),
                            (-0.5, 0.8, 1.8, 0.8),
                            (1.8, 0.8, -1.0, 4.6),
                        ] {
                            line(x, y, x2, y2, &flash);
                        }
                    }
                }
                return Ok(());
            }
            builtin if builtin.has_builtin_header() => {
                return draw_builtin_motif(factory, dc, (cx, cy), builtin, pal, progress);
            }
            // Analytics headers returned their bespoke motif above; keep the match total.
            SurfaceAtmosphere::Analytics(_) => return Ok(()),
            _ => return Ok(()),
        };
        let celestial_alpha = if is_dark { 0.9 } else { 0.8 };
        let horizon = dc.CreateSolidColorBrush(
            &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, celestial_alpha),
            None,
        )?;
        let draw_horizon = |y: f32, half_width: f32| {
            dc.DrawLine(
                Vector2 {
                    X: cx - half_width,
                    Y: y,
                },
                Vector2 {
                    X: cx + half_width,
                    Y: y,
                },
                &horizon,
                0.9,
                None,
            );
        };
        let solar_rgb = if is_dark {
            (0xfb, 0xbf, 0x24)
        } else {
            (0xb4, 0x53, 0x09)
        };
        let solar = dc.CreateSolidColorBrush(
            &color_rgba(solar_rgb.0, solar_rgb.1, solar_rgb.2, celestial_alpha),
            None,
        )?;
        match period {
            PrayerPeriod::Fajr => {
                draw_chip_crescent(factory, dc, cx, cy, 3.6, pal.accent, celestial_alpha)?;
                draw_horizon(cy + 6.5, 7.0);
            }
            PrayerPeriod::Sunrise => {
                dc.PushAxisAlignedClip(
                    &rect(cx - 24.0, cy - 24.0, cx + 24.0, cy),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                draw_mini_sun(cx, cy, 4.0, &solar);
                dc.PopAxisAlignedClip();
                draw_horizon(cy + 1.0, 8.0);
            }
            PrayerPeriod::Dhuhr => {
                draw_sun_with_rays(&solar);
            }
            PrayerPeriod::Asr => {
                draw_mini_sun(cx, cy - 1.5, 3.8, &solar);
                draw_horizon(cy + 4.0, 5.0);
            }
            PrayerPeriod::Maghrib => {
                let horizon = cy - 0.8;
                dc.PushAxisAlignedClip(
                    &rect(cx - 24.0, cy - 24.0, cx + 24.0, horizon),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                draw_mini_sun(cx, cy + 2.0, 4.2, &solar);
                dc.PopAxisAlignedClip();
                draw_horizon(horizon, 7.0);
            }
            PrayerPeriod::Isha => {
                draw_chip_crescent(factory, dc, cx, cy, 3.8, pal.accent, celestial_alpha)?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: cx + 5.5,
                            Y: cy + 3.0,
                        },
                        radiusX: 0.9,
                        radiusY: 0.9,
                    },
                    &horizon,
                );
            }
        }
        Ok(())
    }
}

/// Bespoke Developer-widget micro-motif drawn inside the shared 22 DIP halo: a
/// contribution matrix, a star with an orbital arc, a git fork, code brackets, a
/// precision ring, an envelope flight arc or a stacked database cylinder.
///
/// Every shape stays inside the halo box so the chip and flyout hero pockets can host it
/// at any scale. The accent carries the brand hue and a low-alpha ink contour keeps the
/// silhouette legible on the light paper tint, where the accent alone can wash out.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_developer_motif(
    dc: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    kind: DevAtmosphereKind,
    pal: AmbientPalette,
    is_dark: bool,
    body_a: f32,
) -> Result<()> {
    use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, ID2D1SolidColorBrush};
    // SAFETY: every brush is created and consumed on the caller's live render target.
    unsafe {
        let a = if kind.is_active() {
            body_a
        } else {
            body_a * 0.6
        };
        let accent = color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, a);
        let ink = crate::atmosphere::SurfaceAtmosphere::ink(is_dark);
        let contour = color_rgba(ink.0, ink.1, ink.2, a * 0.45);
        let accent_brush = dc.CreateSolidColorBrush(&accent, None)?;
        let contour_brush = dc.CreateSolidColorBrush(&contour, None)?;
        // Polyline arc: the render target has no arc primitive, and a ten-segment chord
        // approximation is indistinguishable at 22 DIP with per-primitive antialiasing.
        let arc = |radius: f32, from: f32, to: f32, brush: &ID2D1SolidColorBrush, width: f32| {
            let steps = 10;
            let mut previous = (cx + radius * from.cos(), cy + radius * from.sin());
            for step in 1..=steps {
                let angle = from + (to - from) * step as f32 / steps as f32;
                let point = (cx + radius * angle.cos(), cy + radius * angle.sin());
                dc.DrawLine(
                    Vector2 {
                        X: previous.0,
                        Y: previous.1,
                    },
                    Vector2 {
                        X: point.0,
                        Y: point.1,
                    },
                    brush,
                    width,
                    None,
                );
                previous = point;
            }
        };
        let dot = |x: f32, y: f32, r: f32, brush: &ID2D1SolidColorBrush| -> Result<()> {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: x, Y: y },
                    radiusX: r,
                    radiusY: r,
                },
                brush,
            );
            Ok(())
        };
        let line = |x: f32, y: f32, x2: f32, y2: f32, brush: &ID2D1SolidColorBrush, w: f32| {
            dc.DrawLine(
                Vector2 {
                    X: cx + x,
                    Y: cy + y,
                },
                Vector2 {
                    X: cx + x2,
                    Y: cy + y2,
                },
                brush,
                w,
                None,
            );
        };
        match kind {
            // 3x3 contribution matrix, brightest at the newest cell.
            DevAtmosphereKind::GitHubActivity { .. } => {
                let cell = 3.4;
                let gap = 1.5;
                let span = cell * 3.0 + gap * 2.0;
                for (col, row, level) in [
                    (0, 0, 0.30),
                    (1, 0, 0.55),
                    (2, 0, 0.42),
                    (0, 1, 0.62),
                    (1, 1, 0.92),
                    (2, 1, 0.48),
                    (0, 2, 0.38),
                    (1, 2, 0.70),
                    (2, 2, 1.0),
                ] {
                    let left = cx - span * 0.5 + col as f32 * (cell + gap);
                    let top = cy - span * 0.5 + row as f32 * (cell + gap);
                    let cell_brush = dc.CreateSolidColorBrush(
                        &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, a * level),
                        None,
                    )?;
                    dc.FillRoundedRectangle(
                        &rrect(left, top, left + cell, top + cell, 0.9),
                        &cell_brush,
                    );
                }
            }
            // Four-point starburst inside a rising orbital arc.
            DevAtmosphereKind::GitHubStars { .. } => {
                for (dx, dy) in [(0.0, -4.6), (3.0, 0.0), (0.0, 4.6), (-3.0, 0.0)] {
                    line(0.0, 0.0, dx, dy, &accent_brush, 1.1);
                }
                for (dx, dy) in [(2.0, -2.0), (2.0, 2.0), (-2.0, 2.0), (-2.0, -2.0)] {
                    line(dx * 0.4, dy * 0.4, dx, dy, &accent_brush, 0.8);
                }
                dot(0.0, 0.0, 1.5, &accent_brush)?;
                arc(7.4, -2.6, 0.55, &contour_brush, 0.9);
                dot(7.4 * 0.55f32.cos(), 7.4 * 0.55f32.sin(), 1.0, &accent_brush)?;
            }
            // Git graph: trunk with a forked, merged branch and three commit nodes.
            DevAtmosphereKind::GitHubPrIssues { .. } => {
                line(-4.2, -5.6, -4.2, 5.6, &accent_brush, 1.2);
                let curve = [
                    (-4.2, 1.4, -1.2, 4.2),
                    (-1.2, 4.2, 3.6, 4.2),
                    (3.6, 4.2, 3.6, -1.2),
                    (3.6, -1.2, 0.4, -4.4),
                    (0.4, -4.4, -4.2, -4.4),
                ];
                for (x, y, x2, y2) in curve {
                    line(x, y, x2, y2, &contour_brush, 1.0);
                }
                dot(-4.2, -4.4, 1.4, &accent_brush)?;
                dot(-4.2, 1.4, 1.4, &accent_brush)?;
                dot(3.6, 1.4, 1.4, &contour_brush)?;
                dot(-4.2, 5.2, 1.1, &accent_brush)?;
            }
            // Angled code brackets with an amber spark.
            DevAtmosphereKind::LeetCode { .. } => {
                line(-3.6, -4.4, -7.0, 0.0, &accent_brush, 1.3);
                line(-7.0, 0.0, -3.6, 4.4, &accent_brush, 1.3);
                line(3.6, -4.4, 7.0, 0.0, &accent_brush, 1.3);
                line(7.0, 0.0, 3.6, 4.4, &accent_brush, 1.3);
                line(1.2, -1.0, -1.2, 1.4, &contour_brush, 1.0);
                dot(0.6, 0.0, 1.5, &accent_brush)?;
                line(1.9, -1.3, 3.4, -2.8, &accent_brush, 0.8);
                line(-1.9, 1.3, -3.4, 2.8, &accent_brush, 0.8);
            }
            // Precision cycle ring with a leading node on the diagonal.
            DevAtmosphereKind::Linear => {
                arc(5.8, 0.55, 2.45, &accent_brush, 1.4);
                arc(5.8, 2.85, 3.55, &contour_brush, 1.0);
                dot(5.8 * 0.55f32.cos(), 5.8 * 0.55f32.sin(), 1.3, &accent_brush)?;
                line(-2.6, 2.6, 1.4, -1.4, &contour_brush, 1.0);
            }
            // Envelope on a flight arc.
            DevAtmosphereKind::Resend => {
                arc(7.0, -2.9, -0.35, &contour_brush, 0.9);
                dot(
                    7.0 * -0.35f32.cos(),
                    7.0 * -0.35f32.sin(),
                    1.0,
                    &accent_brush,
                )?;
                let (left, top, right, bottom) = (cx - 3.2, cy - 0.6, cx + 4.4, cy + 4.6);
                dc.DrawRoundedRectangle(
                    &rrect(left, top, right, bottom, 0.8),
                    &accent_brush,
                    1.1,
                    None,
                );
                line(-3.2, 0.0, 0.6, 2.6, &accent_brush, 1.0);
                line(0.6, 2.6, 4.4, 0.0, &accent_brush, 1.0);
            }
            // Stacked database cylinder.
            DevAtmosphereKind::Supabase => {
                for offset in [-3.6f32, 0.2, 4.0] {
                    dc.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 {
                                X: cx,
                                Y: cy + offset,
                            },
                            radiusX: 5.0,
                            radiusY: 1.8,
                        },
                        &accent_brush,
                        1.1,
                        None,
                    );
                }
                line(-5.0, -3.6, -5.0, 4.0, &accent_brush, 1.1);
                line(5.0, -3.6, 5.0, 4.0, &accent_brush, 1.1);
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy - 3.6 },
                        radiusX: 5.0,
                        radiusY: 1.8,
                    },
                    &contour_brush,
                );
            }
        }
        Ok(())
    }
}

/// Bespoke static geometric brand motifs for the three analytics widgets, drawn at the
/// caller's nominal 22 DIP scale (chips draw them 1x, flyout headers 1.5-2x).
///
/// Every motif stays inside a 22 DIP square around `(cx, cy)` so it never collides with
/// chip text or the flyout header title, and it is a pure one-shot vector draw: no timer,
/// phase or per-frame state.
unsafe fn draw_analytics_motif(
    dc: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    kind: AnalyticsAtmosphereKind,
    pal: AmbientPalette,
    body_a: f32,
) -> Result<()> {
    // SAFETY: all brushes and shapes are used on the caller's live render target.
    unsafe {
        let accent = pal.accent;
        let active = kind.is_active();
        let ink = |alpha: f32| -> Result<windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush> {
            dc.CreateSolidColorBrush(
                &color_rgba(accent.0, accent.1, accent.2, alpha.clamp(0.0, 1.0)),
                None,
            )
        };
        match kind {
            // Rising stepped telemetry bars plus a glowing live-visitor pulse ring.
            AnalyticsAtmosphereKind::Plausible { .. } => {
                let bars = ink(body_a * if active { 0.92 } else { 0.62 })?;
                for (index, height) in [3.8_f32, 6.1, 8.4, 10.6].into_iter().enumerate() {
                    let left = cx - 8.8 + index as f32 * 3.5;
                    let bottom = cy + 6.8;
                    dc.FillRectangle(&rect(left, bottom - height, left + 2.3, bottom), &bars);
                }
                let beacon = Vector2 {
                    X: cx + 6.6,
                    Y: cy - 4.8,
                };
                let ring = ink(body_a * if active { 1.0 } else { 0.55 })?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: beacon,
                        radiusX: 1.5,
                        radiusY: 1.5,
                    },
                    &ring,
                );
                // The second ring only burns while visits are live.
                if active {
                    dc.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: beacon,
                            radiusX: 4.2,
                            radiusY: 4.2,
                        },
                        &ring,
                        0.9,
                        None,
                    );
                }
            }
            // Crisp conversion funnel layers with an upward spark arrow.
            AnalyticsAtmosphereKind::DataFast { .. } => {
                let layer = ink(body_a * if active { 0.9 } else { 0.6 })?;
                let centre = cx - 2.4;
                for (index, half_width) in [4.6_f32, 3.1, 1.6].into_iter().enumerate() {
                    let top = cy - 6.4 + index as f32 * 4.1;
                    dc.FillRectangle(
                        &rect(centre - half_width, top, centre + half_width, top + 2.9),
                        &layer,
                    );
                }
                let spark = ink(body_a)?;
                dc.DrawLine(
                    Vector2 {
                        X: cx + 4.3,
                        Y: cy + 6.6,
                    },
                    Vector2 {
                        X: cx + 8.0,
                        Y: cy - 6.2,
                    },
                    &spark,
                    1.2,
                    None,
                );
                // Chevron head keeps the arrow crisp at chip resolution.
                for (dx, dy) in [(-3.0_f32, 2.6_f32), (0.0, 3.4)] {
                    dc.DrawLine(
                        Vector2 {
                            X: cx + 8.0,
                            Y: cy - 6.2,
                        },
                        Vector2 {
                            X: cx + 8.0 - dx,
                            Y: cy - 6.2 + dy,
                        },
                        &spark,
                        1.2,
                        None,
                    );
                }
            }
            // Interlocking short-link chain rings plus an orbital click-trajectory node.
            AnalyticsAtmosphereKind::Dub { .. } => {
                let ring = ink(body_a * if active { 0.95 } else { 0.62 })?;
                for (dx, dy) in [(-3.1_f32, 1.7_f32), (1.7, -1.7)] {
                    dc.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 {
                                X: cx + dx,
                                Y: cy + dy,
                            },
                            radiusX: 3.4,
                            radiusY: 3.4,
                        },
                        &ring,
                        1.1,
                        None,
                    );
                }
                // Orbital trajectory out of the link pair towards the clicked node.
                let trail = ink(body_a * 0.7)?;
                dc.DrawLine(
                    Vector2 {
                        X: cx + 3.6,
                        Y: cy - 3.4,
                    },
                    Vector2 {
                        X: cx + 7.4,
                        Y: cy - 6.4,
                    },
                    &trail,
                    0.9,
                    None,
                );
                let node = ink(body_a)?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: cx + 7.6,
                            Y: cy - 6.6,
                        },
                        radiusX: if active { 1.6 } else { 1.2 },
                        radiusY: if active { 1.6 } else { 1.2 },
                    },
                    &node,
                );
            }
        }
    }
    Ok(())
}

type Stop = (f32, Rgb, f32);

/// Draws the espresso motif centered on `(cx, cy)` inside the shared ~22 DIP motif box.
///
/// # Safety
/// `dc` must be a live render target between `BeginDraw` and `EndDraw`, and `factory`
/// must be the factory that created it.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn draw_caffeine_motif(
    factory: &ID2D1Factory1,
    dc: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    mood: CaffeineMood,
    pal: AmbientPalette,
    is_dark: bool,
    halo_alpha: f32,
) -> Result<()> {
    let pt = |x: f32, y: f32| Vector2 { X: x, Y: y };
    let accent = pal.accent;
    let active = mood.is_active();
    // SAFETY: every brush, geometry and stroke style below is created from and used on the
    // caller's live render target; nothing outlives this call.
    unsafe {
        let stop_collection = |stops: &[Stop]| {
            let stops: Vec<D2D1_GRADIENT_STOP> = stops
                .iter()
                .map(|&(position, rgb, alpha)| D2D1_GRADIENT_STOP {
                    position,
                    color: color_rgba(rgb.0, rgb.1, rgb.2, alpha),
                })
                .collect();
            dc.CreateGradientStopCollection(
                &stops,
                windows::Win32::Graphics::Direct2D::D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )
        };
        let linear = |stops: &[Stop], from: Vector2, to: Vector2| -> Result<ID2D1Brush> {
            let collection = stop_collection(stops)?;
            Ok(dc
                .CreateLinearGradientBrush(
                    &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: from,
                        endPoint: to,
                    },
                    None,
                    &collection,
                )?
                .into())
        };
        let radial = |stops: &[Stop], center: Vector2, rx: f32, ry: f32| -> Result<ID2D1Brush> {
            let collection = stop_collection(stops)?;
            Ok(dc
                .CreateRadialGradientBrush(
                    &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                        center,
                        gradientOriginOffset: pt(0.0, 0.0),
                        radiusX: rx,
                        radiusY: ry,
                    },
                    None,
                    &collection,
                )?
                .into())
        };
        let solid = |rgb: Rgb, alpha: f32| -> Result<ID2D1Brush> {
            Ok(dc
                .CreateSolidColorBrush(&color_rgba(rgb.0, rgb.1, rgb.2, alpha), None)?
                .into())
        };
        let ellipse = |x: f32, y: f32, rx: f32, ry: f32| D2D1_ELLIPSE {
            point: pt(x, y),
            radiusX: rx,
            radiusY: ry,
        };
        let round: ID2D1StrokeStyle = factory
            .CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES1 {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    ..Default::default()
                },
                None,
            )?
            .into();

        // Cup geometry: a tapered vessel slightly left of center to balance the handle.
        let x0 = cx - 1.4;
        let rim_y = cy - 2.2;
        let base_y = cy + 4.6;
        let half_top = 4.9;
        let half_base = 3.3;

        // Porcelain, rim light and liquid tones per theme family.
        let porcelain_hi: Rgb = if is_dark {
            (0xfb, 0xf8, 0xf3)
        } else {
            (0xff, 0xff, 0xff)
        };
        let porcelain_lo: Rgb = if is_dark {
            (0xcf, 0xc5, 0xb8)
        } else {
            (0xe7, 0xe1, 0xd8)
        };
        let body_alpha = match (active, is_dark) {
            (true, true) => 0.82,
            (false, true) => 0.46,
            (true, false) => 0.96,
            (false, false) => 0.86,
        };
        let outline_alpha = if is_dark { 0.55 } else { 0.85 };

        // 1. Warm crema bloom behind an active cup (the halo itself is drawn by the caller).
        if active {
            let bloom_alpha = (halo_alpha * 2.0).min(if is_dark { 0.55 } else { 0.42 });
            let bloom = radial(
                &[
                    (0.0, accent, bloom_alpha),
                    (0.6, accent, bloom_alpha * 0.35),
                    (1.0, accent, 0.0),
                ],
                pt(x0, rim_y + 1.2),
                9.6,
                8.4,
            )?;
            dc.FillEllipse(&ellipse(x0, rim_y + 1.2, 9.6, 8.4), &bloom);
        }

        // 2. Mood accent ring: countdown bezel (timed) or a closed copper halo ring.
        let ring_r = 10.1;
        match mood {
            CaffeineMood::ActiveTimed => {
                let start = -std::f32::consts::FRAC_PI_2;
                let end = start + std::f32::consts::TAU * (300.0 / 360.0);
                let bezel = factory.CreatePathGeometry()?;
                let sink = bezel.Open()?;
                sink.BeginFigure(
                    pt(cx + start.cos() * ring_r, cy + start.sin() * ring_r),
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: pt(cx + end.cos() * ring_r, cy + end.sin() * ring_r),
                    size: D2D_SIZE_F {
                        width: ring_r,
                        height: ring_r,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_LARGE,
                });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.Close()?;
                let bezel_brush = solid(accent, if is_dark { 0.5 } else { 0.62 })?;
                dc.DrawGeometry(&bezel, &bezel_brush, 0.75, Some(&round));
                // Glowing head where the remaining time "burns down".
                let head = pt(cx + end.cos() * ring_r, cy + end.sin() * ring_r);
                let head_glow = radial(&[(0.0, accent, 0.7), (1.0, accent, 0.0)], head, 2.2, 2.2)?;
                dc.FillEllipse(&ellipse(head.X, head.Y, 2.2, 2.2), &head_glow);
                let head_core = solid(porcelain_hi, if is_dark { 0.95 } else { 0.9 })?;
                dc.FillEllipse(&ellipse(head.X, head.Y, 0.75, 0.75), &head_core);
            }
            CaffeineMood::ActiveIndefinite => {
                let ring = solid(accent, if is_dark { 0.42 } else { 0.55 })?;
                dc.DrawEllipse(&ellipse(cx, cy, ring_r, ring_r), &ring, 0.7, None);
            }
            CaffeineMood::Off => {}
        }

        // 3. Saucer: a thin elegant plate with a soft top sheen.
        let saucer_y = base_y + 1.25;
        let saucer_fill = linear(
            &[
                (0.0, porcelain_hi, body_alpha * 0.95),
                (1.0, porcelain_lo, body_alpha * 0.8),
            ],
            pt(0.0, saucer_y - 1.4),
            pt(0.0, saucer_y + 1.4),
        )?;
        let saucer = ellipse(x0 + 0.7, saucer_y, 7.6, 1.35);
        dc.FillEllipse(&raw const saucer, &saucer_fill);
        let outline = solid(accent, outline_alpha)?;
        dc.DrawEllipse(&raw const saucer, &outline, 0.55, None);

        // 4. Handle: curved D-handle stroked as a porcelain loop with an accent edge.
        let handle = factory.CreatePathGeometry()?;
        let sink = handle.Open()?;
        sink.BeginFigure(
            pt(x0 + half_top - 0.5, rim_y + 0.9),
            D2D1_FIGURE_BEGIN_HOLLOW,
        );
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: pt(x0 + half_top + 3.6, rim_y + 0.1),
            point2: pt(x0 + half_top + 3.3, rim_y + 5.3),
            point3: pt(x0 + half_base + 0.9, base_y - 1.4),
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        dc.DrawGeometry(&handle, &outline, 1.9, Some(&round));
        let handle_body = solid(porcelain_hi, body_alpha)?;
        dc.DrawGeometry(&handle, &handle_body, 1.05, Some(&round));

        // 5. Tapered vessel with left-lit porcelain shading.
        let cup = factory.CreatePathGeometry()?;
        let sink = cup.Open()?;
        sink.BeginFigure(pt(x0 - half_top, rim_y), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(pt(x0 + half_top, rim_y));
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: pt(x0 + half_top, rim_y + 3.4),
            point2: pt(x0 + half_base + 1.2, base_y),
            point3: pt(x0 + half_base, base_y),
        });
        sink.AddLine(pt(x0 - half_base, base_y));
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: pt(x0 - half_base - 1.2, base_y),
            point2: pt(x0 - half_top, rim_y + 3.4),
            point3: pt(x0 - half_top, rim_y),
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        let cup_fill = linear(
            &[
                (0.0, porcelain_hi, body_alpha),
                (0.55, porcelain_hi, body_alpha * 0.92),
                (1.0, porcelain_lo, body_alpha),
            ],
            pt(x0 - half_top, 0.0),
            pt(x0 + half_top, 0.0),
        )?;
        dc.FillGeometry(&cup, &cup_fill, None);
        dc.DrawGeometry(&cup, &outline, 0.6, Some(&round));

        // 6. Crema surface: golden and lit while brewing, a dark unlit pool while resting.
        let crema_rx = half_top - 0.35;
        let crema = ellipse(x0, rim_y, crema_rx, 0.95);
        let crema_fill = if active {
            radial(
                &[
                    (0.0, (0xff, 0xe7, 0xb0), 0.98),
                    (0.55, accent, 0.95),
                    (1.0, (0x5b, 0x2a, 0x0c), 0.95),
                ],
                pt(x0 - 0.8, rim_y - 0.2),
                crema_rx,
                1.0,
            )?
        } else if is_dark {
            solid((0x2a, 0x1d, 0x16), 0.7)?
        } else {
            solid((0x6b, 0x4f, 0x3a), 0.55)?
        };
        dc.FillEllipse(&raw const crema, &crema_fill);
        let rim = solid(porcelain_hi, if is_dark { 0.75 } else { 0.95 })?;
        dc.DrawEllipse(&raw const crema, &rim, 0.45, None);

        // 7. Mood accents above the cup.
        match mood {
            CaffeineMood::Off => {
                draw_chip_crescent(factory, dc, cx + 6.3, cy - 6.4, 2.4, accent, 0.62)?;
                let star = solid(porcelain_hi, if is_dark { 0.55 } else { 0.0 })?;
                dc.FillEllipse(&ellipse(cx + 2.9, cy - 8.7, 0.55, 0.55), &star);
            }
            CaffeineMood::ActiveTimed | CaffeineMood::ActiveIndefinite => {
                let indefinite = mood == CaffeineMood::ActiveIndefinite;
                let rise = if indefinite { 9.0 } else { 8.0 };
                let steam_rgb: Rgb = if is_dark { (0xff, 0xf3, 0xe0) } else { accent };
                let steam_alpha = if is_dark { 0.85 } else { 0.72 };
                let steam_brush = linear(
                    &[
                        (0.0, steam_rgb, steam_alpha),
                        (0.6, steam_rgb, steam_alpha * 0.45),
                        (1.0, steam_rgb, 0.0),
                    ],
                    pt(0.0, rim_y - 1.0),
                    pt(0.0, rim_y - rise - 0.8),
                )?;
                let glow_brush = linear(
                    &[(0.0, accent, 0.32), (1.0, accent, 0.0)],
                    pt(0.0, rim_y - 1.0),
                    pt(0.0, rim_y - rise),
                )?;
                for (i, dx) in [-2.4_f32, 0.0, 2.4].into_iter().enumerate() {
                    // Alternate the S-curve phase so the three ribbons drift apart.
                    let s = if i % 2 == 0 { 1.0 } else { -1.0 };
                    let top = rim_y - rise - if i == 1 { 0.9 } else { 0.0 };
                    let ribbon = factory.CreatePathGeometry()?;
                    let sink = ribbon.Open()?;
                    sink.BeginFigure(pt(x0 + dx, rim_y - 1.1), D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: pt(x0 + dx + 1.8 * s, rim_y - 3.2),
                        point2: pt(x0 + dx - 1.8 * s, rim_y - 5.6),
                        point3: pt(x0 + dx + 0.5 * s, top),
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    sink.Close()?;
                    if indefinite {
                        dc.DrawGeometry(&ribbon, &glow_brush, 2.0, Some(&round));
                    }
                    dc.DrawGeometry(&ribbon, &steam_brush, 0.8, Some(&round));
                }
                if indefinite {
                    draw_infinity_emblem(
                        factory,
                        dc,
                        (cx + 6.4, cy - 6.6),
                        accent,
                        porcelain_hi,
                        is_dark,
                        &round,
                    )?;
                }
            }
        }
        Ok(())
    }
}

/// Hand positions of the stopwatch header dial as fractions of a turn: the
/// sweep hand laps once per minute and the minute sub-dial once per 30 minutes.
#[must_use]
pub(crate) fn stopwatch_hand_turns(elapsed_cs: u64) -> (f32, f32) {
    let seconds = (elapsed_cs % 6_000) as f32 / 6_000.0;
    let minutes = (elapsed_cs % 180_000) as f32 / 180_000.0;
    (seconds, minutes)
}

/// Liquid height in a 72 DIP chamber, including the true empty and full endpoints.
fn cell_fill_height(percent: u8) -> f32 {
    72.0 * f32::from(percent.min(100)) / 100.0
}

/// A graduated glass cell. The liquid is a clipped copy of the inner case,
/// so even a one-percent sliver follows the curved floor without a minimum fill.
pub(crate) fn draw_battery_cell(
    d2d: &mut opentaskbar_design::d2d::DcD2d,
    (cx, cy): (f32, f32),
    scale: f32,
    percent: u8,
    charging: bool,
    phase: f32,
    sky: AmbientPalette,
    dark: bool,
) -> Result<()> {
    use opentaskbar_design::d2d::d2d_color as rgba;

    let x = |v: f32| cx + v * scale;
    let y = |v: f32| cy + v * scale;
    let accent = sky.accent;
    let ink = SurfaceAtmosphere::ink(dark);
    let glass = (244, 255, 255);
    let depth = cell_fill_height(percent);
    let water = 36.0 - depth;
    let stop = |position, rgb, alpha| D2D1_GRADIENT_STOP {
        position,
        color: rgba(rgb, alpha),
    };
    let dc = d2d.target();
    // SAFETY: all brushes belong to this paint pass. No fallible operation
    // separates the clip push and pop.
    unsafe {
        draw_radial_glow(
            dc,
            cx,
            cy,
            scale * 60.0,
            scale * 58.0,
            &[stop(0.0, accent, 0.30), stop(1.0, accent, 0.0)],
        )?;
        d2d.fill_rrect(
            x(-10.0),
            y(-46.0),
            x(10.0),
            y(-42.0),
            scale * 2.0,
            rgba(accent, 0.85),
        );
        d2d.fill_rrect_bordered(
            x(-28.0),
            y(-40.0),
            x(28.0),
            y(40.0),
            scale * 15.0,
            rgba(sky.colors[0], 0.80),
            rgba(accent, 0.80),
            scale * 1.5,
        );
        let chamber = rrect(x(-24.0), y(-36.0), x(24.0), y(36.0), scale * 11.0);
        if depth > 0.0 {
            let stops = dc.CreateGradientStopCollection(
                &[stop(0.0, accent, 0.98), stop(1.0, sky.colors[1], 0.95)],
                windows::Win32::Graphics::Direct2D::D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            let liquid = dc.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 {
                        X: x(-9.0),
                        Y: y(water),
                    },
                    endPoint: Vector2 {
                        X: x(10.0),
                        Y: y(40.0),
                    },
                },
                None,
                &stops,
            )?;
            dc.PushAxisAlignedClip(
                &rect(x(-24.0), y(water), x(24.0), y(36.0)),
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
            dc.FillRoundedRectangle(&chamber, &liquid);
            dc.PopAxisAlignedClip();

            // The bright elliptical meniscus narrows at the shoulders.
            let edge = depth.min(72.0 - depth);
            if edge > 0.0 {
                let surface = dc.CreateSolidColorBrush(&rgba(glass, 0.46), None)?;
                let inset = (11.0 - edge).max(0.0);
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: y(water) },
                        radiusX: scale * (13.0 + (121.0 - inset * inset).sqrt()),
                        radiusY: scale * 2.6_f32.min(edge * 0.35),
                    },
                    &surface,
                );
            }
        }
    }
    // Bubbles fade in and out within the liquid, away from the curved rim.
    if depth > 10.0 {
        for (dx, offset, radius) in [
            (-13.0, 0.10, 1.4),
            (11.0, 0.45, 2.0),
            (4.0, 0.78, 1.1),
            (-7.0, 0.58, 0.9),
        ] {
            let rise = (phase + offset).fract();
            let alpha = (PI * rise).sin() * 0.68;
            d2d.fill_circle(
                x(dx),
                y(31.0 - rise * (depth - 10.0)),
                radius * scale,
                rgba(glass, alpha),
            );
        }
    }
    // Outer scale, moving level pointer and a vertical glass reflection.
    for i in 0..=8 {
        let major = i % 2 == 0;
        let tick = y(36.0 - 9.0 * i as f32);
        d2d.draw_line(
            x(34.0),
            tick,
            x(if major { 41.0 } else { 37.0 }),
            tick,
            rgba(ink, if major { 0.48 } else { 0.24 }),
            scale,
        );
    }
    d2d.fill_circle(x(34.0), y(water), scale * 2.2, rgba(accent, 1.0));
    d2d.fill_rrect(
        x(-21.0),
        y(-25.0),
        x(-18.0),
        y(16.0),
        scale * 1.5,
        rgba(glass, 0.32),
    );
    if charging {
        // The charge halo stays visible even below the first graduation.
        let pulse = (PI * phase).sin();
        d2d.stroke_circle(
            cx,
            cy,
            scale * (14.0 + 3.0 * pulse),
            rgba(accent, 0.48 - 0.32 * pulse),
            scale,
        );
        d2d.fill_circle(cx, cy, scale * 13.0, rgba((6, 20, 29), 0.78));
        d2d.draw_glyph(
            '\u{E945}',
            rect(x(-12.0), y(-12.0), x(12.0), y(12.0)),
            scale * 16.0,
            rgba(glass, 1.0),
        );
    }
    Ok(())
}

#[test]
fn cell_liquid_tracks_real_charge_without_a_minimum_fill() {
    assert_eq!(cell_fill_height(0), 0.0);
    assert_eq!(cell_fill_height(1), 0.72);
    assert_eq!(cell_fill_height(50), 36.0);
    assert_eq!(cell_fill_height(100), 72.0);
    assert_eq!(cell_fill_height(255), 72.0);
}

/// Clean-room stopwatch header dial for the Stopwatch flyout, drawn at
/// `radius` (case radius, physical pixels) around `(cx, cy)`: mood glow, crown
/// pusher and angled side button, brushed case and bezel, 60 fine + 12 bold
/// ticks, elapsed sweep arc, inner minute sub-dial, sweep hand placed from
/// `elapsed_cs`, and a glass reflection arc.
///
/// Idle reads as deep midnight blue, Running as a turquoise rim glow and
/// Paused as warm amber frost. The dial is a pure function of its inputs, so
/// an idle or paused flyout (which no longer ticks) never repaints it.
///
/// # Safety
/// `factory` and `dc` must be live Direct2D objects usable from the calling
/// thread, and `dc` must be between `BeginDraw` and `EndDraw`.
pub(crate) unsafe fn draw_stopwatch_motif(
    factory: &ID2D1Factory1,
    dc: &ID2D1RenderTarget,
    (cx, cy): (f32, f32),
    radius: f32,
    mood: TimerMood,
    elapsed_cs: u64,
    pal: AmbientPalette,
    is_dark: bool,
) -> Result<()> {
    let r = radius.max(8.0);
    let pt = |x: f32, y: f32| Vector2 { X: x, Y: y };
    let polar = |rad: f32, angle: f32| pt(cx + rad * angle.cos(), cy + rad * angle.sin());
    // 12 o'clock is -90 degrees in screen space; turns advance clockwise.
    let hand_angle = |turn: f32| -std::f32::consts::FRAC_PI_2 + TAU * turn;
    let accent = pal.accent;
    let (sweep_turn, minute_turn) = stopwatch_hand_turns(elapsed_cs);

    // Mood palette: face gradient (center, edge), glow strength and ink.
    let (face_hi, face_lo): (Rgb, Rgb) = match mood {
        TimerMood::Idle => ((0x1b, 0x2a, 0x52), (0x07, 0x0d, 0x22)),
        TimerMood::Running => ((0x0c, 0x4a, 0x4c), (0x03, 0x17, 0x1c)),
        TimerMood::Paused => ((0x4f, 0x33, 0x12), (0x1c, 0x10, 0x05)),
    };
    let glow_alpha = match (mood, is_dark) {
        (TimerMood::Running, true) => 0.5,
        (TimerMood::Running, false) => 0.36,
        (TimerMood::Paused, true) => 0.3,
        (TimerMood::Paused, false) => 0.22,
        (TimerMood::Idle, true) => 0.2,
        (TimerMood::Idle, false) => 0.14,
    };
    let ink: Rgb = (0xec, 0xf2, 0xfb);
    let metal_hi: Rgb = if is_dark {
        (0xe9, 0xee, 0xf5)
    } else {
        (0xff, 0xff, 0xff)
    };
    let metal_lo: Rgb = if is_dark {
        (0x7d, 0x87, 0x98)
    } else {
        (0xb4, 0xbd, 0xca)
    };
    let hand_rgb: Rgb = match mood {
        TimerMood::Idle => ink,
        TimerMood::Running | TimerMood::Paused => accent,
    };

    // SAFETY: every brush, geometry and stroke style below is created from and used on the
    // caller's live render target; nothing outlives this call.
    unsafe {
        let stop_collection = |stops: &[Stop]| {
            let stops: Vec<D2D1_GRADIENT_STOP> = stops
                .iter()
                .map(|&(position, rgb, alpha)| D2D1_GRADIENT_STOP {
                    position,
                    color: color_rgba(rgb.0, rgb.1, rgb.2, alpha),
                })
                .collect();
            dc.CreateGradientStopCollection(
                &stops,
                windows::Win32::Graphics::Direct2D::D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )
        };
        let linear = |stops: &[Stop], from: Vector2, to: Vector2| -> Result<ID2D1Brush> {
            let collection = stop_collection(stops)?;
            Ok(dc
                .CreateLinearGradientBrush(
                    &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: from,
                        endPoint: to,
                    },
                    None,
                    &collection,
                )?
                .into())
        };
        let radial = |stops: &[Stop], center: Vector2, rad: f32| -> Result<ID2D1Brush> {
            let collection = stop_collection(stops)?;
            Ok(dc
                .CreateRadialGradientBrush(
                    &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                        center,
                        gradientOriginOffset: pt(0.0, 0.0),
                        radiusX: rad,
                        radiusY: rad,
                    },
                    None,
                    &collection,
                )?
                .into())
        };
        let solid = |rgb: Rgb, alpha: f32| -> Result<ID2D1Brush> {
            Ok(dc
                .CreateSolidColorBrush(&color_rgba(rgb.0, rgb.1, rgb.2, alpha), None)?
                .into())
        };
        let circle = |x: f32, y: f32, rad: f32| D2D1_ELLIPSE {
            point: pt(x, y),
            radiusX: rad,
            radiusY: rad,
        };
        let arc = |rad: f32, start: f32, sweep: f32| -> Result<ID2D1PathGeometry> {
            let end = start + sweep;
            let path = factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(polar(rad, start), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: polar(rad, end),
                size: D2D_SIZE_F {
                    width: rad,
                    height: rad,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if sweep > PI {
                    D2D1_ARC_SIZE_LARGE
                } else {
                    D2D1_ARC_SIZE_SMALL
                },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            Ok(path.into())
        };
        let round: ID2D1StrokeStyle = factory
            .CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES1 {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    ..Default::default()
                },
                None,
            )?
            .into();

        // 1. Mood atmosphere glow behind the whole instrument.
        let glow = radial(
            &[
                (0.0, accent, glow_alpha),
                (0.62, accent, glow_alpha * 0.45),
                (1.0, accent, 0.0),
            ],
            pt(cx, cy),
            r * 1.42,
        )?;
        dc.FillEllipse(&circle(cx, cy, r * 1.42), &glow);

        // 2. Crown pusher (stem + cap) and the angled side button, in brushed metal.
        let metal = linear(
            &[(0.0, metal_hi, 0.96), (1.0, metal_lo, 0.96)],
            pt(cx - r, cy - r),
            pt(cx + r, cy + r),
        )?;
        let metal_edge = solid(
            if is_dark {
                (0x2a, 0x30, 0x3c)
            } else {
                metal_lo
            },
            if is_dark { 0.9 } else { 0.85 },
        )?;
        let crown = -std::f32::consts::FRAC_PI_2;
        dc.DrawLine(
            polar(r * 0.94, crown),
            polar(r * 1.12, crown),
            &metal,
            r * 0.15,
            None,
        );
        let cap = rrect(
            cx - r * 0.2,
            cy - r * 1.27,
            cx + r * 0.2,
            cy - r * 1.1,
            r * 0.06,
        );
        dc.FillRoundedRectangle(&raw const cap, &metal);
        dc.DrawRoundedRectangle(&raw const cap, &metal_edge, (r * 0.025).max(0.6), None);
        let side = -std::f32::consts::FRAC_PI_2 + PI / 3.6;
        dc.DrawLine(
            polar(r * 0.96, side),
            polar(r * 1.15, side),
            &metal_edge,
            r * 0.13,
            Some(&round),
        );
        dc.DrawLine(
            polar(r * 0.96, side),
            polar(r * 1.13, side),
            &metal,
            r * 0.09,
            Some(&round),
        );

        // 3. Running rim glow: a soft turquoise halo hugging the case.
        if mood == TimerMood::Running {
            let rim_glow = solid(accent, if is_dark { 0.38 } else { 0.3 })?;
            dc.DrawEllipse(&circle(cx, cy, r * 1.02), &rim_glow, r * 0.16, None);
        }

        // 4. Case and bezel.
        dc.FillEllipse(&circle(cx, cy, r), &metal);
        dc.DrawEllipse(&circle(cx, cy, r), &metal_edge, (r * 0.03).max(0.7), None);
        let bezel = solid(accent, if is_dark { 0.72 } else { 0.85 })?;
        dc.DrawEllipse(&circle(cx, cy, r * 0.93), &bezel, r * 0.035, None);

        // 5. Mood face: radial depth from a slightly raised center.
        let face_r = r * 0.9;
        let face = radial(
            &[(0.0, face_hi, 1.0), (1.0, face_lo, 1.0)],
            pt(cx - r * 0.12, cy - r * 0.16),
            face_r * 1.12,
        )?;
        dc.FillEllipse(&circle(cx, cy, face_r), &face);

        // 6. Elapsed sweep arc along the chapter ring (frozen while paused).
        if mood != TimerMood::Idle && sweep_turn > 0.002 {
            let track = arc(face_r * 0.95, hand_angle(0.0), TAU * sweep_turn.min(0.9995))?;
            let sweep = solid(accent, 0.85)?;
            dc.DrawGeometry(&track, &sweep, r * 0.05, Some(&round));
        }

        // 7. 60 fine + 12 bold ticks; the 12 o'clock index carries the accent.
        let fine = solid(ink, 0.42)?;
        let bold = solid(ink, 0.92)?;
        let index = solid(accent, 1.0)?;
        let fine_w = (r * 0.016).max(0.55);
        let bold_w = (r * 0.04).max(1.0);
        for tick in 0..60_u8 {
            let angle = hand_angle(f32::from(tick) / 60.0);
            if tick % 5 == 0 {
                let brush = if tick == 0 { &index } else { &bold };
                dc.DrawLine(
                    polar(face_r * 0.72, angle),
                    polar(face_r * 0.88, angle),
                    brush,
                    bold_w,
                    Some(&round),
                );
            } else {
                dc.DrawLine(
                    polar(face_r * 0.8, angle),
                    polar(face_r * 0.88, angle),
                    &fine,
                    fine_w,
                    None,
                );
            }
        }

        // 8. Inner minute sub-dial (30-minute register) below the pinion.
        let (sx, sy, sr) = (cx, cy + face_r * 0.38, face_r * 0.22);
        let sub_face = solid(face_lo, 0.85)?;
        dc.FillEllipse(&circle(sx, sy, sr), &sub_face);
        let sub_ring = solid(ink, 0.36)?;
        dc.DrawEllipse(&circle(sx, sy, sr), &sub_ring, (r * 0.014).max(0.5), None);
        for step in 0..6_u8 {
            let angle = hand_angle(f32::from(step) / 6.0);
            let (cos, sin) = (angle.cos(), angle.sin());
            dc.DrawLine(
                pt(sx + sr * 0.68 * cos, sy + sr * 0.68 * sin),
                pt(sx + sr * 0.9 * cos, sy + sr * 0.9 * sin),
                &sub_ring,
                (r * 0.014).max(0.5),
                None,
            );
        }
        let minute_angle = hand_angle(minute_turn);
        let minute_hand = solid(hand_rgb, 0.95)?;
        dc.DrawLine(
            pt(sx, sy),
            pt(
                sx + sr * 0.78 * minute_angle.cos(),
                sy + sr * 0.78 * minute_angle.sin(),
            ),
            &minute_hand,
            (r * 0.03).max(0.8),
            Some(&round),
        );
        dc.FillEllipse(&circle(sx, sy, (r * 0.03).max(0.8)), &minute_hand);

        // 9. Sweep hand with counterweight tail and a jewelled pinion.
        let sweep_angle = hand_angle(sweep_turn);
        let hand = solid(hand_rgb, 1.0)?;
        let hand_shadow = solid((0x00, 0x00, 0x00), if is_dark { 0.35 } else { 0.22 })?;
        let shadow = r * 0.025;
        dc.DrawLine(
            pt(
                cx - face_r * 0.2 * sweep_angle.cos() + shadow,
                cy - face_r * 0.2 * sweep_angle.sin() + shadow,
            ),
            pt(
                cx + face_r * 0.84 * sweep_angle.cos() + shadow,
                cy + face_r * 0.84 * sweep_angle.sin() + shadow,
            ),
            &hand_shadow,
            (r * 0.032).max(0.8),
            Some(&round),
        );
        dc.DrawLine(
            pt(
                cx - face_r * 0.2 * sweep_angle.cos(),
                cy - face_r * 0.2 * sweep_angle.sin(),
            ),
            polar(face_r * 0.84, sweep_angle),
            &hand,
            (r * 0.032).max(0.8),
            Some(&round),
        );
        dc.FillEllipse(
            &circle(
                cx - face_r * 0.16 * sweep_angle.cos(),
                cy - face_r * 0.16 * sweep_angle.sin(),
                r * 0.05,
            ),
            &hand,
        );
        dc.FillEllipse(&circle(cx, cy, r * 0.07), &hand);
        let jewel = solid(face_lo, 1.0)?;
        dc.FillEllipse(&circle(cx, cy, r * 0.03), &jewel);

        // 10. Paused frost: a cool-to-amber veil that reads as "held".
        if mood == TimerMood::Paused {
            let frost = radial(
                &[
                    (0.0, (0xff, 0xf4, 0xde), 0.0),
                    (0.7, (0xff, 0xe9, 0xc2), 0.08),
                    (1.0, accent, 0.26),
                ],
                pt(cx, cy),
                face_r,
            )?;
            dc.FillEllipse(&circle(cx, cy, face_r), &frost);
        }

        // 11. Glass reflection: a bright upper-left arc plus a faint echo.
        let glass = arc(face_r * 0.8, PI * 1.08, PI * 0.36)?;
        let glass_brush = solid((0xff, 0xff, 0xff), if is_dark { 0.3 } else { 0.42 })?;
        dc.DrawGeometry(&glass, &glass_brush, r * 0.06, Some(&round));
        let echo = arc(face_r * 0.66, PI * 1.14, PI * 0.18)?;
        let echo_brush = solid((0xff, 0xff, 0xff), if is_dark { 0.14 } else { 0.22 })?;
        dc.DrawGeometry(&echo, &echo_brush, r * 0.035, Some(&round));
        Ok(())
    }
}

/// Bernoulli lemniscate (`∞`) with a soft copper glow, woven into the halo ring.
unsafe fn draw_infinity_emblem(
    factory: &ID2D1Factory1,
    dc: &ID2D1RenderTarget,
    (ex, ey): (f32, f32),
    accent: Rgb,
    core: Rgb,
    is_dark: bool,
    round: &ID2D1StrokeStyle,
) -> Result<()> {
    const SAMPLES: u16 = 40;
    let a = 3.0_f32;
    // SAFETY: geometry and brushes are created from and drawn on the caller's live target.
    unsafe {
        let path = factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        for step in 0..=SAMPLES {
            let t = f32::from(step) / f32::from(SAMPLES) * std::f32::consts::TAU;
            let denom = 1.0 + t.sin() * t.sin();
            let p = Vector2 {
                X: ex + a * t.cos() / denom,
                Y: ey + a * t.sin() * t.cos() / denom,
            };
            if step == 0 {
                sink.BeginFigure(p, D2D1_FIGURE_BEGIN_HOLLOW);
            } else {
                sink.AddLine(p);
            }
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        let glow = dc.CreateSolidColorBrush(
            &color_rgba(
                accent.0,
                accent.1,
                accent.2,
                if is_dark { 0.38 } else { 0.28 },
            ),
            None,
        )?;
        dc.DrawGeometry(&path, &glow, 2.1, Some(round));
        let crisp = if is_dark { core } else { accent };
        let ink = dc.CreateSolidColorBrush(&color_rgba(crisp.0, crisp.1, crisp.2, 0.95), None)?;
        dc.DrawGeometry(&path, &ink, 0.85, Some(round));
        Ok(())
    }
}

/// Draws a crisp 22 DIP Direct2D vector motif inside the shared atmosphere halo.
pub fn draw_builtin_motif(
    factory: &ID2D1Factory1,
    target: &ID2D1RenderTarget,
    (cx, cy): (f32, f32),
    scene: SurfaceAtmosphere,
    palette: AmbientPalette,
    progress: f32,
) -> Result<()> {
    let point = |(x, y): (f32, f32)| Vector2 {
        X: cx + x,
        Y: cy + y,
    };
    let polar = |r: f32, a: f32| (r * a.cos(), r * a.sin());
    // SAFETY: the caller provides the live Direct2D target and its factory. Every
    // geometry sink is closed before the resulting path is used.
    unsafe {
        let (r, g, b) = palette.accent;
        let ink = target.CreateSolidColorBrush(&color_rgba(r, g, b, 0.92), None)?;
        let faint = target.CreateSolidColorBrush(&color_rgba(r, g, b, 0.42), None)?;
        let line = |a, b| target.DrawLine(point(a), point(b), &ink, 0.85, None);
        let ellipse = |center, rx, ry| D2D1_ELLIPSE {
            point: point(center),
            radiusX: rx,
            radiusY: ry,
        };
        let dot = |p, rad| target.FillEllipse(&ellipse(p, rad, rad), &ink);
        let ring = |p, rx, ry| target.DrawEllipse(&ellipse(p, rx, ry), &faint, 0.65, None);
        let pill = |(x, y): (f32, f32), w: f32, h: f32| {
            let rad = w.min(h) / 2.0;
            D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx + x - w / 2.0,
                    top: cy + y - h / 2.0,
                    right: cx + x + w / 2.0,
                    bottom: cy + y + h / 2.0,
                },
                radiusX: rad,
                radiusY: rad,
            }
        };
        let arc = |rad: f32, start: f32, end: f32| -> Result<()> {
            let path = factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(point(polar(rad, start)), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: point(polar(rad, end)),
                size: D2D_SIZE_F {
                    width: rad,
                    height: rad,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            target.DrawGeometry(&path, &faint, 0.75, None);
            Ok(())
        };
        let curve = |a, b, c, d| -> Result<()> {
            let path = factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(point(a), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: point(b),
                point2: point(c),
                point3: point(d),
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            target.DrawGeometry(&path, &ink, 0.85, None);
            Ok(())
        };
        let triangle = |a, b, c| -> Result<()> {
            let path = factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(point(a), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(point(b));
            sink.AddLine(point(c));
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            target.FillGeometry(&path, &ink, None);
            Ok(())
        };
        match scene {
            SurfaceAtmosphere::Audio(mood) => {
                let level = match mood {
                    AudioMood::Muted => 0.0,
                    AudioMood::Quiet => 0.37,
                    AudioMood::Balanced => 0.67,
                    AudioMood::Loud => 1.0,
                };
                arc(9.2, 3.45, 5.97)?;
                for (x, height) in [
                    (-6.0, 4.0),
                    (-3.0, 8.0),
                    (0.0, 11.0),
                    (3.0, 7.0),
                    (6.0, 5.0),
                ] {
                    if mood == AudioMood::Muted {
                        line((x - 0.7, 1.0), (x + 0.7, 1.0));
                    } else {
                        target.FillRoundedRectangle(
                            &pill((x, 1.0), 1.55, height * level + 1.0),
                            &ink,
                        );
                    }
                }
                if mood == AudioMood::Muted {
                    line((-4.2, 5.0), (4.2, -4.0));
                }
            }
            SurfaceAtmosphere::Storage(mood) => {
                for start in [0.12, TAU / 3.0 + 0.12, TAU * 2.0 / 3.0 + 0.12] {
                    arc(8.0, start, start + 1.78)?;
                }
                ring((0.0, 0.0), 5.6, 5.6);
                ring((0.0, 0.0), 3.3, 3.3);
                dot((0.0, 0.0), 1.1);
                let reach = match mood {
                    StorageMood::Healthy => 5.6,
                    StorageMood::Filling => 4.2,
                    StorageMood::Critical => 2.6,
                };
                let head = polar(reach, -0.44);
                line((8.8, 5.4), head);
                dot(head, 1.15);
            }
            SurfaceAtmosphere::Focus(mood) => {
                if mood == FocusMood::Break {
                    curve((0.0, 5.5), (-8.0, 5.0), (-8.5, -1.0), (-8.0, -4.5))?;
                    curve((0.0, 5.5), (8.0, 5.0), (8.5, -1.0), (8.0, -4.5))?;
                    curve((0.0, 5.5), (-5.5, 0.0), (-3.5, -5.0), (0.0, -7.0))?;
                    curve((0.0, 5.5), (5.5, 0.0), (3.5, -5.0), (0.0, -7.0))?;
                } else {
                    ring((0.0, 0.0), 8.0, 6.4);
                    ring((0.0, 0.0), 5.2, 4.4);
                    if mood == FocusMood::Focusing {
                        for a in [0.0, PI / 2.0, PI, 1.5 * PI] {
                            line(polar(2.4, a), polar(4.4, a));
                        }
                    }
                }
                dot((0.0, 0.0), 1.2);
            }
            SurfaceAtmosphere::Stopwatch(mood) => {
                ring((0.0, 0.0), 7.0, 7.0);
                line((0.0, -7.0), (0.0, -9.0));
                line((-1.7, -9.0), (1.7, -9.0));
                for i in 0..12 {
                    let angle = TAU * i as f32 / 12.0;
                    line(
                        polar(if i % 3 == 0 { 5.0 } else { 5.8 }, angle),
                        polar(6.4, angle),
                    );
                }
                let angle = match mood {
                    TimerMood::Idle => -PI / 2.0,
                    TimerMood::Running => -PI / 4.0,
                    TimerMood::Paused => 0.24,
                };
                line(polar(-1.8, angle), polar(4.6, angle));
                line((0.0, 0.0), (-2.3, 1.7));
                dot((0.0, 0.0), 0.85);
            }
            SurfaceAtmosphere::Countdown(mood) => {
                for sign in [-1.0, 1.0] {
                    line((-6.4, 7.7 * sign), (6.4, 7.7 * sign));
                    line((-5.3, 7.6 * sign), (0.0, 0.0));
                    line((5.3, 7.6 * sign), (0.0, 0.0));
                }
                let upper = progress.clamp(0.0, 1.0).sqrt();
                let lower = 1.0 - progress.clamp(0.0, 1.0);
                if upper > 0.0 {
                    triangle(
                        (-4.0 * upper, -5.9 * upper),
                        (4.0 * upper, -5.9 * upper),
                        (0.0, 0.0),
                    )?;
                }
                if lower > 0.0 {
                    triangle((-4.1, 6.8), (4.1, 6.8), (0.0, 6.8 - 5.3 * lower))?;
                }
                if matches!(mood, CountdownMood::Running | CountdownMood::FinalMinute) {
                    dot((0.0, 1.7), 0.75);
                }
                if matches!(mood, CountdownMood::FinalMinute | CountdownMood::Finished) {
                    line((6.4, -0.5), (9.0, -0.5));
                    line((7.7, -1.8), (7.7, 0.8));
                }
            }
            SurfaceAtmosphere::DayProgress(phase) => {
                let angle = PI + PI * progress.clamp(0.0, 1.0);
                let (x, dy) = polar(7.4, angle);
                let y = dy + 4.0;
                curve((-7.4, 4.0), (-7.4, -5.9), (7.4, -5.9), (7.4, 4.0))?;
                line((-9.0, 4.0), (9.0, 4.0));
                if phase == DayArcPhase::Night {
                    curve(
                        (x + 0.4, y + 2.0),
                        (x - 3.6, y + 1.7),
                        (x - 2.0, y - 3.1),
                        (x + 0.4, y - 2.0),
                    )?;
                    curve(
                        (x + 0.4, y - 2.0),
                        (x - 1.0, y - 0.4),
                        (x - 1.0, y + 1.3),
                        (x + 0.4, y + 2.0),
                    )?;
                } else {
                    dot((x, y), 1.65);
                    ring((x, y), 2.55, 2.55);
                }
            }
            SurfaceAtmosphere::ControlCenter { night_light, focus } => {
                for (x, y, enabled) in [(-2.0, -3.3, night_light), (2.0, 3.3, focus)] {
                    let capsule = pill((x, y), 12.3, 5.2);
                    target.FillRoundedRectangle(&raw const capsule, &faint);
                    target.DrawRoundedRectangle(&raw const capsule, &ink, 0.55, None);
                    let thumb = (x + if enabled { 3.4 } else { -3.4 }, y);
                    ring(thumb, 2.3, 2.3);
                    dot(thumb, 1.55);
                }
            }
            SurfaceAtmosphere::Brightness(mood) => {
                if mood == BrightnessMood::NightWarm {
                    curve((1.5, -5.2), (-5.5, -4.5), (-5.5, 4.5), (1.5, 5.2))?;
                    curve((1.5, 5.2), (-1.8, 2.2), (-1.8, -2.2), (1.5, -5.2))?;
                    dot((5.2, -3.2), 1.0);
                } else {
                    let core = match mood {
                        BrightnessMood::Dim => 2.2,
                        BrightnessMood::Balanced => 3.0,
                        BrightnessMood::Bright => 3.6,
                        BrightnessMood::NightWarm => 2.5,
                    };
                    let ray_len = match mood {
                        BrightnessMood::Dim => 2.0,
                        BrightnessMood::Balanced => 3.0,
                        BrightnessMood::Bright => 4.2,
                        BrightnessMood::NightWarm => 2.0,
                    };
                    dot((0.0, 0.0), core);
                    ring((0.0, 0.0), core + 1.4, core + 1.4);
                    for i in 0..8 {
                        let a = TAU * (i as f32) / 8.0;
                        line(polar(core + 2.2, a), polar(core + 2.2 + ray_len, a));
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// Static sky/horizon motif painted inside the Period Progress flyout header band:
/// phase-tuned horizon glow, crisp horizon rule, celestial arc, sun/crescent moon
/// positioned by `progress` (`0.0..=1.0`), and 7 fixed stars at `DayArcPhase::Night`.
///
/// Rendered once on flyout open (zero per-second timers or redraws).
///
/// # Safety
/// `factory` and `dc` must be live Direct2D objects usable from the calling
/// thread, and `dc` must be between `BeginDraw` and `EndDraw`.
#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_sky_horizon_motif(
    factory: &ID2D1Factory1,
    dc: &ID2D1RenderTarget,
    width: f32,
    height: f32,
    dpi: f32,
    phase: DayArcPhase,
    pal: AmbientPalette,
    is_dark: bool,
    progress: f32,
) -> Result<()> {
    let s = |d: f32| d * dpi;
    let t = progress.clamp(0.0, 1.0);
    let horizon_y = (height * 0.54).min(s(74.0)).max(s(40.0));
    let x_left = (width * 0.42).max(s(96.0));
    let x_right = (width - s(14.0)).max(x_left + s(48.0));
    let arc_cx = (x_left + x_right) * 0.5;
    let arc_rx = ((x_right - x_left) * 0.44).max(s(22.0));
    let arc_ry = (horizon_y - s(16.0)).clamp(s(16.0), s(36.0));

    let (sky_top, sky_horizon, body_rgb) = match phase {
        DayArcPhase::Dawn => ((51, 23, 39), (253, 186, 116), (253, 186, 116)),
        DayArcPhase::Morning => ((12, 47, 79), (125, 211, 252), (254, 240, 138)),
        DayArcPhase::Midday => ((15, 46, 89), (147, 197, 253), (253, 224, 71)),
        DayArcPhase::Sunset => ((46, 18, 51), (251, 146, 60), (251, 146, 60)),
        DayArcPhase::Night => ((11, 16, 38), (99, 102, 241), (226, 232, 240)),
    };

    // SAFETY: all brushes and geometries are created and consumed on the caller's live target.
    unsafe {
        // Soft sky-to-horizon vertical accent wash in the right sky pocket.
        let sky_stops = dc.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: color_rgba(
                        sky_top.0,
                        sky_top.1,
                        sky_top.2,
                        if is_dark { 0.16 } else { 0.10 },
                    ),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.78,
                    color: color_rgba(
                        sky_horizon.0,
                        sky_horizon.1,
                        sky_horizon.2,
                        if is_dark { 0.22 } else { 0.16 },
                    ),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: color_rgba(sky_horizon.0, sky_horizon.1, sky_horizon.2, 0.0),
                },
            ],
            windows::Win32::Graphics::Direct2D::D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )?;
        let sky_brush = dc.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: 0.0, Y: 0.0 },
                endPoint: Vector2 {
                    X: 0.0,
                    Y: horizon_y + s(12.0),
                },
            },
            None,
            &sky_stops,
        )?;
        dc.FillRectangle(&rect(0.0, 0.0, width, horizon_y + s(12.0)), &sky_brush);

        // Fixed deterministic starfield at night (7 stars, zero animation).
        if phase == DayArcPhase::Night {
            let star_brush = dc.CreateSolidColorBrush(
                &color_rgba(226, 232, 240, if is_dark { 0.72 } else { 0.56 }),
                None,
            )?;
            let stars: [(f32, f32, f32); 7] = [
                (0.48, 0.16, 1.05),
                (0.56, 0.28, 0.85),
                (0.64, 0.12, 1.20),
                (0.73, 0.24, 0.90),
                (0.81, 0.15, 1.15),
                (0.89, 0.30, 0.80),
                (0.60, 0.38, 0.75),
            ];
            for (nx, ny, radius) in stars {
                let sx = width * nx;
                let sy = horizon_y * ny;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: sx, Y: sy },
                        radiusX: s(radius),
                        radiusY: s(radius),
                    },
                    &star_brush,
                );
            }
        }

        // Subtle semicircular celestial path above the horizon.
        let arc_path: ID2D1PathGeometry = factory.CreatePathGeometry()?.into();
        let sink = arc_path.Open()?;
        sink.BeginFigure(
            Vector2 {
                X: arc_cx - arc_rx,
                Y: horizon_y,
            },
            D2D1_FIGURE_BEGIN_HOLLOW,
        );
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: Vector2 {
                X: arc_cx + arc_rx,
                Y: horizon_y,
            },
            size: D2D_SIZE_F {
                width: arc_rx,
                height: arc_ry,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        let arc_brush = dc.CreateSolidColorBrush(
            &color_rgba(
                pal.accent.0,
                pal.accent.1,
                pal.accent.2,
                if is_dark { 0.34 } else { 0.28 },
            ),
            None,
        )?;
        dc.DrawGeometry(&arc_path, &arc_brush, s(1.1), None);

        // Crisp horizon line fading cleanly across the sky pocket.
        let horizon_brush = dc.CreateSolidColorBrush(
            &color_rgba(
                sky_horizon.0,
                sky_horizon.1,
                sky_horizon.2,
                if is_dark { 0.42 } else { 0.34 },
            ),
            None,
        )?;
        dc.DrawLine(
            Vector2 {
                X: x_left - s(8.0),
                Y: horizon_y,
            },
            Vector2 {
                X: x_right + s(4.0),
                Y: horizon_y,
            },
            &horizon_brush,
            s(1.0),
            None,
        );

        // Sun or crescent moon positioned along the arc by normalized progress.
        let angle = PI * (1.0 - t);
        let body_x = arc_cx + arc_rx * angle.cos();
        let body_y = horizon_y - arc_ry * angle.sin();

        let glow_stops = dc.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: color_rgba(
                        body_rgb.0,
                        body_rgb.1,
                        body_rgb.2,
                        if is_dark { 0.42 } else { 0.32 },
                    ),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: color_rgba(body_rgb.0, body_rgb.1, body_rgb.2, 0.0),
                },
            ],
            windows::Win32::Graphics::Direct2D::D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )?;
        let glow_r = s(13.0);
        let glow_brush = dc.CreateRadialGradientBrush(
            &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 {
                    X: body_x,
                    Y: body_y,
                },
                gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                radiusX: glow_r,
                radiusY: glow_r,
            },
            None,
            &glow_stops,
        )?;
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 {
                    X: body_x,
                    Y: body_y,
                },
                radiusX: glow_r,
                radiusY: glow_r,
            },
            &glow_brush,
        );

        if phase == DayArcPhase::Night {
            draw_chip_crescent(
                factory,
                dc,
                body_x,
                body_y,
                s(5.2),
                body_rgb,
                if is_dark { 0.92 } else { 0.84 },
            )?;
        } else {
            let disc_brush = dc.CreateSolidColorBrush(
                &color_rgba(
                    body_rgb.0,
                    body_rgb.1,
                    body_rgb.2,
                    if is_dark { 0.95 } else { 0.88 },
                ),
                None,
            )?;
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        X: body_x,
                        Y: body_y,
                    },
                    radiusX: s(4.6),
                    radiusY: s(4.6),
                },
                &disc_brush,
            );
        }

        Ok(())
    }
}

#[cfg(test)]
mod stopwatch_dial_tests {
    use super::stopwatch_hand_turns;

    #[test]
    fn sweep_hand_laps_each_minute_and_sub_dial_each_half_hour() {
        assert_eq!(stopwatch_hand_turns(0), (0.0, 0.0));
        assert_eq!(stopwatch_hand_turns(3_000), (0.5, 3_000.0 / 180_000.0));
        // A full minute returns the sweep hand to 12 while the sub-dial advances.
        assert_eq!(stopwatch_hand_turns(6_000), (0.0, 6_000.0 / 180_000.0));
        // Thirty minutes wrap the sub-dial too.
        assert_eq!(stopwatch_hand_turns(180_000), (0.0, 0.0));
        let (sweep, minute) = stopwatch_hand_turns(359_999);
        assert!(sweep < 1.0 && minute < 1.0);
    }
}
