//! Direct2D renderer for all 6 Wireless & Bluetooth Batteries dock chip
//! appearances, size-tier fallbacks (32/40/48/58 px), and bounded charging motion.
//!
//! Colour contract:
//! - Emerald green is reserved exclusively for `Charging`.
//! - Devices in `Normal` state use the active theme `pal.accent`.
//! - In `FilledCapsule`, any charging sheen is painted *before* the icon and
//!   percentage text so the label stays legible at all times.
//! - `Classic` renders identically to the pre-redesign implementation.
#![allow(clippy::undocumented_unsafe_blocks)]

use std::f32::consts::{FRAC_PI_2, TAU};

use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_CUSTOM, D2D1_DASH_STYLE_SOLID,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LAYER_OPTIONS_NONE,
    D2D1_LINE_JOIN_ROUND, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES, ID2D1Factory, ID2D1RenderTarget, ID2D1SolidColorBrush,
    ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::IDWriteTextFormat;
use windows::core::{Interface, Result};
use windows_numerics::Vector2;

use opentaskbar_core::settings::WirelessBatteryAppearance;
use opentaskbar_ui::chip_spec::{
    BluetoothChipDevice, WirelessBatterySizeTier, WirelessChipMotionState, WirelessChipState,
    bluetooth_chip_layout_dips, bluetooth_visible_selection,
};
use opentaskbar_widgets::telemetry::BluetoothDeviceKind;

use crate::dock::dcomp::*;

/// 24x24 Lucide-style outline stroke path for wireless earbuds.
pub(crate) const EARBUDS_SVG_PATH: &str =
    "M7.8 5.2a3.1 3.1 0 1 0 0 6.2h1.3v7.4 M16.2 5.2a3.1 3.1 0 1 1 0 6.2h-1.3v7.4";
/// 12x12 filled lightning bolt path.
const BOLT_12_PATH: &str = "M7.1 0.8L2.4 6.6h3.2L4.8 11.2l4.8-5.8H6.4l.7-4.6Z";
/// 12x12 filled crescent moon path.
const MOON_12_PATH: &str = "M9.4 7.7A4.2 4.2 0 0 1 4.3 2.6a4.3 4.3 0 1 0 5.1 5.1Z";

#[inline]
pub(crate) fn wireless_device_svg_path(
    kind: BluetoothDeviceKind,
    is_earbuds: bool,
) -> &'static str {
    if is_earbuds {
        return EARBUDS_SVG_PATH;
    }
    let key = match kind {
        BluetoothDeviceKind::Mouse => "IconMouse",
        BluetoothDeviceKind::Keyboard => "IconKeyboard",
        BluetoothDeviceKind::Headphones => "IconHeadphones",
        BluetoothDeviceKind::Gamepad => "IconGamepad",
        BluetoothDeviceKind::Speaker => "IconVolume",
        BluetoothDeviceKind::Watch => "IconWatch",
        BluetoothDeviceKind::Phone => "IconPhone",
        BluetoothDeviceKind::Generic => "IconBluetooth",
    };
    design::icons::lucide(key).unwrap_or("M7 7l10 10-5 5V2l5 5L7 17")
}

#[derive(Clone, Copy)]
pub(crate) struct StateTones {
    pub tone: Rgb,
    pub text: Rgb,
    pub icon: Rgb,
    pub soft_alpha: f32,
    pub item_alpha: f32,
}

#[inline]
pub(crate) fn emerald_rgb(is_dark: bool) -> Rgb {
    if is_dark {
        (0x34, 0xd3, 0x99)
    } else {
        (0x05, 0x96, 0x69)
    }
}

#[inline]
pub(crate) fn danger_solid_rgb(is_dark: bool) -> Rgb {
    if is_dark {
        (0xdc, 0x26, 0x26)
    } else {
        (0xb9, 0x1c, 0x1c)
    }
}

#[inline]
pub(crate) fn warning_text_rgb(pal: &design::Palette, is_dark: bool) -> Rgb {
    if is_dark {
        pal.warning
    } else {
        (0xb4, 0x53, 0x09)
    }
}

#[inline]
pub(crate) fn danger_text_rgb(_pal: &design::Palette, is_dark: bool) -> Rgb {
    if is_dark {
        (0xf8, 0x71, 0x71)
    } else {
        (0xb9, 0x1c, 0x1c)
    }
}

/// Resolves semantic state colours following Correction #1:
/// emerald green ONLY for `Charging`, accent colour for `Normal`.
#[must_use]
pub(crate) fn state_tones(
    state: WirelessChipState,
    pal: &design::Palette,
    is_dark: bool,
) -> StateTones {
    match state {
        WirelessChipState::Normal => StateTones {
            tone: pal.accent,
            text: pal.text_primary,
            icon: pal.text_primary,
            soft_alpha: if is_dark { 0.14 } else { 0.11 },
            item_alpha: 1.0,
        },
        WirelessChipState::Charging => {
            let em = emerald_rgb(is_dark);
            StateTones {
                tone: em,
                text: em,
                icon: pal.text_primary,
                soft_alpha: if is_dark { 0.16 } else { 0.13 },
                item_alpha: 1.0,
            }
        }
        WirelessChipState::Low => {
            let wt = warning_text_rgb(pal, is_dark);
            StateTones {
                tone: pal.warning,
                text: wt,
                icon: wt,
                soft_alpha: if is_dark { 0.14 } else { 0.13 },
                item_alpha: 1.0,
            }
        }
        WirelessChipState::Critical => {
            let dt = danger_text_rgb(pal, is_dark);
            StateTones {
                tone: pal.danger,
                text: dt,
                icon: dt,
                soft_alpha: if is_dark { 0.16 } else { 0.11 },
                item_alpha: 1.0,
            }
        }
        WirelessChipState::Sleeping => StateTones {
            tone: pal.text_secondary,
            text: pal.text_secondary,
            icon: pal.text_secondary,
            soft_alpha: 0.12,
            item_alpha: 0.80,
        },
        WirelessChipState::Disconnected => StateTones {
            tone: pal.text_secondary,
            text: pal.text_secondary,
            icon: pal.text_secondary,
            soft_alpha: 0.0,
            item_alpha: 0.66,
        },
    }
}

fn format_chip_pct(dev: &BluetoothChipDevice) -> String {
    if dev.state == WirelessChipState::Disconnected {
        return "—".to_owned();
    }
    let pct = crate::widgets::format_percent(dev.percent);
    if dev.state == WirelessChipState::Sleeping || dev.coarse {
        format!("~{pct}")
    } else {
        pct
    }
}

unsafe fn make_stroke(
    engine: &DcompEngine,
    round_caps: bool,
    dashes: Option<&[f32]>,
) -> Option<ID2D1StrokeStyle> {
    let cap = if round_caps {
        D2D1_CAP_STYLE_ROUND
    } else {
        D2D1_CAP_STYLE_FLAT
    };
    let props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: cap,
        endCap: cap,
        dashCap: cap,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        dashStyle: if dashes.is_some() {
            D2D1_DASH_STYLE_CUSTOM
        } else {
            D2D1_DASH_STYLE_SOLID
        },
        ..Default::default()
    };
    let base: ID2D1Factory = engine.d2d_factory.cast().ok()?;
    unsafe { base.CreateStrokeStyle(&raw const props, dashes).ok() }
}

/// Draws a non-colour semantic status badge (`△`, solid `!`, bolt, moon, `×`)
/// centered inside `(cx, cy)` with size `sz` DIPs.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_state_badge(
    engine: &DcompEngine,
    dc: &ID2D1RenderTarget,
    state: WirelessChipState,
    cx: f32,
    cy: f32,
    sz: f32,
    pal: &design::Palette,
    is_dark: bool,
    alpha: f32,
) -> Result<()> {
    match state {
        WirelessChipState::Normal => Ok(()),
        WirelessChipState::Charging => {
            let half = sz * 0.52;
            let dst = rect(cx - half, cy - half, cx + half, cy + half);
            unsafe {
                design::brand_paths::draw_path_data_fill_viewbox(
                    &engine.d2d_factory,
                    dc,
                    BOLT_12_PATH,
                    12.0,
                    dst,
                    emerald_rgb(is_dark),
                    alpha,
                )
            }
        }
        WirelessChipState::Low => {
            // Hollow outlined triangle (light weight, clearly distinct from solid critical circle).
            let half = sz * 0.48;
            let wt = warning_text_rgb(pal, is_dark);
            unsafe {
                let path = engine.d2d_factory.CreatePathGeometry()?;
                let sink = path.Open()?;
                sink.BeginFigure(
                    Vector2 {
                        X: cx,
                        Y: cy - half,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                sink.AddLine(Vector2 {
                    X: cx + half,
                    Y: cy + half * 0.85,
                });
                sink.AddLine(Vector2 {
                    X: cx - half,
                    Y: cy + half * 0.85,
                });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                sink.Close()?;
                let brush = dc.CreateSolidColorBrush(&color_rgba(wt.0, wt.1, wt.2, alpha), None)?;
                let style = make_stroke(engine, true, None);
                dc.DrawGeometry(&path, &brush, (sz * 0.16).clamp(1.25, 1.7), style.as_ref());
            }
            Ok(())
        }
        WirelessChipState::Critical => {
            // Heavy solid filled danger circle with crisp white "!" mark.
            let r = sz * 0.52;
            let bg = danger_solid_rgb(is_dark);
            unsafe {
                let bg_b = dc.CreateSolidColorBrush(&color_rgba(bg.0, bg.1, bg.2, alpha), None)?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: r,
                        radiusY: r,
                    },
                    &bg_b,
                );
                let fg_b = dc.CreateSolidColorBrush(&color_rgba(255, 255, 255, alpha), None)?;
                let stem_w = (r * 0.36).clamp(1.3, 1.9);
                dc.DrawLine(
                    Vector2 {
                        X: cx,
                        Y: cy - r * 0.50,
                    },
                    Vector2 {
                        X: cx,
                        Y: cy + r * 0.14,
                    },
                    &fg_b,
                    stem_w,
                    Some(&engine.round_stroke),
                );
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: cx,
                            Y: cy + r * 0.52,
                        },
                        radiusX: (stem_w * 0.55).max(0.85),
                        radiusY: (stem_w * 0.55).max(0.85),
                    },
                    &fg_b,
                );
            }
            Ok(())
        }
        WirelessChipState::Sleeping => {
            let half = sz * 0.48;
            let dst = rect(cx - half, cy - half, cx + half, cy + half);
            unsafe {
                design::brand_paths::draw_path_data_fill_viewbox(
                    &engine.d2d_factory,
                    dc,
                    MOON_12_PATH,
                    12.0,
                    dst,
                    pal.text_secondary,
                    alpha * 0.92,
                )
            }
        }
        WirelessChipState::Disconnected => {
            let half = sz * 0.34;
            let c = pal.text_secondary;
            unsafe {
                let b = dc.CreateSolidColorBrush(&color_rgba(c.0, c.1, c.2, alpha * 0.85), None)?;
                let sw = (sz * 0.17).clamp(1.2, 1.7);
                dc.DrawLine(
                    Vector2 {
                        X: cx - half,
                        Y: cy - half,
                    },
                    Vector2 {
                        X: cx + half,
                        Y: cy + half,
                    },
                    &b,
                    sw,
                    Some(&engine.round_stroke),
                );
                dc.DrawLine(
                    Vector2 {
                        X: cx + half,
                        Y: cy - half,
                    },
                    Vector2 {
                        X: cx - half,
                        Y: cy + half,
                    },
                    &b,
                    sw,
                    Some(&engine.round_stroke),
                );
            }
            Ok(())
        }
    }
}

/// Draws a pixel-aligned circular battery ring starting at 12 o'clock (`-PI/2`),
/// with optional bounded charging sheen gliding strictly along `(cx, cy, r)`.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_battery_ring(
    engine: &DcompEngine,
    dc: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    ring_d: f32,
    stroke_w: f32,
    ratio: f32,
    dev: &BluetoothChipDevice,
    tones: StateTones,
    is_dark: bool,
    alpha: f32,
    charge_sheen: Option<f32>,
) -> Result<()> {
    let r = (ring_d - stroke_w) * 0.5 - 0.5;
    if r <= 1.0 {
        return Ok(());
    }
    let track_a = if is_dark { 0.18 } else { 0.16 } * alpha;
    let track_rgb = if is_dark {
        (0xff, 0xff, 0xff)
    } else {
        (0x18, 0x18, 0x1b)
    };
    let track_col = color_rgba(track_rgb.0, track_rgb.1, track_rgb.2, track_a);

    unsafe {
        if dev.coarse && dev.state != WirelessChipState::Disconnected {
            let filled_steps = ((ratio * 4.0).round() as usize).clamp(1, 4);
            let gap_rad = 0.24_f32;
            let seg_sweep = (TAU * 0.25 - gap_rad).max(0.1);
            for i in 0..4 {
                let start = -FRAC_PI_2 + i as f32 * (TAU * 0.25) + gap_rad * 0.5;
                design::brand_paths::draw_circular_arc(
                    &engine.d2d_factory,
                    dc,
                    cx,
                    cy,
                    r,
                    start,
                    seg_sweep,
                    track_col,
                    stroke_w,
                    Some(&engine.round_stroke),
                )?;
                if i < filled_steps {
                    let col = color_rgba(tones.tone.0, tones.tone.1, tones.tone.2, alpha);
                    design::brand_paths::draw_circular_arc(
                        &engine.d2d_factory,
                        dc,
                        cx,
                        cy,
                        r,
                        start,
                        seg_sweep,
                        col,
                        stroke_w,
                        Some(&engine.round_stroke),
                    )?;
                }
            }
            return Ok(());
        }

        // Background track ring (dotted when disconnected).
        let disc_dashes = [1.1_f32, 1.4];
        let track_style = if dev.state == WirelessChipState::Disconnected {
            make_stroke(engine, false, Some(&disc_dashes))
        } else {
            None
        };
        design::brand_paths::draw_circular_arc(
            &engine.d2d_factory,
            dc,
            cx,
            cy,
            r,
            -FRAC_PI_2,
            TAU,
            track_col,
            stroke_w,
            track_style.as_ref(),
        )?;

        if dev.state == WirelessChipState::Disconnected {
            return Ok(());
        }

        let clamped = ratio.clamp(0.03, 1.0);
        let sweep = TAU * clamped;
        let sleep_dashes = [1.4_f32, 1.3];
        let (arc_style, arc_a) = if dev.state == WirelessChipState::Sleeping {
            (
                make_stroke(engine, false, Some(&sleep_dashes)),
                alpha * 0.78,
            )
        } else {
            (Some(engine.round_stroke.clone()), alpha)
        };
        let arc_col = color_rgba(tones.tone.0, tones.tone.1, tones.tone.2, arc_a);
        design::brand_paths::draw_circular_arc(
            &engine.d2d_factory,
            dc,
            cx,
            cy,
            r,
            -FRAC_PI_2,
            sweep,
            arc_col,
            stroke_w,
            arc_style.as_ref(),
        )?;

        // Bounded charging sheen gliding strictly along the exact same (cx, cy, r)
        // inside the true filled arc (`-FRAC_PI_2 .. -FRAC_PI_2 + sweep`).
        if dev.state == WirelessChipState::Charging
            && let Some(t) = charge_sheen
        {
            let t = t.clamp(0.0, 1.0);
            let env = if t < 0.2 {
                t / 0.2
            } else if t > 0.8 {
                (1.0 - t) / 0.2
            } else {
                1.0
            };
            let sheen_sweep = (sweep * 0.34).clamp(0.25, TAU * 0.22).min(sweep);
            let travel = (sweep - sheen_sweep).max(0.0);
            let sheen_start = -FRAC_PI_2 + travel * t;
            let sheen_rgb = if is_dark {
                (0xec, 0xfd, 0xf5)
            } else {
                (0xff, 0xff, 0xff)
            };
            let sheen_col = color_rgba(
                sheen_rgb.0,
                sheen_rgb.1,
                sheen_rgb.2,
                env * if is_dark { 0.85 } else { 0.78 } * alpha,
            );
            design::brand_paths::draw_circular_arc(
                &engine.d2d_factory,
                dc,
                cx,
                cy,
                r,
                sheen_start,
                sheen_sweep,
                sheen_col,
                stroke_w,
                Some(&engine.round_stroke),
            )?;
        }
    }
    Ok(())
}

/// Draws a bounded horizontal sheen highlight clipped strictly inside `[x, x + fill_w]`.
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn draw_horizontal_charge_sheen(
    dc: &ID2D1RenderTarget,
    x: f32,
    y: f32,
    fill_w: f32,
    h: f32,
    t: f32,
    is_dark: bool,
    alpha: f32,
) -> Result<()> {
    if fill_w <= 2.0 || h <= 0.5 {
        return Ok(());
    }
    let t = t.clamp(0.0, 1.0);
    let env = if t < 0.2 {
        t / 0.2
    } else if t > 0.8 {
        (1.0 - t) / 0.2
    } else {
        1.0
    };
    let sheen_w = (fill_w * 0.52).max(12.0);
    let sx = x - sheen_w + (fill_w + sheen_w * 1.4) * t;
    let sheen_rgb = if is_dark {
        (0xec, 0xfd, 0xf5)
    } else {
        (0xff, 0xff, 0xff)
    };
    let peak_a = env * if is_dark { 0.42 } else { 0.52 } * alpha;
    unsafe {
        let clip_rc = rect(x, y, x + fill_w, y + h);
        dc.PushAxisAlignedClip(
            &raw const clip_rc,
            windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        );
        let stops = dc.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: color_rgba(sheen_rgb.0, sheen_rgb.1, sheen_rgb.2, 0.0),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.5,
                    color: color_rgba(sheen_rgb.0, sheen_rgb.1, sheen_rgb.2, peak_a),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: color_rgba(sheen_rgb.0, sheen_rgb.1, sheen_rgb.2, 0.0),
                },
            ],
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )?;
        let brush = dc.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: sx, Y: y },
                endPoint: Vector2 {
                    X: sx + sheen_w,
                    Y: y,
                },
            },
            None,
            &stops,
        )?;
        dc.FillRectangle(&raw const clip_rc, &brush);
        dc.PopAxisAlignedClip();
    }
    Ok(())
}

/// Draws the `+N` overflow counter pill with alert tinting when hidden devices
/// are critical or low.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_overflow_pill(
    dc: &ID2D1RenderTarget,
    x: f32,
    cy: f32,
    overflow: usize,
    alert: Option<WirelessChipState>,
    pal: &design::Palette,
    is_dark: bool,
    alpha: f32,
    fmt: &IDWriteTextFormat,
    draw_text: &dyn Fn(&str, &IDWriteTextFormat, D2D_RECT_F, &ID2D1SolidColorBrush),
) -> Result<()> {
    let w = 24.0_f32;
    let h = 18.0_f32;
    let top = cy - h * 0.5;
    let (bg_c, bd_c, fg_c) = match alert {
        Some(WirelessChipState::Critical) => {
            let bg = danger_solid_rgb(is_dark);
            (
                color_rgba(bg.0, bg.1, bg.2, alpha),
                color_rgba(bg.0, bg.1, bg.2, alpha),
                color_rgba(255, 255, 255, alpha),
            )
        }
        Some(WirelessChipState::Low) => {
            let wt = warning_text_rgb(pal, is_dark);
            (
                color_rgba(pal.warning.0, pal.warning.1, pal.warning.2, 0.16 * alpha),
                color_rgba(wt.0, wt.1, wt.2, 0.50 * alpha),
                color_rgba(wt.0, wt.1, wt.2, alpha),
            )
        }
        _ => (
            color_rgba(
                pal.text_primary.0,
                pal.text_primary.1,
                pal.text_primary.2,
                if is_dark { 0.08 } else { 0.06 } * alpha,
            ),
            color_rgba(
                pal.border_rgb.0,
                pal.border_rgb.1,
                pal.border_rgb.2,
                0.85 * alpha,
            ),
            color_rgba(
                pal.text_secondary.0,
                pal.text_secondary.1,
                pal.text_secondary.2,
                0.96 * alpha,
            ),
        ),
    };
    unsafe {
        let bg_b = dc.CreateSolidColorBrush(&raw const bg_c, None)?;
        let bd_b = dc.CreateSolidColorBrush(&raw const bd_c, None)?;
        let fg_b = dc.CreateSolidColorBrush(&raw const fg_c, None)?;
        let rr = rrect(x, top, x + w, top + h, h * 0.5);
        dc.FillRoundedRectangle(&raw const rr, &bg_b);
        dc.DrawRoundedRectangle(&raw const rr, &bd_b, 1.0, None);
        let label = format!("+{overflow}");
        draw_text(&label, fmt, rect(x, top, x + w, top + h), &fg_b);
    }
    Ok(())
}

/// Paints the Wireless & Bluetooth Batteries dock chip across all 6 appearances.
/// `Classic` delegates directly to the exact pre-redesign rendering rules.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)]
pub(crate) unsafe fn paint_wireless_battery_chip(
    engine: &DcompEngine,
    dc: &ID2D1RenderTarget,
    appearance: WirelessBatteryAppearance,
    tier: WirelessBatterySizeTier,
    devices: &[BluetoothChipDevice],
    width_dips: f32,
    height_dips: f32,
    is_dark: bool,
    pal: &design::Palette,
    motion: Option<&WirelessChipMotionState>,
    tr_brush: &ID2D1SolidColorBrush,
    s_brush: &ID2D1SolidColorBrush,
    fmt_11_b_l: &IDWriteTextFormat,
    fmt_10_b_l: &IDWriteTextFormat,
    fmt_10_b_c: &IDWriteTextFormat,
    fmt_10_l: &IDWriteTextFormat,
    fmt_9_l: &IDWriteTextFormat,
    draw_glyph: &dyn Fn(&str, D2D_RECT_F, f32, Rgb, f32) -> Result<()>,
    draw_vdiv: &dyn Fn(f32, f32),
    measure_text_w: &dyn Fn(&str, &IDWriteTextFormat) -> f32,
    draw_text: &dyn Fn(&str, &IDWriteTextFormat, D2D_RECT_F, &ID2D1SolidColorBrush),
) -> Result<()> {
    let resolved = appearance.resolved();
    let cy = height_dips * 0.5;
    let switch_alpha = motion.map_or(1.0, |m| m.switch_alpha.clamp(0.0, 1.0));
    let charge_sheen = motion.and_then(|m| m.charge_sheen);

    // ------------------------------------------------------------------
    // 1. CLASSIC (Klasik Çubuk) — Exact pre-redesign paint.rs rendering!
    // ------------------------------------------------------------------
    if resolved == WirelessBatteryAppearance::Classic {
        let shown: Vec<&BluetoothChipDevice> = devices
            .iter()
            .filter(|d| d.state != WirelessChipState::Disconnected)
            .take(crate::widgets::BLUETOOTH_MAX_TILES)
            .collect();
        if shown.is_empty() {
            let sx = ((width_dips - 30.0) * 0.5).max(8.0);
            draw_glyph(
                "\u{E702}",
                rect(sx, cy - 7.5, sx + 14.0, cy + 7.5),
                13.5,
                pal.text_secondary,
                0.72 * switch_alpha,
            )?;
            draw_text(
                "—",
                fmt_11_b_l,
                rect(sx + 16.0, 0.0, width_dips - 6.0, height_dips),
                s_brush,
            );
            return Ok(());
        }
        let count = shown.len();
        let em = emerald_rgb(is_dark);
        let bar_y = (height_dips - 6.0).max(height_dips * 0.78);
        for (i, dev) in shown.iter().enumerate() {
            let (tx, tile_w) = crate::widgets::bluetooth_tile_span(width_dips, count, i);
            if i > 0 {
                draw_vdiv(tx - 1.5, 18.0);
            }
            let stale = dev.state == WirelessChipState::Sleeping;
            let charging = !stale && dev.state == WirelessChipState::Charging;
            let low = !stale && !charging && dev.classic_low;
            let bar_col = if stale {
                pal.text_secondary
            } else if low {
                pal.warning
            } else if charging {
                em
            } else {
                pal.accent
            };
            draw_glyph(
                dev.kind.fluent_glyph(),
                rect(tx + 2.0, cy - 9.0, tx + 17.0, cy + 6.0),
                13.5,
                if low { pal.warning } else { pal.text_secondary },
                if stale { 0.62 } else { 0.94 } * switch_alpha,
            )?;
            let val_col = if stale {
                pal.text_secondary
            } else if low {
                pal.warning
            } else if charging {
                em
            } else {
                pal.text_primary
            };
            unsafe {
                let vb = dc.CreateSolidColorBrush(
                    &color_rgba(
                        val_col.0,
                        val_col.1,
                        val_col.2,
                        if stale { 0.72 } else { 0.98 } * switch_alpha,
                    ),
                    None,
                )?;
                let pct_str = crate::widgets::format_percent(dev.percent);
                let show_bolt = charging && tile_w >= 62.0;
                let pct_l = tx + 18.0;
                let pct_r = if show_bolt {
                    tx + tile_w - 13.0
                } else {
                    tx + tile_w - 2.0
                };
                let avail_w = (pct_r - pct_l).max(1.0);
                let pct_fmt = if measure_text_w(&pct_str, fmt_11_b_l) <= avail_w {
                    fmt_11_b_l
                } else if measure_text_w(&pct_str, fmt_10_b_l) <= avail_w {
                    fmt_10_b_l
                } else {
                    fmt_9_l
                };
                draw_text(&pct_str, pct_fmt, rect(pct_l, 0.0, pct_r, bar_y), &vb);
                if show_bolt {
                    draw_glyph(
                        "\u{E945}",
                        rect(tx + tile_w - 12.0, cy - 7.5, tx + tile_w - 1.0, cy + 4.5),
                        9.5,
                        em,
                        0.96 * switch_alpha,
                    )?;
                }
                let ratio = motion.map_or(dev.percent as f32 / 100.0, |m| m.ratios[i]);
                draw_bar(
                    dc,
                    tx + 4.0,
                    bar_y,
                    (tile_w - 8.0).max(8.0),
                    2.0,
                    1.0,
                    ratio,
                    1.5,
                    tr_brush,
                    bar_col,
                    if stale { 0.45 } else { 0.95 } * switch_alpha,
                )?;
            }
        }
        return Ok(());
    }

    // ------------------------------------------------------------------
    // Shared empty state for non-classic appearances
    // ------------------------------------------------------------------
    let (shown, overflow, overflow_alert) = bluetooth_visible_selection(resolved, tier, devices);
    if shown.is_empty() {
        let bt_path = wireless_device_svg_path(BluetoothDeviceKind::Generic, false);
        let show_no_dev = resolved == WirelessBatteryAppearance::SingleFocus
            && tier != WirelessBatterySizeTier::ExtraSmall;
        let label = if show_no_dev {
            opentaskbar_core::i18n::t("WirelessBatteryEmptyState")
        } else {
            "—"
        };
        let label_fmt = if show_no_dev { fmt_10_l } else { fmt_11_b_l };
        let text_w = measure_text_w(label, label_fmt).min((width_dips - 28.0).max(10.0));
        let ico_sz = 13.5_f32;
        let gap = 5.0_f32;
        let total = ico_sz + gap + text_w;
        let sx = ((width_dips - total) * 0.5).max(7.0);
        unsafe {
            design::brand_paths::draw_path_data_stroke_24(
                &engine.d2d_factory,
                dc,
                bt_path,
                rect(sx, cy - ico_sz * 0.5, sx + ico_sz, cy + ico_sz * 0.5),
                pal.text_secondary,
                0.76 * switch_alpha,
                Some(&engine.round_stroke),
                1.85,
            )?;
        }
        draw_text(
            label,
            label_fmt,
            rect(sx + ico_sz + gap, 0.0, width_dips - 5.0, height_dips),
            s_brush,
        );
        return Ok(());
    }

    let (natural_w, spans, more_x) = bluetooth_chip_layout_dips(resolved, tier, devices);
    let x_scale = if natural_w > 0.0 {
        width_dips / natural_w
    } else {
        1.0
    };
    let ratio_for = |slot: usize, dev: &BluetoothChipDevice| -> f32 {
        if dev.state == WirelessChipState::Disconnected {
            0.0
        } else {
            motion.map_or(dev.percent as f32 / 100.0, |m| {
                m.ratios[slot.min(5)].clamp(0.0, 1.0)
            })
        }
    };

    match (resolved, tier) {
        // --------------------------------------------------------------
        // 2. RING (Halka) & 32 px RingPercent fallback
        // --------------------------------------------------------------
        (WirelessBatteryAppearance::Ring, _)
        | (WirelessBatteryAppearance::RingPercent, WirelessBatterySizeTier::ExtraSmall) => {
            let ring_d = match tier {
                WirelessBatterySizeTier::Medium => 28.0,
                WirelessBatterySizeTier::ExtraSmall => (height_dips - 2.0).clamp(12.0, 26.0),
                _ => 24.0,
            };
            let stroke_w = if tier == WirelessBatterySizeTier::ExtraSmall {
                2.4
            } else {
                2.2
            };
            let ico_sz = match tier {
                WirelessBatterySizeTier::Medium => 13.5,
                WirelessBatterySizeTier::ExtraSmall => 12.5,
                _ => 11.5,
            };
            for (slot, &(dev_idx, raw_l, raw_w)) in spans.iter().enumerate() {
                let dev = &devices[dev_idx];
                let tones = state_tones(dev.state, pal, is_dark);
                let alpha = tones.item_alpha * switch_alpha;
                let tl = raw_l * x_scale;
                let tw = raw_w * x_scale;
                let has_badge = dev.state.has_side_badge();
                let show_crit_bar = dev.state == WirelessChipState::Critical
                    && tier != WirelessBatterySizeTier::ExtraSmall;
                let ring_cy = if show_crit_bar { cy - 1.5 } else { cy };
                let badge_w = if has_badge { 10.5 } else { 0.0 };
                let ring_cx = tl + (tw - badge_w) * 0.5;

                unsafe {
                    draw_battery_ring(
                        engine,
                        dc,
                        ring_cx,
                        ring_cy,
                        ring_d,
                        stroke_w,
                        ratio_for(slot, dev),
                        dev,
                        tones,
                        is_dark,
                        alpha,
                        charge_sheen,
                    )?;
                    let path = wireless_device_svg_path(dev.kind, dev.is_earbuds);
                    design::brand_paths::draw_path_data_stroke_24(
                        &engine.d2d_factory,
                        dc,
                        path,
                        rect(
                            ring_cx - ico_sz * 0.5,
                            ring_cy - ico_sz * 0.5,
                            ring_cx + ico_sz * 0.5,
                            ring_cy + ico_sz * 0.5,
                        ),
                        tones.icon,
                        alpha,
                        Some(&engine.round_stroke),
                        1.9,
                    )?;
                    if show_crit_bar {
                        let cbg = danger_solid_rgb(is_dark);
                        let cb = dc
                            .CreateSolidColorBrush(&color_rgba(cbg.0, cbg.1, cbg.2, alpha), None)?;
                        let bar_t = (ring_cy + ring_d * 0.5 + 1.5).min(height_dips - 3.0);
                        dc.FillRoundedRectangle(
                            &rrect(ring_cx - 7.0, bar_t, ring_cx + 7.0, bar_t + 2.0, 1.0),
                            &cb,
                        );
                    }
                    if has_badge {
                        let bx = ring_cx + ring_d * 0.5 + 6.5;
                        draw_state_badge(engine, dc, dev.state, bx, cy, 9.2, pal, is_dark, alpha)?;
                    }
                }
            }
        }

        // --------------------------------------------------------------
        // 3. RING WITH PERCENT (Halka ve Yüzde) — 58/48 stacked, 40 inline
        // --------------------------------------------------------------
        (WirelessBatteryAppearance::RingPercent, _) => {
            let inline = tier == WirelessBatterySizeTier::Small;
            let ring_d = if tier == WirelessBatterySizeTier::Medium {
                23.0
            } else if inline {
                22.0
            } else {
                19.0
            };
            let stroke_w = if tier == WirelessBatterySizeTier::Medium {
                2.2
            } else {
                2.0
            };
            let ico_sz = if tier == WirelessBatterySizeTier::Medium {
                11.0
            } else {
                9.5
            };
            for (slot, &(dev_idx, raw_l, raw_w)) in spans.iter().enumerate() {
                let dev = &devices[dev_idx];
                let tones = state_tones(dev.state, pal, is_dark);
                let alpha = tones.item_alpha * switch_alpha;
                let tl = raw_l * x_scale;
                let tw = raw_w * x_scale;
                if slot > 0 {
                    draw_vdiv(tl - 1.5 * x_scale, height_dips * 0.50);
                }
                let pct_str = format_chip_pct(dev);
                let has_badge = dev.state.has_side_badge();
                let is_crit = dev.state == WirelessChipState::Critical;

                unsafe {
                    let tb = dc.CreateSolidColorBrush(
                        &color_rgba(tones.text.0, tones.text.1, tones.text.2, alpha),
                        None,
                    )?;
                    if inline {
                        // 40 px Small taskbar fallback: ring on left + inline badge & percent on right.
                        let ring_cx = tl + 4.0 + ring_d * 0.5;
                        draw_battery_ring(
                            engine,
                            dc,
                            ring_cx,
                            cy,
                            ring_d,
                            stroke_w,
                            ratio_for(slot, dev),
                            dev,
                            tones,
                            is_dark,
                            alpha,
                            charge_sheen,
                        )?;
                        let path = wireless_device_svg_path(dev.kind, dev.is_earbuds);
                        design::brand_paths::draw_path_data_stroke_24(
                            &engine.d2d_factory,
                            dc,
                            path,
                            rect(
                                ring_cx - ico_sz * 0.5,
                                cy - ico_sz * 0.5,
                                ring_cx + ico_sz * 0.5,
                                cy + ico_sz * 0.5,
                            ),
                            tones.icon,
                            alpha,
                            Some(&engine.round_stroke),
                            1.95,
                        )?;
                        let mut rx = ring_cx + ring_d * 0.5 + 5.0;
                        let text_cy = if is_crit { cy - 1.5 } else { cy };
                        if has_badge {
                            draw_state_badge(
                                engine,
                                dc,
                                dev.state,
                                rx + 4.5,
                                text_cy,
                                9.0,
                                pal,
                                is_dark,
                                alpha,
                            )?;
                            rx += 11.0;
                        }
                        draw_text(
                            &pct_str,
                            fmt_10_b_l,
                            rect(rx, text_cy - 7.0, tl + tw - 2.0, text_cy + 7.0),
                            &tb,
                        );
                        if is_crit {
                            let cbg = danger_solid_rgb(is_dark);
                            let cb = dc.CreateSolidColorBrush(
                                &color_rgba(cbg.0, cbg.1, cbg.2, alpha),
                                None,
                            )?;
                            dc.FillRoundedRectangle(
                                &rrect(
                                    ring_cx + ring_d * 0.5 + 5.0,
                                    text_cy + 6.5,
                                    (tl + tw - 4.0).min(ring_cx + ring_d * 0.5 + 24.0),
                                    text_cy + 8.3,
                                    0.9,
                                ),
                                &cb,
                            );
                        }
                    } else {
                        // 48 px Compact & 58 px Medium: stacked ring above percent.
                        let tile_cx = tl + tw * 0.5;
                        let ring_cy = if tier == WirelessBatterySizeTier::Medium {
                            4.0 + ring_d * 0.5
                        } else {
                            2.5 + ring_d * 0.5
                        };
                        draw_battery_ring(
                            engine,
                            dc,
                            tile_cx,
                            ring_cy,
                            ring_d,
                            stroke_w,
                            ratio_for(slot, dev),
                            dev,
                            tones,
                            is_dark,
                            alpha,
                            charge_sheen,
                        )?;
                        let path = wireless_device_svg_path(dev.kind, dev.is_earbuds);
                        design::brand_paths::draw_path_data_stroke_24(
                            &engine.d2d_factory,
                            dc,
                            path,
                            rect(
                                tile_cx - ico_sz * 0.5,
                                ring_cy - ico_sz * 0.5,
                                tile_cx + ico_sz * 0.5,
                                ring_cy + ico_sz * 0.5,
                            ),
                            tones.icon,
                            alpha,
                            Some(&engine.round_stroke),
                            1.95,
                        )?;
                        let pct_fmt = if tier == WirelessBatterySizeTier::Medium {
                            fmt_10_b_l
                        } else {
                            fmt_9_l
                        };
                        let text_w = measure_text_w(&pct_str, pct_fmt);
                        let badge_sz = 8.2_f32;
                        let badge_gap = if has_badge { badge_sz + 2.5 } else { 0.0 };
                        let row_w = badge_gap + text_w;
                        let mut rx = (tile_cx - row_w * 0.5).max(tl + 1.0);
                        let row_top = ring_cy
                            + ring_d * 0.5
                            + if tier == WirelessBatterySizeTier::Medium {
                                1.5
                            } else {
                                0.5
                            };
                        let row_bot =
                            (height_dips - if is_crit { 3.5 } else { 1.0 }).max(row_top + 9.0);
                        let row_cy = (row_top + row_bot) * 0.5;
                        if has_badge {
                            draw_state_badge(
                                engine,
                                dc,
                                dev.state,
                                rx + badge_sz * 0.5,
                                row_cy,
                                badge_sz,
                                pal,
                                is_dark,
                                alpha,
                            )?;
                            rx += badge_gap;
                        }
                        draw_text(
                            &pct_str,
                            pct_fmt,
                            rect(rx, row_top, tl + tw - 1.0, row_bot),
                            &tb,
                        );
                        if is_crit {
                            let cbg = danger_solid_rgb(is_dark);
                            let cb = dc.CreateSolidColorBrush(
                                &color_rgba(cbg.0, cbg.1, cbg.2, alpha),
                                None,
                            )?;
                            dc.FillRoundedRectangle(
                                &rrect(
                                    tile_cx - 9.0,
                                    height_dips - 2.8,
                                    tile_cx + 9.0,
                                    height_dips - 1.0,
                                    0.9,
                                ),
                                &cb,
                            );
                        }
                    }
                }
            }
        }

        // --------------------------------------------------------------
        // 4. SINGLE FOCUS (Tek Odak)
        // --------------------------------------------------------------
        (WirelessBatteryAppearance::SingleFocus, _) => {
            let &(dev_idx, raw_l, raw_w) = &spans[0];
            let dev = &devices[dev_idx];
            let tones = state_tones(dev.state, pal, is_dark);
            let alpha = tones.item_alpha * switch_alpha;
            let tl = raw_l * x_scale;
            let tw = raw_w * x_scale;
            let mut x = tl + 2.0;

            unsafe {
                if dev.state == WirelessChipState::Critical {
                    let cbg = danger_solid_rgb(is_dark);
                    let cb =
                        dc.CreateSolidColorBrush(&color_rgba(cbg.0, cbg.1, cbg.2, alpha), None)?;
                    let bh = (height_dips * 0.46).clamp(14.0, 20.0);
                    dc.FillRoundedRectangle(
                        &rrect(x, cy - bh * 0.5, x + 2.6, cy + bh * 0.5, 1.3),
                        &cb,
                    );
                    x += 6.0;
                }
                // Tinted rounded icon well.
                let well_sz = if tier == WirelessBatterySizeTier::Medium {
                    25.0
                } else {
                    23.0
                };
                let well_t = cy - well_sz * 0.5;
                let well_bg = dc.CreateSolidColorBrush(
                    &color_rgba(
                        tones.tone.0,
                        tones.tone.1,
                        tones.tone.2,
                        tones.soft_alpha * alpha,
                    ),
                    None,
                )?;
                let well_bd = dc.CreateSolidColorBrush(
                    &color_rgba(tones.tone.0, tones.tone.1, tones.tone.2, 0.28 * alpha),
                    None,
                )?;
                let well_rr = rrect(x, well_t, x + well_sz, well_t + well_sz, 7.0);
                dc.FillRoundedRectangle(&raw const well_rr, &well_bg);
                dc.DrawRoundedRectangle(&raw const well_rr, &well_bd, 1.0, None);
                let ico_col = if dev.state == WirelessChipState::Normal {
                    tones.tone
                } else {
                    tones.text
                };
                let ico_sz = 13.0_f32;
                let path = wireless_device_svg_path(dev.kind, dev.is_earbuds);
                design::brand_paths::draw_path_data_stroke_24(
                    &engine.d2d_factory,
                    dc,
                    path,
                    rect(
                        x + (well_sz - ico_sz) * 0.5,
                        cy - ico_sz * 0.5,
                        x + (well_sz + ico_sz) * 0.5,
                        cy + ico_sz * 0.5,
                    ),
                    ico_col,
                    alpha,
                    Some(&engine.round_stroke),
                    1.85,
                )?;
                x += well_sz + 7.0;

                // Right-aligned badge + percent.
                let pct_str = format_chip_pct(dev);
                let pct_w = measure_text_w(&pct_str, fmt_11_b_l) + 2.0;
                let has_badge = dev.state.has_side_badge();
                let badge_w = if has_badge { 12.5 } else { 0.0 };
                let right_r = tl + tw - 4.0;
                let pct_l = (right_r - pct_w).max(x + 36.0);
                let right_start = pct_l - badge_w;

                let tb = dc.CreateSolidColorBrush(
                    &color_rgba(tones.text.0, tones.text.1, tones.text.2, alpha),
                    None,
                )?;
                if has_badge {
                    draw_state_badge(
                        engine,
                        dc,
                        dev.state,
                        right_start + 5.0,
                        cy,
                        9.5,
                        pal,
                        is_dark,
                        alpha,
                    )?;
                }
                draw_text(
                    &pct_str,
                    fmt_11_b_l,
                    rect(pct_l, 0.0, right_r, height_dips),
                    &tb,
                );

                // Middle column: device name (hidden at 32 px ExtraSmall) + 4 px bar.
                let mid_r = (right_start - 7.0).max(x + 28.0);
                let bar_w = (mid_r - x).max(24.0);
                let bar_h = 4.0_f32;
                let bar_y = if tier == WirelessBatterySizeTier::ExtraSmall {
                    cy - bar_h * 0.5
                } else {
                    let nb = dc.CreateSolidColorBrush(
                        &color_rgba(
                            pal.text_secondary.0,
                            pal.text_secondary.1,
                            pal.text_secondary.2,
                            0.95 * alpha,
                        ),
                        None,
                    )?;
                    draw_text(
                        &dev.name,
                        fmt_10_b_l,
                        rect(x, cy - 12.0, mid_r, cy + 1.0),
                        &nb,
                    );
                    cy + 4.0
                };
                let ratio = ratio_for(0, dev);
                dc.FillRoundedRectangle(&rrect(x, bar_y, x + bar_w, bar_y + bar_h, 2.0), tr_brush);
                let fill_w = (bar_w * ratio).clamp(0.0, bar_w);
                if fill_w >= 1.5 {
                    let fb = dc.CreateSolidColorBrush(
                        &color_rgba(
                            tones.tone.0,
                            tones.tone.1,
                            tones.tone.2,
                            if dev.state == WirelessChipState::Sleeping {
                                0.72
                            } else {
                                0.96
                            } * alpha,
                        ),
                        None,
                    )?;
                    if dev.state == WirelessChipState::Sleeping {
                        let mut dx = x;
                        while dx < x + fill_w {
                            let seg_r = (dx + 3.0).min(x + fill_w);
                            dc.FillRoundedRectangle(
                                &rrect(dx, bar_y, seg_r, bar_y + bar_h, 1.0),
                                &fb,
                            );
                            dx += 5.5;
                        }
                    } else {
                        dc.FillRoundedRectangle(
                            &rrect(x, bar_y, x + fill_w.max(bar_h), bar_y + bar_h, 2.0),
                            &fb,
                        );
                        if dev.state == WirelessChipState::Charging
                            && let Some(t) = charge_sheen
                        {
                            draw_horizontal_charge_sheen(
                                dc, x, bar_y, fill_w, bar_h, t, is_dark, alpha,
                            )?;
                        }
                    }
                }
            }
        }

        // --------------------------------------------------------------
        // 5. COMPACT COLUMNS (Sıkı Sütunlar)
        // --------------------------------------------------------------
        (WirelessBatteryAppearance::CompactColumns, _) => {
            let ico_sz = if tier == WirelessBatterySizeTier::Medium {
                14.5
            } else {
                13.5
            };
            let tube_w = if tier == WirelessBatterySizeTier::Medium {
                5.5
            } else {
                5.0
            };
            for (slot, &(dev_idx, raw_l, raw_w)) in spans.iter().enumerate() {
                let dev = &devices[dev_idx];
                let tones = state_tones(dev.state, pal, is_dark);
                let alpha = tones.item_alpha * switch_alpha;
                let tl = raw_l * x_scale;
                let tw = raw_w * x_scale;
                if slot > 0 {
                    draw_vdiv(tl - 1.5 * x_scale, height_dips * 0.50);
                }
                let has_badge = dev.state.has_side_badge();
                let show_crit_bar = dev.state == WirelessChipState::Critical
                    && tier != WirelessBatterySizeTier::ExtraSmall;
                let ico_cx = tl + tw * 0.34;
                let tube_cx = tl + tw * 0.72;
                let ico_cy = if show_crit_bar { cy - 2.0 } else { cy };

                unsafe {
                    let path = wireless_device_svg_path(dev.kind, dev.is_earbuds);
                    design::brand_paths::draw_path_data_stroke_24(
                        &engine.d2d_factory,
                        dc,
                        path,
                        rect(
                            ico_cx - ico_sz * 0.5,
                            ico_cy - ico_sz * 0.5,
                            ico_cx + ico_sz * 0.5,
                            ico_cy + ico_sz * 0.5,
                        ),
                        tones.icon,
                        alpha,
                        Some(&engine.round_stroke),
                        1.85,
                    )?;
                    if show_crit_bar {
                        let cbg = danger_solid_rgb(is_dark);
                        let cb = dc
                            .CreateSolidColorBrush(&color_rgba(cbg.0, cbg.1, cbg.2, alpha), None)?;
                        dc.FillRoundedRectangle(
                            &rrect(
                                ico_cx - 5.5,
                                ico_cy + ico_sz * 0.5 + 2.0,
                                ico_cx + 5.5,
                                ico_cy + ico_sz * 0.5 + 4.0,
                                1.0,
                            ),
                            &cb,
                        );
                    }

                    let full_h = if tier == WirelessBatterySizeTier::Medium {
                        24.0
                    } else {
                        19.0
                    };
                    let tube_h = if has_badge { full_h - 6.0 } else { full_h };
                    let tube_bot = if has_badge {
                        cy + (tube_h + 10.5) * 0.5
                    } else {
                        cy + (tube_h + 2.5) * 0.5
                    };
                    let tube_top = tube_bot - tube_h;

                    if has_badge {
                        draw_state_badge(
                            engine,
                            dc,
                            dev.state,
                            tube_cx,
                            tube_top - 5.8,
                            8.6,
                            pal,
                            is_dark,
                            alpha,
                        )?;
                    } else {
                        // Tiny battery terminal cap above normal vertical tube.
                        dc.FillRoundedRectangle(
                            &rrect(
                                tube_cx - 1.6,
                                tube_top - 2.2,
                                tube_cx + 1.6,
                                tube_top - 0.5,
                                0.8,
                            ),
                            tr_brush,
                        );
                    }
                    let tl_x = tube_cx - tube_w * 0.5;
                    let tr_x = tube_cx + tube_w * 0.5;
                    dc.FillRoundedRectangle(
                        &rrect(tl_x, tube_top, tr_x, tube_bot, tube_w * 0.5),
                        tr_brush,
                    );
                    let ratio = ratio_for(slot, dev);
                    let fill_h = (tube_h * ratio).clamp(0.0, tube_h);
                    if fill_h >= 1.5 {
                        let fb = dc.CreateSolidColorBrush(
                            &color_rgba(
                                tones.tone.0,
                                tones.tone.1,
                                tones.tone.2,
                                if dev.state == WirelessChipState::Sleeping {
                                    0.72
                                } else {
                                    0.98
                                } * alpha,
                            ),
                            None,
                        )?;
                        if dev.state == WirelessChipState::Sleeping {
                            let mut dy = tube_bot;
                            while dy > tube_bot - fill_h {
                                let seg_t = (dy - 2.6).max(tube_bot - fill_h);
                                dc.FillRoundedRectangle(&rrect(tl_x, seg_t, tr_x, dy, 1.0), &fb);
                                dy -= 4.8;
                            }
                        } else {
                            let ft = (tube_bot - fill_h.max(tube_w)).max(tube_top);
                            dc.FillRoundedRectangle(
                                &rrect(tl_x, ft, tr_x, tube_bot, tube_w * 0.5),
                                &fb,
                            );
                        }
                    }
                }
            }
        }

        // --------------------------------------------------------------
        // 6. FILLED CAPSULE (Dolgulu Kapsül) — Correction #2: shine BEHIND text!
        // --------------------------------------------------------------
        (WirelessBatteryAppearance::FilledCapsule, _) => {
            let pill_h = if tier == WirelessBatterySizeTier::Medium {
                28.0
            } else {
                24.0
            };
            let pill_r = 7.0_f32;
            let ico_sz = 12.5_f32;
            for (slot, &(dev_idx, raw_l, raw_w)) in spans.iter().enumerate() {
                let dev = &devices[dev_idx];
                let tones = state_tones(dev.state, pal, is_dark);
                let alpha = tones.item_alpha * switch_alpha;
                let pl = raw_l * x_scale;
                let pw = raw_w * x_scale;
                let pt = cy - pill_h * 0.5;
                let pr = pl + pw;
                let pb = pt + pill_h;
                let ratio = ratio_for(slot, dev);
                let fill_w = (pw * ratio).clamp(0.0, pw);

                unsafe {
                    // 1. Pill background shell.
                    if dev.state != WirelessChipState::Disconnected {
                        let bg_rgb = if is_dark {
                            (0x22, 0x22, 0x28)
                        } else {
                            (0xf4, 0xf4, 0xf5)
                        };
                        let bg_b = dc.CreateSolidColorBrush(
                            &color_rgba(bg_rgb.0, bg_rgb.1, bg_rgb.2, 0.96 * alpha),
                            None,
                        )?;
                        dc.FillRoundedRectangle(&rrect(pl, pt, pr, pb, pill_r), &bg_b);
                    }

                    // 2. Horizontal chamber fill + 2 px bottom accent line + 3. Charging sheen
                    //    ALL clipped inside the pill AND painted BEFORE the foreground text!
                    let clip_geom = engine
                        .d2d_factory
                        .CreateRoundedRectangleGeometry(&rrect(pl, pt, pr, pb, pill_r))?;
                    let layer = dc.CreateLayer(None)?;
                    dc.PushLayer(
                        &windows::Win32::Graphics::Direct2D::D2D1_LAYER_PARAMETERS {
                            contentBounds: rect(pl, pt, pr, pb),
                            geometricMask: std::mem::ManuallyDrop::new(Some(clip_geom.into())),
                            maskAntialiasMode:
                                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            maskTransform: Matrix3x2::identity(),
                            opacity: 1.0,
                            opacityBrush: std::mem::ManuallyDrop::new(None),
                            layerOptions: D2D1_LAYER_OPTIONS_NONE,
                        },
                        &layer,
                    );

                    if fill_w >= 1.0 && dev.state != WirelessChipState::Disconnected {
                        let chamber_a = if is_dark { 0.24 } else { 0.18 } * alpha;
                        let chamber_b = dc.CreateSolidColorBrush(
                            &color_rgba(tones.tone.0, tones.tone.1, tones.tone.2, chamber_a),
                            None,
                        )?;
                        if dev.state == WirelessChipState::Sleeping {
                            // Subtle diagonal stripe hatch for sleeping chamber.
                            let stripe_b = dc.CreateSolidColorBrush(
                                &color_rgba(tones.tone.0, tones.tone.1, tones.tone.2, 0.15 * alpha),
                                None,
                            )?;
                            let mut sx = pl - pill_h;
                            while sx < pl + fill_w {
                                dc.DrawLine(
                                    Vector2 { X: sx, Y: pb },
                                    Vector2 {
                                        X: sx + pill_h,
                                        Y: pt,
                                    },
                                    &stripe_b,
                                    3.2,
                                    None,
                                );
                                sx += 7.0;
                            }
                        } else {
                            dc.FillRectangle(&rect(pl, pt, pl + fill_w, pb), &chamber_b);
                        }
                        // 2 px solid bottom hairline fill.
                        let line_b = dc.CreateSolidColorBrush(
                            &color_rgba(tones.tone.0, tones.tone.1, tones.tone.2, 0.98 * alpha),
                            None,
                        )?;
                        dc.FillRectangle(&rect(pl, pb - 2.0, pl + fill_w, pb), &line_b);

                        // Correction #2: charging shine stays strictly BEHIND the icon & percent!
                        if dev.state == WirelessChipState::Charging
                            && let Some(t) = charge_sheen
                        {
                            draw_horizontal_charge_sheen(
                                dc, pl, pt, fill_w, pill_h, t, is_dark, alpha,
                            )?;
                        }
                    }

                    // Solid 3 px left bar on critical.
                    if dev.state == WirelessChipState::Critical {
                        let cbg = danger_solid_rgb(is_dark);
                        let cb = dc
                            .CreateSolidColorBrush(&color_rgba(cbg.0, cbg.1, cbg.2, alpha), None)?;
                        dc.FillRectangle(&rect(pl, pt, pl + 3.0, pb), &cb);
                    }
                    dc.PopLayer();

                    // Pill border (dashed sleeping, dotted disconnected, danger critical).
                    let bd_col = match dev.state {
                        WirelessChipState::Critical => color_rgba(
                            pal.danger.0,
                            pal.danger.1,
                            pal.danger.2,
                            if is_dark { 0.56 } else { 0.46 } * alpha,
                        ),
                        WirelessChipState::Disconnected => color_rgba(
                            pal.border_rgb.0,
                            pal.border_rgb.1,
                            pal.border_rgb.2,
                            0.85 * alpha,
                        ),
                        _ => color_rgba(tones.tone.0, tones.tone.1, tones.tone.2, 0.34 * alpha),
                    };
                    let bd_b = dc.CreateSolidColorBrush(&raw const bd_col, None)?;
                    let sleep_dashes = [3.5_f32, 2.5];
                    let disc_dashes = [1.5_f32, 2.2];
                    let bd_style = match dev.state {
                        WirelessChipState::Sleeping => {
                            make_stroke(engine, false, Some(&sleep_dashes))
                        }
                        WirelessChipState::Disconnected => {
                            make_stroke(engine, false, Some(&disc_dashes))
                        }
                        _ => None,
                    };
                    dc.DrawRoundedRectangle(
                        &rrect(
                            pl + 0.5,
                            pt + 0.5,
                            pr - 0.5,
                            pb - 0.5,
                            (pill_r - 0.5).max(1.0),
                        ),
                        &bd_b,
                        1.0,
                        bd_style.as_ref(),
                    );

                    // 4. Foreground content (ALWAYS painted AFTER chamber fill & shine!).
                    let pct_str = format_chip_pct(dev);
                    let has_badge = dev.state.has_side_badge();
                    let text_w = measure_text_w(&pct_str, fmt_11_b_l);
                    let badge_sz = 9.0_f32;
                    let content_w =
                        ico_sz + 4.0 + text_w + if has_badge { 4.0 + badge_sz } else { 0.0 };
                    let left_inset = if dev.state == WirelessChipState::Critical {
                        3.0
                    } else {
                        0.0
                    };
                    let mut cx_cur = (pl + left_inset + (pw - left_inset - content_w) * 0.5)
                        .max(pl + left_inset + 4.0);
                    let path = wireless_device_svg_path(dev.kind, dev.is_earbuds);
                    design::brand_paths::draw_path_data_stroke_24(
                        &engine.d2d_factory,
                        dc,
                        path,
                        rect(
                            cx_cur,
                            cy - ico_sz * 0.5,
                            cx_cur + ico_sz,
                            cy + ico_sz * 0.5,
                        ),
                        tones.icon,
                        alpha,
                        Some(&engine.round_stroke),
                        1.85,
                    )?;
                    cx_cur += ico_sz + 4.0;
                    let tb = dc.CreateSolidColorBrush(
                        &color_rgba(tones.text.0, tones.text.1, tones.text.2, alpha),
                        None,
                    )?;
                    draw_text(&pct_str, fmt_11_b_l, rect(cx_cur, pt, pr - 2.0, pb), &tb);
                    cx_cur += text_w + 4.0;
                    if has_badge {
                        draw_state_badge(
                            engine,
                            dc,
                            dev.state,
                            (cx_cur + badge_sz * 0.5).min(pr - 5.5),
                            cy,
                            badge_sz,
                            pal,
                            is_dark,
                            alpha,
                        )?;
                    }
                }
            }
        }
        (WirelessBatteryAppearance::Classic | WirelessBatteryAppearance::Unknown, _) => {}
    }

    if overflow > 0
        && let Some(mx) = more_x
    {
        unsafe {
            draw_overflow_pill(
                dc,
                mx * x_scale,
                cy,
                overflow,
                overflow_alert,
                pal,
                is_dark,
                switch_alpha,
                fmt_10_b_c,
                draw_text,
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dock::state::{WirelessChipSnapshot, WirelessChipTransition};

    #[test]
    fn normal_uses_accent_and_only_charging_uses_emerald() {
        for is_dark in [true, false] {
            let pal = design::active_palette(is_dark);
            let normal = state_tones(WirelessChipState::Normal, &pal, is_dark);
            let charging = state_tones(WirelessChipState::Charging, &pal, is_dark);
            assert_eq!(normal.tone, pal.accent);
            assert_ne!(normal.tone, emerald_rgb(is_dark));
            assert_eq!(charging.tone, emerald_rgb(is_dark));
        }
    }

    #[test]
    fn charging_sheen_is_bounded_and_settles_to_zero_idle_frames() {
        let prev = WirelessChipSnapshot {
            appearance: Some(WirelessBatteryAppearance::RingPercent),
            count: 1,
            ratios: [0.68, 0.0, 0.0, 0.0, 0.0, 0.0],
            charging: [false; 6],
        };
        let mut next = prev.clone();
        next.charging[0] = true;

        // Reduced motion -> never spawns an animation.
        assert!(WirelessChipTransition::begin(&prev, &next, false, false).is_none());

        // Plug-in starts bounded charging sheen.
        let mut anim = WirelessChipTransition::begin(&prev, &next, false, true)
            .expect("plug-in starts bounded sheen");
        assert!(anim.paint_state().charge_sheen.is_some());

        // Advancing at 60 Hz settles within 2.5 s and drops sheen back to static None.
        let mut frames = 0;
        while anim.step(1.0 / 60.0) {
            frames += 1;
            assert!(
                frames < 180,
                "charging sheen must settle and never loop forever"
            );
        }
        assert_eq!(anim.paint_state().charge_sheen, None);

        // Steady charging poll does NOT restart sheen.
        assert!(WirelessChipTransition::begin(&next, &next, false, true).is_none());
    }

    #[test]
    fn an_arranged_chip_moves_its_bars_but_not_its_appearance() {
        use opentaskbar_core::settings::{ChipPart, ChipPartLayout, DockSettings};

        let device = |percent, state| BluetoothChipDevice {
            id: String::new(),
            name: "Headset".into(),
            kind: opentaskbar_widgets::telemetry::BluetoothDeviceKind::Headphones,
            is_earbuds: false,
            percent,
            state,
            classic_low: false,
            coarse: false,
        };
        let snapshot = |appearance, parts: Option<&[ChipPart]>, percent, state| {
            let mut settings = DockSettings::default();
            if let Some(parts) = parts {
                let layout = ChipPartLayout::from_parts(parts, &[]).expect("layout");
                settings.set_chip_part_layout("bluetoothbattery", Some(layout));
            }
            let chip = WidgetChipSpec::Bluetooth {
                appearance,
                tier: WirelessBatterySizeTier::Medium,
                devices: vec![
                    device(80, WirelessChipState::Normal),
                    device(percent, state),
                    device(0, WirelessChipState::Disconnected),
                ],
            };
            WirelessChipSnapshot::from_spec(&crate::widgets::personalize::personalize(
                "bluetoothbattery",
                chip,
                &settings,
                false,
            ))
        };
        let bars = [ChipPart::Value, ChipPart::Graph];
        let (ring, classic) = (
            WirelessBatteryAppearance::RingPercent,
            WirelessBatteryAppearance::Classic,
        );
        let normal = WirelessChipState::Normal;
        let arranged = snapshot(ring, Some(&bars), 40, normal).expect("bars");
        // The bars follow the order of the arranged chip, the lowest battery first.
        assert_eq!((arranged.appearance, arranged.count), (None, 3));
        assert_eq!(arranged.ratios[..3], [0.4, 0.8, 0.0]);

        let begin = |prev, next| WirelessChipTransition::begin(prev, next, false, true);
        // Another appearance changes nothing on this chip.
        let other = snapshot(classic, Some(&bars), 40, normal).expect("bars");
        assert!(begin(&arranged, &other).is_none());
        // Neither does arranging the chip, which must not look like a battery change.
        let original = snapshot(ring, None, 40, normal).expect("original");
        assert!(begin(&original, &arranged).is_none());

        let lower = snapshot(ring, Some(&bars), 30, normal).expect("bars");
        let level = begin(&arranged, &lower).expect("level change");
        assert_eq!(level.paint_state().ratios[0], 0.4);
        assert_eq!(level.paint_state().switch_alpha, 1.0);
        assert_eq!(level.paint_state().charge_sheen, None);
        assert!(WirelessChipTransition::begin(&arranged, &lower, false, false).is_none());

        // Without its bars the chip has nothing to move, so it asks for no frames.
        assert_eq!(snapshot(ring, Some(&[ChipPart::Value]), 30, normal), None);
    }
}
