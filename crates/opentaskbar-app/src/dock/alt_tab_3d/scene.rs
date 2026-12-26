use std::cell::RefCell;
use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::design;
use crate::dock::dcomp::{DcompEngine, VisualNode, color_rgba, rrect};
use crate::platform::icon_cache;
use opentaskbar_core::settings::AltTabStyle;
use opentaskbar_shell::tracker::RunningWindow;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED,
    D2D1_COMPOSITE_MODE_SOURCE_OVER, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
    D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectComposition::{
    IDCompositionMatrixTransform3D, IDCompositionSurface, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_READING_DIRECTION_LEFT_TO_RIGHT, DWRITE_READING_DIRECTION_RIGHT_TO_LEFT,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use windows::core::Result;
use windows_numerics::{Matrix3x2, Vector2};

use super::cache::{CachedPreview, PreviewKey, ReadinessSnapshot};
use super::capture::{self, Capture, CapturedSnapshot, PaintOutcome};
use super::layout::{Layout, Pose};

const REFLECTION_SCALE_Y: f32 = 0.56;
/// Covers all 6 CoverFlow side cards in a single concurrent wave (1 buffer per snapshot).
const MAX_CONCURRENT_SNAPSHOTS: usize = 6;
const SNAPSHOT_TIMEOUT: Duration = Duration::from_millis(1500);
/// Short GPU opacity cross-fade when a cold card's first preview arrives after reveal.
const PREVIEW_CROSSFADE_SECS: f32 = 0.11;
/// Slight supersampling keeps OverviewGrid's 1.055x active scale and 3D
/// perspective near-edges crisp without excessive VRAM usage.
const PREVIEW_SUPERSAMPLE: f32 = 1.25;

fn child(
    engine: &DcompEngine,
    parent: &IDCompositionVisual,
    content: Option<&IDCompositionSurface>,
) -> Result<VisualNode> {
    let node = engine.create_node()?;
    node.try_set_content(content)?;
    // SAFETY: both visuals belong to the same device. With no reference visual,
    // `insertAbove = false` places the new child above all of its siblings.
    unsafe {
        parent.AddVisual(&node.visual, false, None)?;
    }
    Ok(node)
}

fn switcher_icon_px(dpi: f32) -> u32 {
    if dpi > 1.25 { 256 } else { 128 }
}

fn place_icon(node: &VisualNode, x: f32, y: f32, side: f32, icon_px: u32) {
    let scale = (side / icon_px.max(1) as f32).max(0.01);
    node.set_transform(
        scale,
        scale,
        (x - side * 0.5).round(),
        (y - side * 0.5).round(),
    );
}

fn icon(
    engine: &DcompEngine,
    window: &RunningWindow,
    palette: &design::Palette,
    px: u32,
) -> Result<IDCompositionSurface> {
    if window.hwnd == 0 {
        return draw_desktop_icon_surface(engine, px, palette);
    }
    let cached = icon_cache::lookup_or_extract_sized(&window.exe_path, px)
        .or_else(|| icon_cache::extract_process_icon_cached(&window.exe_path));
    if let Some(raw) = cached {
        engine.create_scaled_icon_surface(&raw, px, px)
    } else {
        engine.create_fallback_tile_surface(
            &window.title.chars().take(1).collect::<String>(),
            px,
            palette,
        )
    }
}

/// Captures the monitor hosting `hwnd` at 1/4 resolution into a top-down opaque BGRA buffer
/// so Direct2D can run a fast GPU Gaussian blur uniformly on both Windows 10 and Windows 11.
fn capture_monitor_downsampled(hwnd: usize) -> Option<(u32, u32, Vec<u8>)> {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GetDC, GetMonitorInfoW, HALFTONE, MONITOR_DEFAULTTONEAREST,
        MONITORINFO, MonitorFromWindow, ReleaseDC, SRCCOPY, SelectObject, SetBrushOrgEx,
        SetStretchBltMode, StretchBlt,
    };

    // SAFETY: read-only GDI screen snapshot of the target monitor with every resource released.
    unsafe {
        let monitor = MonitorFromWindow(hwnd as HWND, MONITOR_DEFAULTTONEAREST);
        if monitor.is_null() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &raw mut info) == 0 {
            return None;
        }
        let r = info.rcMonitor;
        let mon_w = r.right - r.left;
        let mon_h = r.bottom - r.top;
        if mon_w <= 0 || mon_h <= 0 {
            return None;
        }
        let dst_w = (mon_w / 4).clamp(160, 640);
        let dst_h = (mon_h / 4).clamp(90, 360);

        let screen_dc = GetDC(std::ptr::null_mut());
        if screen_dc.is_null() {
            return None;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: dst_w,
                biHeight: -dst_h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(
            mem_dc,
            &raw const bmi,
            DIB_RGB_COLORS,
            &raw mut bits,
            std::ptr::null_mut(),
            0,
        );
        if dib.is_null() || bits.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return None;
        }
        let old = SelectObject(mem_dc, dib);
        SetStretchBltMode(mem_dc, HALFTONE);
        let _ = SetBrushOrgEx(mem_dc, 0, 0, std::ptr::null_mut());
        let ok = StretchBlt(
            mem_dc, 0, 0, dst_w, dst_h, screen_dc, r.left, r.top, mon_w, mon_h, SRCCOPY,
        ) != 0;

        let out = if ok {
            let len = (dst_w as usize) * (dst_h as usize) * 4;
            let mut buf = std::slice::from_raw_parts(bits as *const u8, len).to_vec();
            // Force opaque alpha so D2D GaussianBlur never treats desktop pixels as transparent.
            for px in buf.as_chunks_mut::<4>().0 {
                px[3] = 0xFF;
            }
            Some((dst_w as u32, dst_h as u32, buf))
        } else {
            None
        };

        SelectObject(mem_dc, old);
        DeleteObject(dib);
        DeleteDC(mem_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        out
    }
}

/// Builds the full-screen frosted-glass + dim backdrop surface using GPU D2D GaussianBlur.
/// Works identically on Windows 10 and Windows 11 with graceful fallback to pure dim scrim.
fn draw_backdrop_surface(
    engine: &DcompEngine,
    hwnd: usize,
    is_dark: bool,
) -> Result<(IDCompositionSurface, u32, u32)> {
    let scrim_color = if is_dark {
        color_rgba(8, 10, 16, 0.52)
    } else {
        color_rgba(16, 20, 28, 0.36)
    };
    if let Some((bw, bh, pixels)) = capture_monitor_downsampled(hwnd) {
        let surf = engine.draw_surface(bw, bh, |dc, w, h| {
            // SAFETY: bitmap, blur effect, and brush live strictly inside this draw callback.
            unsafe {
                let props = D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    ..Default::default()
                };
                if let Ok(bitmap) = dc.CreateBitmap(
                    D2D_SIZE_U {
                        width: bw,
                        height: bh,
                    },
                    Some(pixels.as_ptr().cast()),
                    bw * 4,
                    &raw const props,
                ) {
                    if let Ok(blur) = dc.CreateEffect(&CLSID_D2D1GaussianBlur) {
                        blur.SetInput(0, &bitmap, true);
                        let sigma: f32 = 7.5;
                        let _ = blur.SetValue(
                            D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                            D2D1_PROPERTY_TYPE_UNKNOWN,
                            &sigma.to_ne_bytes(),
                        );
                        // 1 = D2D1_BORDER_MODE_HARD (prevents transparent edge bleed).
                        let border_mode: u32 = 1;
                        let _ = blur.SetValue(
                            D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32,
                            D2D1_PROPERTY_TYPE_UNKNOWN,
                            &border_mode.to_ne_bytes(),
                        );
                        if let Ok(output) = blur.GetOutput() {
                            dc.DrawImage(
                                &output,
                                None,
                                None,
                                D2D1_INTERPOLATION_MODE_LINEAR,
                                D2D1_COMPOSITE_MODE_SOURCE_OVER,
                            );
                        }
                    } else {
                        let dst = D2D_RECT_F {
                            left: 0.0,
                            top: 0.0,
                            right: w,
                            bottom: h,
                        };
                        dc.DrawBitmap(
                            &bitmap,
                            Some(&raw const dst),
                            1.0,
                            D2D1_INTERPOLATION_MODE_LINEAR,
                            None,
                            None,
                        );
                    }
                }
                let scrim = dc.CreateSolidColorBrush(std::ptr::from_ref(&scrim_color), None)?;
                let rect = D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w,
                    bottom: h,
                };
                dc.FillRectangle(&raw const rect, &scrim);
            }
            Ok(())
        })?;
        return Ok((surf, bw, bh));
    }

    let surf = engine.draw_surface(4, 4, |dc, w, h| {
        // SAFETY: brush lives inside this draw callback.
        unsafe {
            let scrim = dc.CreateSolidColorBrush(std::ptr::from_ref(&scrim_color), None)?;
            let rect = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: w,
                bottom: h,
            };
            dc.FillRectangle(&raw const rect, &scrim);
        }
        Ok(())
    })?;
    Ok((surf, 4, 4))
}

fn draw_desktop_icon_surface(
    engine: &DcompEngine,
    px: u32,
    palette: &design::Palette,
) -> Result<IDCompositionSurface> {
    engine.draw_surface(px.max(16), px.max(16), |dc, w, h| {
        // SAFETY: brushes live strictly within this D2D draw callback.
        unsafe {
            let bg = dc.CreateSolidColorBrush(
                std::ptr::from_ref(&color_rgba(
                    palette.elevated.0,
                    palette.elevated.1,
                    palette.elevated.2,
                    0.92,
                )),
                None,
            )?;
            let screen = dc.CreateSolidColorBrush(
                std::ptr::from_ref(&color_rgba(
                    palette.accent.0,
                    palette.accent.1,
                    palette.accent.2,
                    0.92,
                )),
                None,
            )?;
            let rim = dc.CreateSolidColorBrush(
                std::ptr::from_ref(&color_rgba(
                    palette.text_primary.0,
                    palette.text_primary.1,
                    palette.text_primary.2,
                    0.92,
                )),
                None,
            )?;
            let pad_x = w * 0.14;
            let pad_y = h * 0.18;
            let mon_w = w - pad_x * 2.0;
            let mon_h = h * 0.50;
            let outer = rrect(pad_x, pad_y, pad_x + mon_w, pad_y + mon_h, w * 0.08);
            dc.FillRoundedRectangle(&raw const outer, &bg);
            let inner = rrect(
                pad_x + w * 0.05,
                pad_y + h * 0.05,
                pad_x + mon_w - w * 0.05,
                pad_y + mon_h - h * 0.05,
                w * 0.04,
            );
            dc.FillRoundedRectangle(&raw const inner, &screen);
            dc.DrawRoundedRectangle(&raw const outer, &rim, (w * 0.035).max(1.5), None);
            // Monitor stand
            let stand_top = pad_y + mon_h;
            let stand_bot = pad_y + mon_h + h * 0.12;
            dc.DrawLine(
                Vector2 {
                    X: w * 0.5,
                    Y: stand_top,
                },
                Vector2 {
                    X: w * 0.5,
                    Y: stand_bot,
                },
                &rim,
                (w * 0.045).max(2.0),
                None,
            );
            dc.DrawLine(
                Vector2 {
                    X: w * 0.34,
                    Y: stand_bot,
                },
                Vector2 {
                    X: w * 0.66,
                    Y: stand_bot,
                },
                &rim,
                (w * 0.045).max(2.0),
                None,
            );
        }
        Ok(())
    })
}

fn draw_close_button_surface(
    engine: &DcompEngine,
    side: f32,
    palette: &design::Palette,
) -> Result<IDCompositionSurface> {
    let s = side.ceil().max(16.0);
    let half = s * 0.5;
    engine.draw_surface(s as u32, s as u32, |dc, _, _| {
        // SAFETY: brushes live strictly within this D2D draw callback.
        unsafe {
            let bg = dc.CreateSolidColorBrush(
                std::ptr::from_ref(&color_rgba(
                    palette.surface.0,
                    palette.surface.1,
                    palette.surface.2,
                    0.84,
                )),
                None,
            )?;
            let rim = dc.CreateSolidColorBrush(
                std::ptr::from_ref(&color_rgba(
                    palette.text_primary.0,
                    palette.text_primary.1,
                    palette.text_primary.2,
                    0.28,
                )),
                None,
            )?;
            let glyph = dc.CreateSolidColorBrush(
                std::ptr::from_ref(&color_rgba(
                    palette.text_primary.0,
                    palette.text_primary.1,
                    palette.text_primary.2,
                    0.96,
                )),
                None,
            )?;
            let circle = D2D1_ELLIPSE {
                point: Vector2 { X: half, Y: half },
                radiusX: half - 1.0,
                radiusY: half - 1.0,
            };
            dc.FillEllipse(&raw const circle, &bg);
            dc.DrawEllipse(&raw const circle, &rim, 1.0, None);
            let arm = s * 0.22;
            let stroke = (s * 0.075).max(1.5);
            dc.DrawLine(
                Vector2 {
                    X: half - arm,
                    Y: half - arm,
                },
                Vector2 {
                    X: half + arm,
                    Y: half + arm,
                },
                &glyph,
                stroke,
                None,
            );
            dc.DrawLine(
                Vector2 {
                    X: half + arm,
                    Y: half - arm,
                },
                Vector2 {
                    X: half - arm,
                    Y: half + arm,
                },
                &glyph,
                stroke,
                None,
            );
        }
        Ok(())
    })
}

fn app_display_name(window: &RunningWindow) -> String {
    std::path::Path::new(window.exe_path.as_ref())
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map_or_else(|| window.title.to_string(), str::to_owned)
}

/// The mirrored card plate under a reflective card. It fades to fully
/// transparent so the desktop behind the switcher stays untouched.
fn draw_reflection_base(
    engine: &DcompEngine,
    width: f32,
    height: f32,
    radius: f32,
    fill: (u8, u8, u8),
) -> Result<IDCompositionSurface> {
    engine.draw_surface(
        width.ceil().max(2.0) as u32,
        height.ceil().max(2.0) as u32,
        |dc, w, h| {
            let shape = rrect(1.0, 1.0, (w - 1.0).max(2.0), (h - 1.0).max(2.0), radius);
            // SAFETY: the brush is scoped to this draw call.
            unsafe {
                let brush = capture::reflection_fade(dc, h, fill)?;
                dc.FillRoundedRectangle(&raw const shape, &brush);
            }
            Ok(())
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn panel_colored(
    engine: &DcompEngine,
    width: f32,
    height: f32,
    radius: f32,
    fill_rgb: (u8, u8, u8),
    alpha: f32,
    edge_rgb: (u8, u8, u8),
    outline: f32,
) -> Result<IDCompositionSurface> {
    engine.draw_surface(
        width.ceil().max(2.0) as u32,
        height.ceil().max(2.0) as u32,
        |dc, w, h| {
            let shape = rrect(1.0, 1.0, (w - 1.0).max(2.0), (h - 1.0).max(2.0), radius);
            // SAFETY: the surface owns the drawing context through this callback.
            unsafe {
                if alpha > 0.0 {
                    let fill = dc.CreateSolidColorBrush(
                        std::ptr::from_ref(&color_rgba(fill_rgb.0, fill_rgb.1, fill_rgb.2, alpha)),
                        None,
                    )?;
                    dc.FillRoundedRectangle(&raw const shape, &fill);
                }
                if outline > 0.0 {
                    let edge = dc.CreateSolidColorBrush(
                        std::ptr::from_ref(&color_rgba(
                            edge_rgb.0, edge_rgb.1, edge_rgb.2, outline,
                        )),
                        None,
                    )?;
                    dc.DrawRoundedRectangle(
                        &raw const shape,
                        &edge,
                        if outline > 0.85 { 2.0 } else { 1.0 },
                        None,
                    );
                }
            }
            Ok(())
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn draw_text_surface(
    engine: &DcompEngine,
    text_str: &str,
    font_size: f32,
    bold: bool,
    max_width: f32,
    height: f32,
    rgb: (u8, u8, u8),
    alpha: f32,
    centered: bool,
) -> Result<(IDCompositionSurface, f32)> {
    let text: Vec<u16> = text_str.encode_utf16().collect();
    let font = engine.cached_text_format(font_size, bold, 0)?;
    let max_width = max_width.max(16.0);
    let height = height.max(12.0);
    let reading = if opentaskbar_core::i18n::direction().is_rtl() {
        DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
    } else {
        DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
    };
    let mut metrics = DWRITE_TEXT_METRICS::default();
    // SAFETY: text and font outlive the synchronous DirectWrite measurement.
    let layout = unsafe {
        let layout = engine
            .dwrite_factory
            .CreateTextLayout(&text, &font, max_width, height)?;
        let _ = layout.SetReadingDirection(reading);
        let _ = layout.SetTextAlignment(if centered {
            DWRITE_TEXT_ALIGNMENT_CENTER
        } else {
            DWRITE_TEXT_ALIGNMENT_LEADING
        });
        layout.GetMetrics(&raw mut metrics)?;
        layout
    };
    let width = if centered {
        max_width.ceil()
    } else {
        (metrics.width + 6.0).min(max_width).max(16.0).ceil()
    };
    let surface = engine.draw_surface(width as u32, height.ceil() as u32, |dc, w, h| {
        // SAFETY: all drawing uses the engine's active surface and matching font.
        unsafe {
            let ink = dc.CreateSolidColorBrush(
                std::ptr::from_ref(&color_rgba(rgb.0, rgb.1, rgb.2, alpha)),
                None,
            )?;
            // Reuse the measured layout: constraints are re-applied to the
            // actual surface size instead of shaping the same string twice,
            // and the RTL reading direction/alignment are applied here.
            let _ = layout.SetMaxWidth(w);
            let _ = layout.SetMaxHeight(h);
            let _ = layout.SetReadingDirection(reading);
            let _ = layout.SetTextAlignment(if centered {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            });
            dc.DrawTextLayout(
                Vector2 { X: 0.0, Y: 0.0 },
                &layout,
                &ink,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
        Ok(())
    })?;
    Ok((surface, width))
}

fn draw_radial_ring(
    engine: &DcompEngine,
    size: f32,
    r_inner: f32,
    r_outer: f32,
    slices: usize,
    palette: &design::Palette,
) -> Result<IDCompositionSurface> {
    let half = size * 0.5;
    let slices = slices.max(1);
    engine.draw_surface(
        size.ceil().max(4.0) as u32,
        size.ceil().max(4.0) as u32,
        |dc, _, _| {
            // SAFETY: D2D brushes and geometries live strictly within this callback.
            unsafe {
                let r_mid = (r_inner + r_outer) * 0.5;
                let stroke_w = (r_outer - r_inner).max(2.0);
                let ring_brush = dc.CreateSolidColorBrush(
                    std::ptr::from_ref(&color_rgba(
                        palette.elevated.0,
                        palette.elevated.1,
                        palette.elevated.2,
                        0.86,
                    )),
                    None,
                )?;
                let border_brush = dc.CreateSolidColorBrush(
                    std::ptr::from_ref(&color_rgba(
                        palette.text_primary.0,
                        palette.text_primary.1,
                        palette.text_primary.2,
                        0.24,
                    )),
                    None,
                )?;
                let divider_brush = dc.CreateSolidColorBrush(
                    std::ptr::from_ref(&color_rgba(
                        palette.text_primary.0,
                        palette.text_primary.1,
                        palette.text_primary.2,
                        0.14,
                    )),
                    None,
                )?;
                let mid_ellipse = D2D1_ELLIPSE {
                    point: Vector2 { X: half, Y: half },
                    radiusX: r_mid,
                    radiusY: r_mid,
                };
                dc.DrawEllipse(&raw const mid_ellipse, &ring_brush, stroke_w, None);
                let outer_ellipse = D2D1_ELLIPSE {
                    point: Vector2 { X: half, Y: half },
                    radiusX: r_outer,
                    radiusY: r_outer,
                };
                dc.DrawEllipse(&raw const outer_ellipse, &border_brush, 1.25, None);
                let inner_ellipse = D2D1_ELLIPSE {
                    point: Vector2 { X: half, Y: half },
                    radiusX: r_inner,
                    radiusY: r_inner,
                };
                dc.DrawEllipse(&raw const inner_ellipse, &border_brush, 1.25, None);
                if slices > 1 {
                    let step = TAU / slices as f32;
                    for k in 0..slices {
                        let boundary = -FRAC_PI_2 + (k as f32 - 0.5) * step;
                        let (sin_a, cos_a) = boundary.sin_cos();
                        let p0 = Vector2 {
                            X: half + r_inner * cos_a,
                            Y: half + r_inner * sin_a,
                        };
                        let p1 = Vector2 {
                            X: half + r_outer * cos_a,
                            Y: half + r_outer * sin_a,
                        };
                        dc.DrawLine(p0, p1, &divider_brush, 1.0, None);
                    }
                }
            }
            Ok(())
        },
    )
}

fn draw_radial_wedge(
    engine: &DcompEngine,
    size: f32,
    r_inner: f32,
    r_outer: f32,
    slices: usize,
    accent: (u8, u8, u8),
) -> Result<IDCompositionSurface> {
    let half = size * 0.5;
    let slices = slices.max(1);
    engine.draw_surface(
        size.ceil().max(4.0) as u32,
        size.ceil().max(4.0) as u32,
        |dc, _, _| {
            // SAFETY: path geometry and brushes are local to this draw callback.
            unsafe {
                // Subtle, light recessed well + delicate inner shadow and accent rim.
                let recessed =
                    dc.CreateSolidColorBrush(std::ptr::from_ref(&color_rgba(0, 0, 0, 0.16)), None)?;
                let fill = dc.CreateSolidColorBrush(
                    std::ptr::from_ref(&color_rgba(accent.0, accent.1, accent.2, 0.22)),
                    None,
                )?;
                let inner_shadow =
                    dc.CreateSolidColorBrush(std::ptr::from_ref(&color_rgba(0, 0, 0, 0.22)), None)?;
                let rim = dc.CreateSolidColorBrush(
                    std::ptr::from_ref(&color_rgba(accent.0, accent.1, accent.2, 0.82)),
                    None,
                )?;
                if slices == 1 {
                    let r_mid = (r_inner + r_outer) * 0.5;
                    let stroke_w = (r_outer - r_inner).max(2.0);
                    let ellipse = D2D1_ELLIPSE {
                        point: Vector2 { X: half, Y: half },
                        radiusX: r_mid,
                        radiusY: r_mid,
                    };
                    dc.DrawEllipse(&raw const ellipse, &recessed, stroke_w, None);
                    dc.DrawEllipse(&raw const ellipse, &fill, stroke_w, None);
                    let outer = D2D1_ELLIPSE {
                        point: Vector2 { X: half, Y: half },
                        radiusX: r_outer - 1.0,
                        radiusY: r_outer - 1.0,
                    };
                    dc.DrawEllipse(&raw const outer, &rim, 2.0, None);
                    return Ok(());
                }
                let step = TAU / slices as f32;
                let pad_angle = (0.014_f32).min(step * 0.08);
                let start = -FRAC_PI_2 - step * 0.5 + pad_angle;
                let end = -FRAC_PI_2 + step * 0.5 - pad_angle;
                let sweep = (end - start).max(0.02);
                let arc_size = if sweep > PI {
                    D2D1_ARC_SIZE_LARGE
                } else {
                    D2D1_ARC_SIZE_SMALL
                };
                let polar = |r: f32, a: f32| Vector2 {
                    X: half + r * a.cos(),
                    Y: half + r * a.sin(),
                };
                let path = engine.d2d_factory.CreatePathGeometry()?;
                let sink = path.Open()?;
                sink.BeginFigure(polar(r_outer - 1.0, start), D2D1_FIGURE_BEGIN_FILLED);
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: polar(r_outer - 1.0, end),
                    size: D2D_SIZE_F {
                        width: r_outer - 1.0,
                        height: r_outer - 1.0,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: arc_size,
                });
                sink.AddLine(polar(r_inner + 1.0, end));
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: polar(r_inner + 1.0, start),
                    size: D2D_SIZE_F {
                        width: r_inner + 1.0,
                        height: r_inner + 1.0,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                    arcSize: arc_size,
                });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                sink.Close()?;
                dc.FillGeometry(&path, &recessed, None);
                dc.FillGeometry(&path, &fill, None);
                dc.DrawGeometry(&path, &inner_shadow, 1.5, None);
                dc.DrawGeometry(&path, &rim, 1.25, None);
            }
            Ok(())
        },
    )
}

fn draw_radial_hub_bg(
    engine: &DcompEngine,
    r_inner: f32,
    palette: &design::Palette,
) -> Result<IDCompositionSurface> {
    let side = (r_inner * 2.0 + 4.0).ceil().max(8.0);
    let half = side * 0.5;
    engine.draw_surface(side as u32, side as u32, |dc, _, _| {
        // SAFETY: brushes are local to this draw callback.
        unsafe {
            let fill = dc.CreateSolidColorBrush(
                std::ptr::from_ref(&color_rgba(
                    palette.surface.0,
                    palette.surface.1,
                    palette.surface.2,
                    0.94,
                )),
                None,
            )?;
            let rim = dc.CreateSolidColorBrush(
                std::ptr::from_ref(&color_rgba(
                    palette.text_primary.0,
                    palette.text_primary.1,
                    palette.text_primary.2,
                    0.22,
                )),
                None,
            )?;
            let ellipse = D2D1_ELLIPSE {
                point: Vector2 { X: half, Y: half },
                radiusX: (r_inner - 2.0).max(2.0),
                radiusY: (r_inner - 2.0).max(2.0),
            };
            dc.FillEllipse(&raw const ellipse, &fill);
            dc.DrawEllipse(&raw const ellipse, &rim, 1.25, None);
        }
        Ok(())
    })
}

struct ReflectionNode {
    root: VisualNode,
    icon: VisualNode,
    image: VisualNode,
    surface: Option<IDCompositionSurface>,
}

struct Card {
    root: VisualNode,
    transform: IDCompositionMatrixTransform3D,
    icon: VisualNode,
    image: VisualNode,
    surface: Option<IDCompositionSurface>,
    border: VisualNode,
    close_btn: Option<VisualNode>,
    reflection: Option<ReflectionNode>,
    /// True once a preview (warm cached, desktop wallpaper, or live frame) is on `self.image`.
    has_preview: bool,
    /// True once this session has received a live frame or settled on desktop/fallback.
    sampled: bool,
}

/// Dimensions of a supersampled card preview surface in physical pixels.
fn preview_surface_dims(l: Layout) -> (f32, f32) {
    let w = (l.width * PREVIEW_SUPERSAMPLE).round().clamp(2.0, 1920.0);
    let h = (l.height * PREVIEW_SUPERSAMPLE).round().clamp(2.0, 1200.0);
    (w, h)
}

/// A card-sized composition surface for a window preview.
fn preview_surface(engine: &DcompEngine, l: Layout) -> Result<IDCompositionSurface> {
    let (w, h) = preview_surface_dims(l);
    // SAFETY: dimensions are positive physical pixels bounded by the monitor.
    unsafe {
        engine.dcomp_device.CreateSurface(
            w as u32,
            h as u32,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            DXGI_ALPHA_MODE_PREMULTIPLIED,
        )
    }
}

enum PreviewUpdate {
    Pending,
    Painted(Option<CapturedSnapshot>),
}

impl Card {
    fn ensure_surfaces(&mut self, engine: &DcompEngine, l: Layout) -> Result<()> {
        if self.surface.is_none() {
            self.surface = Some(preview_surface(engine, l)?);
        }
        if let Some(refl) = &mut self.reflection
            && refl.surface.is_none()
        {
            refl.surface = Some(preview_surface(engine, l)?);
        }
        Ok(())
    }

    fn show_preview_surface(&mut self, engine: &DcompEngine, crossfade: bool) -> Result<()> {
        let Some(surface) = self.surface.as_ref() else {
            return Ok(());
        };
        let mirror = self.reflection.as_ref().and_then(|r| r.surface.as_ref());
        self.image.try_set_content(Some(surface))?;
        if let Some(refl) = &self.reflection {
            refl.image.try_set_content(mirror)?;
        }
        if !self.has_preview {
            if crossfade {
                engine.animate_node_opacity(&self.image, 0.0, 1.0, PREVIEW_CROSSFADE_SECS);
                engine.animate_node_opacity(&self.icon, 1.0, 0.0, PREVIEW_CROSSFADE_SECS);
                if let Some(refl) = &self.reflection {
                    engine.animate_node_opacity(&refl.image, 0.0, 1.0, PREVIEW_CROSSFADE_SECS);
                    engine.animate_node_opacity(&refl.icon, 1.0, 0.0, PREVIEW_CROSSFADE_SECS);
                }
            } else {
                self.image.set_opacity(1.0);
                self.icon.set_opacity(0.0);
                if let Some(refl) = &self.reflection {
                    refl.image.set_opacity(1.0);
                    refl.icon.set_opacity(0.0);
                }
            }
        }
        self.has_preview = true;
        Ok(())
    }

    fn apply_cached_preview(
        &mut self,
        engine: &DcompEngine,
        l: Layout,
        cached: &CachedPreview,
    ) -> Result<bool> {
        let (sw, sh) = preview_surface_dims(l);
        self.ensure_surfaces(engine, l)?;
        let Some(surface) = self.surface.as_ref() else {
            return Ok(false);
        };
        let mirror = self.reflection.as_ref().and_then(|r| r.surface.as_ref());
        if capture::paint_bgra(
            surface,
            mirror,
            sw,
            sh,
            cached.width,
            cached.height,
            &cached.bgra,
        )? {
            self.show_preview_surface(engine, false)?;
            return Ok(true);
        }
        Ok(false)
    }

    fn preview(
        &mut self,
        engine: &DcompEngine,
        capture: &mut Capture,
        l: Layout,
        crossfade: bool,
        allow_cache: bool,
    ) -> Result<PreviewUpdate> {
        let (sw, sh) = preview_surface_dims(l);
        self.ensure_surfaces(engine, l)?;
        let Some(surface) = self.surface.as_ref() else {
            return Ok(PreviewUpdate::Pending);
        };
        let mirror = self.reflection.as_ref().and_then(|r| r.surface.as_ref());
        let outcome = capture.update(engine, surface, mirror, sw, sh, allow_cache)?;
        match outcome {
            PaintOutcome::NoFrame | PaintOutcome::Blank => Ok(PreviewUpdate::Pending),
            PaintOutcome::Painted(snapshot) => {
                self.show_preview_surface(engine, crossfade)?;
                self.sampled = true;
                Ok(PreviewUpdate::Painted(snapshot))
            }
        }
    }

    fn paint_desktop(
        &mut self,
        engine: &DcompEngine,
        l: Layout,
        crossfade: bool,
        monitor: Option<capture::DesktopBounds>,
    ) -> Result<()> {
        let (sw, sh) = preview_surface_dims(l);
        self.ensure_surfaces(engine, l)?;
        let Some(surface) = self.surface.as_ref() else {
            return Ok(());
        };
        let mirror = self.reflection.as_ref().and_then(|r| r.surface.as_ref());
        if capture::paint_desktop(surface, mirror, sw, sh, monitor)? {
            self.show_preview_surface(engine, crossfade)?;
        }
        self.sampled = true;
        Ok(())
    }

    fn fallback(&mut self) -> Result<()> {
        self.image.try_set_content(None)?;
        self.image.set_opacity(0.0);
        self.icon.set_opacity(1.0);
        if let Some(refl) = &mut self.reflection {
            refl.image.try_set_content(None)?;
            refl.image.set_opacity(0.0);
            refl.icon.set_opacity(1.0);
            refl.surface = None;
        }
        self.surface = None;
        self.has_preview = false;
        self.sampled = true;
        Ok(())
    }
}

struct RadialState {
    page_start: usize,
    slice_count: usize,
    wheel_size: f32,
    ring: VisualNode,
    wedge: VisualNode,
    icons: Vec<VisualNode>,
    hub_icon: VisualNode,
    hub_app: VisualNode,
    hub_title: VisualNode,
}

struct ReflectiveBar {
    track_x: f32,
    track_y: f32,
    track_w: f32,
    thumb_w: f32,
    thumb: VisualNode,
}

pub(super) struct Scene {
    engine: Rc<DcompEngine>,
    backdrop: VisualNode,
    group: VisualNode,
    icon_px: u32,
    base: Option<IDCompositionSurface>,
    outline: Option<IDCompositionSurface>,
    close_btn_surface: Option<IDCompositionSurface>,
    reflection_base: Option<IDCompositionSurface>,
    icons: Vec<IDCompositionSurface>,
    titles: Vec<String>,
    closable: Vec<bool>,
    keys: Vec<PreviewKey>,
    title_pill: VisualNode,
    title: VisualNode,
    title_icon: VisualNode,
    caption_bounds: Option<(i32, i32, i32, i32)>,
    highlight: Option<VisualNode>,
    strip_first: usize,
    strip_icons: Vec<VisualNode>,
    reflective_bar: Option<ReflectiveBar>,
    radial_state: Option<RadialState>,
    cards: HashMap<usize, Card>,
    pub stack: Vec<(usize, Pose)>,
    pub layout: Layout,
    accent: (u8, u8, u8),
    palette: design::Palette,
    stream: Option<Capture>,
    desktop_monitor: Option<capture::DesktopBounds>,
    stream_failed_for: Option<usize>,
    snapshots: Vec<(usize, Capture, Instant)>,
}

impl Drop for Scene {
    fn drop(&mut self) {
        self.stream = None;
        self.snapshots.clear();
        self.engine.detach_target();
    }
}

thread_local! {
    /// DirectComposition permits exactly one target per HWND. The engine (and
    /// therefore the target) is created once for the overlay window and reused
    /// across switcher sessions, so a fast session replacement can never race a
    /// second `CreateTargetForHwnd` against the first target's release.
    static OVERLAY_ENGINE: RefCell<Option<(usize, Rc<DcompEngine>)>> = const { RefCell::new(None) };
}

fn overlay_engine(hwnd: usize) -> Result<Rc<DcompEngine>> {
    OVERLAY_ENGINE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let cached = slot
            .as_ref()
            .filter(|(cached_hwnd, _)| *cached_hwnd == hwnd)
            .map(|(_, engine)| Rc::clone(engine));
        if let Some(engine) = cached {
            engine.rebind_target()?;
            return Ok(engine);
        }
        let engine = Rc::new(DcompEngine::new(hwnd)?);
        *slot = Some((hwnd, Rc::clone(&engine)));
        Ok(engine)
    })
}

/// Releases the cached target for `hwnd` (or for any window when `hwnd` is 0).
/// Called only after the owning scene is gone: the HWND is about to be
/// destroyed, or composition reported an error that must not be reused.
pub(super) fn forget_overlay_engine(hwnd: usize) {
    OVERLAY_ENGINE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if hwnd == 0 || slot.as_ref().is_some_and(|(cached, _)| *cached == hwnd) {
            *slot = None;
        }
    });
}

impl Scene {
    pub fn new(
        hwnd: usize,
        width: f32,
        height: f32,
        windows: &[RunningWindow],
        style: AltTabStyle,
        is_dark: bool,
    ) -> Result<Self> {
        let engine = overlay_engine(hwnd)?;
        let dpi = crate::platform::win32::dpi_scale(hwnd);
        let l = Layout::new(style, width, height, dpi, windows.len());
        let palette = design::active_palette(is_dark);
        let accent = palette.accent;
        let icon_px = switcher_icon_px(dpi);

        let (backdrop_surf, bw, bh) = draw_backdrop_surface(&engine, hwnd, is_dark)?;
        let backdrop = child(&engine, &engine.root, Some(&backdrop_surf))?;
        backdrop.set_transform(
            width / bw.max(1) as f32,
            height / bh.max(1) as f32,
            0.0,
            0.0,
        );

        let group = child(&engine, &engine.root, None)?;

        let card_radius = 14.0 * l.dpi;
        let (base, outline) = if style.uses_live_capture() {
            let base = panel_colored(
                &engine,
                l.width,
                l.height,
                card_radius,
                palette.elevated,
                1.0,
                palette.border_rgb,
                0.25,
            )?;
            let outline_rgb = if style == AltTabStyle::OverviewGrid {
                accent
            } else {
                palette.text_primary
            };
            let outline = panel_colored(
                &engine,
                l.width,
                l.height,
                card_radius,
                (0, 0, 0),
                0.0,
                outline_rgb,
                1.0,
            )?;
            (Some(base), Some(outline))
        } else {
            (None, None)
        };
        let close_btn_surface = if style.uses_live_capture() {
            let (_, _, side, _) = l.close_button_rect();
            Some(draw_close_button_surface(&engine, side, &palette)?)
        } else {
            None
        };
        let reflection_base = if style == AltTabStyle::ReflectiveDeck {
            Some(draw_reflection_base(
                &engine,
                l.width,
                l.height,
                card_radius,
                palette.elevated,
            )?)
        } else {
            None
        };

        let mut icons = Vec::with_capacity(windows.len());
        let mut titles = Vec::with_capacity(windows.len());
        let mut closable = Vec::with_capacity(windows.len());
        let mut keys = Vec::with_capacity(windows.len());
        for window in windows {
            icons.push(icon(&engine, window, &palette, icon_px)?);
            titles.push(window.title.to_string());
            closable.push(window.hwnd != 0);
            keys.push(PreviewKey::new(window.hwnd, window.pid));
        }

        let mut highlight: Option<VisualNode> = None;
        let mut strip_icons = Vec::new();
        let mut reflective_bar = None;
        let mut radial_state = None;

        if l.shows_bottom_strip() && !windows.is_empty() {
            let pad = 6.0 * l.dpi;
            let total = l.slot * windows.len() as f32;
            let glass = panel_colored(
                &engine,
                total + pad * 2.0,
                l.slot + pad * 2.0,
                l.slot * 0.5 + pad,
                palette.elevated,
                0.82,
                palette.text_primary,
                0.25,
            )?;
            child(&engine, &engine.root, Some(&glass))?.set_transform(
                1.0,
                1.0,
                l.strip_left - pad,
                l.strip_y - l.slot * 0.5 - pad,
            );
            let active = engine.draw_surface(
                l.slot.ceil().max(2.0) as u32,
                l.slot.ceil().max(2.0) as u32,
                |dc, w, h| {
                    // SAFETY: brush and rounded rect live inside this callback.
                    unsafe {
                        let brush = dc.CreateSolidColorBrush(
                            std::ptr::from_ref(&color_rgba(accent.0, accent.1, accent.2, 0.68)),
                            None,
                        )?;
                        dc.FillRoundedRectangle(
                            std::ptr::from_ref(&rrect(0.0, 0.0, w, h, w * 0.33)),
                            &brush,
                        );
                    }
                    Ok(())
                },
            )?;
            highlight = Some(child(&engine, &engine.root, Some(&active))?);
            for (i, surface) in icons.iter().enumerate() {
                let vis_i = l.strip_column(i);
                let node = child(&engine, &engine.root, Some(surface))?;
                place_icon(
                    &node,
                    l.strip_left + (vis_i as f32 + 0.5) * l.slot,
                    l.strip_y,
                    l.slot * 0.68,
                    icon_px,
                );
            }
        } else if style == AltTabStyle::ReflectiveDeck && !windows.is_empty() {
            let track_w = (l.screen_w * 0.36)
                .clamp(220.0 * l.dpi, 480.0 * l.dpi)
                .round();
            let track_h = (6.0 * l.dpi).round().max(4.0);
            let track_x = ((l.screen_w - track_w) * 0.5).round();
            let track_y = (l.screen_h - 46.0 * l.dpi).round();
            let track_surf = panel_colored(
                &engine,
                track_w,
                track_h,
                track_h * 0.5,
                palette.elevated,
                0.86,
                palette.text_primary,
                0.28,
            )?;
            child(&engine, &engine.root, Some(&track_surf))?
                .set_transform(1.0, 1.0, track_x, track_y);
            let thumb_w = (track_w / windows.len().max(1) as f32)
                .clamp(28.0 * l.dpi, track_w)
                .round();
            let thumb_surf = panel_colored(
                &engine,
                thumb_w,
                track_h,
                track_h * 0.5,
                accent,
                0.95,
                palette.text_primary,
                0.4,
            )?;
            let thumb = child(&engine, &engine.root, Some(&thumb_surf))?;
            reflective_bar = Some(ReflectiveBar {
                track_x,
                track_y,
                track_w,
                thumb_w,
                thumb,
            });
        } else if style == AltTabStyle::IconStrip && !windows.is_empty() {
            let (pill_x, pill_y, pill_w, pill_h, slot, start_x, center_y) =
                l.icon_strip_metrics(windows.len());
            let glass = panel_colored(
                &engine,
                pill_w,
                pill_h,
                pill_h * 0.5,
                palette.elevated,
                0.86,
                palette.text_primary,
                0.28,
            )?;
            child(&engine, &engine.root, Some(&glass))?.set_transform(1.0, 1.0, pill_x, pill_y);
            let active_surf =
                panel_colored(&engine, slot, slot, slot * 0.30, accent, 0.56, accent, 0.92)?;
            highlight = Some(child(&engine, &engine.root, Some(&active_surf))?);
            for i in l.icon_strip_window(icons.len(), 0, 0) {
                let surface = &icons[i];
                let node = child(&engine, &engine.root, Some(surface))?;
                place_icon(
                    &node,
                    start_x + (i as f32 + 0.5) * slot,
                    center_y,
                    slot * 0.66,
                    icon_px,
                );
                strip_icons.push(node);
            }
        } else if style == AltTabStyle::RadialWheel && !windows.is_empty() {
            let (cx, cy, r_inner, r_outer, slices) = l.radial_metrics(windows.len(), 0);
            let wheel_size = (r_outer * 2.0 + 16.0 * l.dpi).ceil();
            let ring_surf =
                draw_radial_ring(&engine, wheel_size, r_inner, r_outer, slices, &palette)?;
            let ring = child(&engine, &engine.root, Some(&ring_surf))?;
            ring.set_transform(
                1.0,
                1.0,
                (cx - wheel_size * 0.5).round(),
                (cy - wheel_size * 0.5).round(),
            );
            let wedge_surf =
                draw_radial_wedge(&engine, wheel_size, r_inner, r_outer, slices, accent)?;
            let wedge = child(&engine, &engine.root, Some(&wedge_surf))?;
            let hub_bg_surf = draw_radial_hub_bg(&engine, r_inner, &palette)?;
            let hub_side = (r_inner * 2.0 + 4.0).ceil();
            child(&engine, &engine.root, Some(&hub_bg_surf))?.set_transform(
                1.0,
                1.0,
                (cx - hub_side * 0.5).round(),
                (cy - hub_side * 0.5).round(),
            );
            let mut radial_icons = Vec::with_capacity(slices);
            for _ in 0..slices {
                radial_icons.push(child(&engine, &engine.root, None)?);
            }
            let hub_icon = child(&engine, &engine.root, None)?;
            let hub_app = child(&engine, &engine.root, None)?;
            let hub_title = child(&engine, &engine.root, None)?;
            radial_state = Some(RadialState {
                page_start: usize::MAX,
                slice_count: slices,
                wheel_size,
                ring,
                wedge,
                icons: radial_icons,
                hub_icon,
                hub_app,
                hub_title,
            });
        }

        // Created last so the caption stays above every style's panel.
        let title_pill = child(&engine, &engine.root, None)?;
        let title = child(&engine, &engine.root, None)?;
        let title_icon = child(&engine, &engine.root, None)?;

        let desktop_monitor = style
            .uses_live_capture()
            .then(|| capture::DesktopBounds::from_overlay(hwnd))
            .flatten();
        if super::trace::enabled() {
            super::trace::event(
                super::trace::correlation(),
                "desktop-bounds",
                &[("monitor", format!("{desktop_monitor:?}"))],
            );
        }
        Ok(Self {
            engine,
            backdrop,
            group,
            icon_px,
            base,
            outline,
            close_btn_surface,
            reflection_base,
            icons,
            titles,
            closable,
            keys,
            title_pill,
            title,
            title_icon,
            caption_bounds: None,
            highlight,
            strip_first: 0,
            strip_icons,
            reflective_bar,
            radial_state,
            cards: HashMap::new(),
            stack: Vec::new(),
            layout: l,
            accent,
            palette,
            stream: None,
            desktop_monitor,
            stream_failed_for: None,
            snapshots: Vec::new(),
        })
    }

    pub fn set_root_opacity(&self, opacity: f32) -> Result<()> {
        let clamped = opacity.clamp(0.0, 1.0);
        // SAFETY: backdrop, group, and root visuals belong to this engine.
        unsafe {
            self.backdrop.set_opacity(clamped);
            self.group.set_opacity(clamped);
            self.title_pill.set_opacity(clamped);
            self.title.set_opacity(clamped);
            self.title_icon.set_opacity(clamped);
            if let Some(h) = &self.highlight {
                h.set_opacity(clamped);
            }
            if let Some(bar) = &self.reflective_bar {
                bar.thumb.set_opacity(clamped);
            }
            if let Some(st) = &self.radial_state {
                st.ring.set_opacity(clamped);
                st.wedge.set_opacity(clamped);
                st.hub_icon.set_opacity(clamped);
                st.hub_app.set_opacity(clamped);
                st.hub_title.set_opacity(clamped);
                for node in &st.icons {
                    node.set_opacity(clamped);
                }
            }
            self.engine.dcomp_device.Commit()
        }
    }

    pub fn hit_close(&self, selected: usize, x: f32, y: f32) -> Option<usize> {
        let l = self.layout;
        if !l.style.uses_live_capture() {
            return None;
        }
        self.stack
            .iter()
            .rev()
            .find(|&&(idx, pose)| {
                self.closable.get(idx).copied().unwrap_or(false)
                    && (l.style == AltTabStyle::OverviewGrid || idx == selected)
                    && pose.contains_close_button(l, x, y)
            })
            .map(|p| p.0)
    }

    pub fn caption_bounds(&self) -> Option<(i32, i32, i32, i32)> {
        self.caption_bounds
    }

    pub fn hit(&self, count: usize, selected: usize, x: f32, y: f32) -> Option<usize> {
        let l = self.layout;
        match l.style {
            AltTabStyle::IconStrip => l.icon_strip_at(count, self.strip_first, x, y),
            AltTabStyle::RadialWheel => l.radial_slice_at(count, selected, x, y),
            _ => l.icon_at(x, y).or_else(|| {
                self.stack
                    .iter()
                    .rev()
                    .find(|(_, pose)| pose.contains(l, x, y))
                    .map(|p| p.0)
            }),
        }
    }

    pub fn focus(&mut self, i: usize, window: &RunningWindow) -> Result<()> {
        // Promote an in-progress snapshot for the newly focused card instead of
        // cancelling it, and keep other side-card snapshots running across Tab presses.
        self.stream_failed_for = None;
        self.stream = self
            .snapshots
            .iter()
            .position(|(idx, _, _)| *idx == i)
            .map(|pos| self.snapshots.swap_remove(pos).1);
        if self.stream.is_none()
            && let Some(card) = self.cards.get_mut(&i)
            && card.surface.is_none()
        {
            card.sampled = false;
        }
        let l = self.layout;

        if l.style == AltTabStyle::RadialWheel {
            self.update_radial_hub(i, window)?;
            return Ok(());
        }
        let (caption_y, max_w, show_icon) = match l.style {
            AltTabStyle::ReflectiveDeck => (
                (l.screen_h - 82.0 * l.dpi).round(),
                (l.screen_w * 0.55).max(320.0),
                true,
            ),
            AltTabStyle::IconStrip => {
                let (_, pill_y, _, pill_h, _, _, _) = l.icon_strip_metrics(self.icons.len());
                (
                    (pill_y + pill_h + 28.0 * l.dpi).round(),
                    (l.screen_w * 0.60).max(300.0),
                    false,
                )
            }
            AltTabStyle::OverviewGrid => {
                let (_, visible_len) = l.grid_window(self.icons.len(), i);
                let (_, gy, _, gh) = l.grid_container_rect(visible_len);
                (
                    (gy + gh + 26.0 * l.dpi)
                        .min(l.screen_h - 32.0 * l.dpi)
                        .round(),
                    (l.screen_w * 0.60).max(320.0),
                    true,
                )
            }
            _ => {
                let base_y = l.center.1 + l.height * 0.5 + 32.0 * l.dpi;
                let clamped_y = base_y.min(l.strip_y - l.slot * 0.5 - 28.0 * l.dpi);
                (clamped_y.round(), l.width.max(360.0 * l.dpi), true)
            }
        };

        let height = 34.0 * l.dpi;
        let total = self.icons.len().max(1);
        let caption_text = format!("{}  ·  {} / {}", window.title, i + 1, total);
        let (caption, width) = draw_text_surface(
            &self.engine,
            &caption_text,
            design::fonts::scaled_size(17.5) * l.dpi,
            true,
            max_w,
            height,
            self.palette.text_primary,
            1.0,
            false,
        )?;
        self.title.try_set_content(Some(&caption))?;
        let icon_offset = if show_icon { 18.0 * l.dpi } else { 0.0 };
        let left = l.center.0 - width * 0.5 + icon_offset;
        self.title
            .set_transform(1.0, 1.0, left.round(), (caption_y - height * 0.5).round());
        // The live desktop behind the switcher can be any colour, so the white
        // caption always gets its own backing.
        let (pill_left, pill_w) = if show_icon {
            (left - 46.0 * l.dpi, width + 54.0 * l.dpi)
        } else {
            (left - 16.0 * l.dpi, width + 32.0 * l.dpi)
        };
        let pill = panel_colored(
            &self.engine,
            pill_w,
            height,
            height * 0.5,
            self.palette.elevated,
            0.86,
            self.palette.text_primary,
            0.24,
        )?;
        self.caption_bounds = Some((
            pill_left.round() as i32,
            (caption_y - height * 0.5).round() as i32,
            pill_w.ceil() as i32,
            height.ceil() as i32,
        ));
        self.title_pill.try_set_content(Some(&pill))?;
        self.title_pill.set_transform(
            1.0,
            1.0,
            pill_left.round(),
            (caption_y - height * 0.5).round(),
        );
        if show_icon {
            self.title_icon.try_set_content(Some(&self.icons[i]))?;
            place_icon(
                &self.title_icon,
                left - 22.0 * l.dpi,
                caption_y,
                24.0 * l.dpi,
                self.icon_px,
            );
        } else {
            self.title_icon.hide();
        }
        if l.shows_bottom_strip()
            && let Some(highlight) = &self.highlight
        {
            let vis_i = l.strip_column(i);
            highlight.set_transform(
                1.0,
                1.0,
                l.strip_left + vis_i as f32 * l.slot,
                l.strip_y - l.slot * 0.5,
            );
        }
        Ok(())
    }

    fn update_radial_hub(&mut self, i: usize, window: &RunningWindow) -> Result<()> {
        let Some(radial) = &self.radial_state else {
            return Ok(());
        };
        let l = self.layout;
        let (cx, cy, r_inner, _, _) = l.radial_metrics(self.icons.len(), i);
        let max_text_w = (r_inner * 1.56).max(64.0);
        let icon_side = (r_inner * 0.44).clamp(24.0 * l.dpi, 56.0 * l.dpi);

        radial.hub_icon.try_set_content(Some(&self.icons[i]))?;
        place_icon(
            &radial.hub_icon,
            cx,
            cy - r_inner * 0.34,
            icon_side,
            self.icon_px,
        );

        let app_name = app_display_name(window);
        let app_h = (22.0 * l.dpi).round();
        let (app_surf, _) = draw_text_surface(
            &self.engine,
            &app_name,
            design::fonts::scaled_size(13.5) * l.dpi,
            true,
            max_text_w,
            app_h,
            self.palette.text_primary,
            0.96,
            true,
        )?;
        radial.hub_app.try_set_content(Some(&app_surf))?;
        radial.hub_app.set_transform(
            1.0,
            1.0,
            (cx - max_text_w * 0.5).round(),
            (cy + r_inner * 0.04).round(),
        );

        let title_h = (22.0 * l.dpi).round();
        self.caption_bounds = Some((
            (cx - max_text_w * 0.5).round() as i32,
            (cy + r_inner * 0.28).round() as i32,
            max_text_w.ceil() as i32,
            title_h.ceil() as i32,
        ));
        let hub_subtitle = format!(
            "{}  ·  {} / {}",
            window.title,
            i + 1,
            self.icons.len().max(1)
        );
        let (title_surf, _) = draw_text_surface(
            &self.engine,
            &hub_subtitle,
            design::fonts::scaled_size(11.5) * l.dpi,
            false,
            max_text_w,
            title_h,
            self.palette.text_secondary,
            0.88,
            true,
        )?;
        radial.hub_title.try_set_content(Some(&title_surf))?;
        radial.hub_title.set_transform(
            1.0,
            1.0,
            (cx - max_text_w * 0.5).round(),
            (cy + r_inner * 0.28).round(),
        );
        self.title.hide();
        self.title_icon.hide();
        Ok(())
    }

    fn card(&self, i: usize) -> Result<Card> {
        let engine = &self.engine;
        let l = self.layout;
        let root = engine.create_node()?;
        root.try_set_content(self.base.as_ref())?;
        // SAFETY: transform and visual share the same composition device.
        let transform = unsafe {
            let matrix = engine.dcomp_device.CreateMatrixTransform3D()?;
            root.visual.SetEffect(&matrix)?;
            matrix
        };
        let icon = child(engine, &root.visual, Some(&self.icons[i]))?;
        place_icon(
            &icon,
            l.width * 0.5,
            l.height * 0.5,
            (l.height * 0.34).min(112.0 * l.dpi),
            self.icon_px,
        );
        let image = child(engine, &root.visual, None)?;
        image.set_opacity(0.0);
        let (sw, sh) = preview_surface_dims(l);
        image.set_transform(l.width / sw, l.height / sh, 0.0, 0.0);
        // DirectComposition applies `SetClip` in the visual's pre-transform (surface)
        // coordinate space, so scale the clip rect and corner radii to match `(sw, sh)`.
        let clip = engine.create_rect_clip()?;
        let scale_x = sw / l.width.max(1.0);
        let scale_y = sh / l.height.max(1.0);
        let radius = 14.0 * l.dpi;
        DcompEngine::update_rounded_clip_rect(
            &clip,
            scale_x,
            scale_y,
            (sw - scale_x).max(2.0),
            (sh - scale_y).max(2.0),
            radius * scale_x,
            radius * scale_y,
        );
        image.set_clip(&clip);
        // In OverviewGrid, show a subtle bottom caption bar (icon + title) on every
        // card so users can scan open windows at a glance.
        if l.style == AltTabStyle::OverviewGrid {
            let bar_h = (28.0 * l.dpi).round().min(l.height * 0.32);
            let bar_y = (l.height - bar_h).round();
            let bar_bg = panel_colored(
                engine,
                l.width - 2.0,
                bar_h,
                radius * 0.5,
                self.palette.surface,
                0.82,
                self.palette.text_primary,
                0.0,
            )?;
            let bar_node = child(engine, &root.visual, Some(&bar_bg))?;
            bar_node.set_transform(1.0, 1.0, 1.0, bar_y);
            let mini_icon_side = (16.0 * l.dpi).round().clamp(12.0, bar_h - 6.0);
            let mini_icon = child(engine, &root.visual, Some(&self.icons[i]))?;
            place_icon(
                &mini_icon,
                10.0 * l.dpi + mini_icon_side * 0.5,
                bar_y + bar_h * 0.5,
                mini_icon_side,
                self.icon_px,
            );
            let text_left = 16.0 * l.dpi + mini_icon_side;
            let text_w = (l.width - text_left - 10.0 * l.dpi).max(24.0);
            let (label_surf, _) = draw_text_surface(
                engine,
                &self.titles[i],
                design::fonts::scaled_size(11.5) * l.dpi,
                false,
                text_w,
                bar_h - 4.0 * l.dpi,
                self.palette.text_primary,
                0.95,
                false,
            )?;
            let label_node = child(engine, &root.visual, Some(&label_surf))?;
            label_node.set_transform(1.0, 1.0, text_left.round(), (bar_y + 4.0 * l.dpi).round());
        }
        let border = child(engine, &root.visual, self.outline.as_ref())?;
        let close_btn = if self.closable.get(i).copied().unwrap_or(false)
            && let Some(surf) = &self.close_btn_surface
        {
            let node = child(engine, &root.visual, Some(surf))?;
            let (bx, by, _, _) = l.close_button_rect();
            node.set_transform(1.0, 1.0, bx, by);
            Some(node)
        } else {
            None
        };

        // Real vertically flipped reflection child visual created ONLY for ReflectiveDeck.
        let reflection = if l.style == AltTabStyle::ReflectiveDeck {
            let refl_root = child(engine, &root.visual, self.reflection_base.as_ref())?;
            let flip = Matrix3x2 {
                M11: 1.0,
                M12: 0.0,
                M21: 0.0,
                M22: -REFLECTION_SCALE_Y,
                M31: 0.0,
                M32: l.height * (1.0 + REFLECTION_SCALE_Y) + 5.0 * l.dpi,
            };
            // SAFETY: reflection visual transform belongs to this DComp device.
            unsafe {
                refl_root.transform.SetMatrix(&raw const flip)?;
            }
            let refl_icon = child(engine, &refl_root.visual, Some(&self.icons[i]))?;
            place_icon(
                &refl_icon,
                l.width * 0.5,
                l.height * 0.5,
                (l.height * 0.34).min(112.0 * l.dpi),
                self.icon_px,
            );
            let refl_image = child(engine, &refl_root.visual, None)?;
            refl_image.set_opacity(0.0);
            refl_image.set_transform(l.width / sw, l.height / sh, 0.0, 0.0);
            refl_image.set_clip(&clip);
            Some(ReflectionNode {
                root: refl_root,
                icon: refl_icon,
                image: refl_image,
                surface: None,
            })
        } else {
            None
        };

        let mut card = Card {
            root,
            transform,
            icon,
            image,
            surface: None,
            border,
            close_btn,
            reflection,
            has_preview: false,
            sampled: false,
        };
        if let Some(&key) = self.keys.get(i)
            && key.hwnd != 0
        {
            if capture::available_key(key) {
                let current_size = capture::window_source_size(key.hwnd as _);
                if let Some(cached) = super::lookup_cached_preview(key, current_size) {
                    drop(card.apply_cached_preview(engine, l, &cached));
                }
            } else {
                super::evict_cached_preview(key);
            }
        }
        Ok(card)
    }

    pub fn arrange(&mut self, selected: usize, offset: f32) -> Result<()> {
        let count = self.icons.len();
        if count == 0 {
            return self.commit();
        }
        let selected = selected.min(count - 1);
        match self.layout.style {
            AltTabStyle::IconStrip => {
                self.arrange_icon_strip(count, selected, offset)?;
                return self.commit();
            }
            AltTabStyle::RadialWheel => {
                self.arrange_radial_wheel(count, selected, offset)?;
                return self.commit();
            }
            _ => {}
        }

        let stack = self.layout.cards(count, selected, offset);
        let reorder = stack.iter().map(|p| p.0).ne(self.stack.iter().map(|p| p.0));
        if reorder {
            self.group.remove_all_children();
            self.cards.retain(|i, _| stack.iter().any(|p| p.0 == *i));
        }
        for &(index, pose) in &stack {
            if !self.cards.contains_key(&index) {
                let card = self.card(index)?;
                self.cards.insert(index, card);
            }
            let card = &self.cards[&index];
            let matrix = pose.matrix(self.layout);
            // SAFETY: each card belongs to this visual tree, ordered back to front.
            unsafe {
                if reorder {
                    self.group
                        .visual
                        .AddVisual(&card.root.visual, false, None)?;
                }
                card.transform.SetMatrix(&raw const matrix)?;
            }
            card.root.set_opacity(pose.alpha);
            card.border
                .set_opacity(if index == selected { 1.0 } else { 0.0 });
            if let Some(btn) = &card.close_btn {
                let btn_alpha = if index == selected {
                    1.0
                } else if self.layout.style == AltTabStyle::OverviewGrid {
                    0.78
                } else {
                    0.0
                };
                btn.set_opacity(btn_alpha);
            }
            if let Some(refl) = &card.reflection {
                refl.root.set_opacity(pose.reflection_alpha);
            }
        }

        if let Some(bar) = &self.reflective_bar {
            let max_travel = (bar.track_w - bar.thumb_w).max(0.0);
            let frac = if count <= 1 {
                0.0
            } else {
                let visual_idx = (selected as f32 - offset).clamp(0.0, (count - 1) as f32);
                visual_idx / (count - 1) as f32
            };
            bar.thumb.set_transform(
                1.0,
                1.0,
                (bar.track_x + max_travel * frac).round(),
                bar.track_y,
            );
        }

        self.stack = stack;
        self.commit()
    }

    fn arrange_icon_strip(&mut self, count: usize, selected: usize, offset: f32) -> Result<()> {
        let Some(highlight) = &self.highlight else {
            return Ok(());
        };
        let l = self.layout;
        let visible = l.icon_strip_window(count, self.strip_first, selected);
        if visible.start != self.strip_first {
            for (node, surface) in self.strip_icons.iter().zip(&self.icons[visible.clone()]) {
                node.try_set_content(Some(surface))?;
            }
            self.strip_first = visible.start;
        }
        let (_, _, _, _, slot, start_x, center_y) = l.icon_strip_metrics(count);
        let local = selected - visible.start;
        let visual_idx = (local as f32 - offset).clamp(0.0, visible.len().saturating_sub(1) as f32);
        highlight.set_transform(
            1.0,
            1.0,
            (start_x + visual_idx * slot).round(),
            (center_y - slot * 0.5).round(),
        );
        Ok(())
    }

    fn arrange_radial_wheel(&mut self, count: usize, selected: usize, offset: f32) -> Result<()> {
        let l = self.layout;
        let (start, len) = l.radial_window(count, selected);
        let (cx, cy, r_inner, r_outer, slices) = l.radial_metrics(count, selected);

        let needs_rebind = self
            .radial_state
            .as_ref()
            .is_some_and(|st| st.page_start != start || st.slice_count != slices);

        if needs_rebind {
            let wheel_size = self
                .radial_state
                .as_ref()
                .map_or((r_outer * 2.0 + 16.0 * l.dpi).ceil(), |st| st.wheel_size);
            let ring_surf = draw_radial_ring(
                &self.engine,
                wheel_size,
                r_inner,
                r_outer,
                slices,
                &self.palette,
            )?;
            let wedge_surf = draw_radial_wedge(
                &self.engine,
                wheel_size,
                r_inner,
                r_outer,
                slices,
                self.accent,
            )?;
            if let Some(st) = &mut self.radial_state {
                st.page_start = start;
                st.slice_count = slices;
                st.ring.try_set_content(Some(&ring_surf))?;
                st.wedge.try_set_content(Some(&wedge_surf))?;
                let icon_side = ((r_outer - r_inner) * 0.46)
                    .min(TAU * ((r_inner + r_outer) * 0.5) / slices as f32 * 0.58)
                    .clamp(22.0 * l.dpi, 48.0 * l.dpi);
                for (local, node) in st.icons.iter().enumerate() {
                    if local < len {
                        node.try_set_content(Some(&self.icons[start + local]))?;
                        let (ix, iy) = l.radial_slice_center(count, selected, local);
                        place_icon(node, ix, iy, icon_side, self.icon_px);
                    } else {
                        node.hide();
                    }
                }
            }
        }

        if let Some(st) = &self.radial_state {
            let local = selected.saturating_sub(start).min(slices.saturating_sub(1));
            let visual_slot = local as f32 - offset;
            let angle_deg = visual_slot * (360.0 / slices.max(1) as f32);
            let half = st.wheel_size * 0.5;
            let tx = (cx - half).round();
            let icon_side = ((r_outer - r_inner) * 0.46)
                .min(TAU * ((r_inner + r_outer) * 0.5) / slices as f32 * 0.58)
                .clamp(22.0 * l.dpi, 48.0 * l.dpi);
            for (idx, node) in st.icons.iter().enumerate() {
                if idx < len {
                    let (ix, iy) = l.radial_slice_center(count, selected, idx);
                    let is_active = idx == local;
                    // Gently recess the active slice icon (0.95x) at full opacity while
                    // keeping inactive icons softly dimmed (0.78) for a light, tactile feel.
                    let side = if is_active {
                        icon_side * 0.95
                    } else {
                        icon_side
                    };
                    place_icon(node, ix, iy, side, self.icon_px);
                    node.set_opacity(if is_active { 1.0 } else { 0.78 });
                }
            }
            let ty = (cy - half).round();
            st.wedge
                .set_rotated_transform(1.0, 1.0, tx, ty, angle_deg, (tx + half, ty + half));
        }
        Ok(())
    }

    pub fn readiness(&self, selected: usize) -> ReadinessSnapshot {
        if !self.layout.style.uses_live_capture() {
            return ReadinessSnapshot {
                selected_ready: true,
                visible_expected: 0,
                visible_ready: 0,
            };
        }
        let is_card_ready = |idx: usize| {
            self.cards
                .get(&idx)
                .is_none_or(|card| card.has_preview || card.sampled)
        };
        let selected_ready = is_card_ready(selected);
        let mut visible_expected = 0usize;
        let mut visible_ready = 0usize;
        if self.cards.contains_key(&selected) {
            visible_expected += 1;
            if selected_ready {
                visible_ready += 1;
            }
        }
        let mut side_checked = 0usize;
        for &(idx, _) in self.stack.iter().rev() {
            if idx == selected {
                continue;
            }
            if side_checked >= MAX_CONCURRENT_SNAPSHOTS {
                break;
            }
            side_checked += 1;
            visible_expected += 1;
            if is_card_ready(idx) {
                visible_ready += 1;
            }
        }
        ReadinessSnapshot {
            selected_ready,
            visible_expected,
            visible_ready,
        }
    }

    pub fn has_pending_previews(&self) -> bool {
        self.layout.style.uses_live_capture()
            && self
                .stack
                .iter()
                .any(|&(idx, _)| self.cards.get(&idx).is_some_and(|card| !card.sampled))
    }

    pub fn refresh(
        &mut self,
        windows: &[RunningWindow],
        selected: usize,
        animating: bool,
        crossfade: bool,
        allow_cache: bool,
    ) -> Result<()> {
        if !self.layout.style.uses_live_capture() {
            return Ok(());
        }
        let Some(card) = self.cards.get_mut(&selected) else {
            return Ok(());
        };
        let window = &windows[selected];
        let selected_key = PreviewKey::new(window.hwnd, window.pid);
        if window.hwnd == 0 {
            if let Some(stream) = &mut self.stream {
                if card
                    .preview(&self.engine, stream, self.layout, crossfade, false)
                    .is_err()
                {
                    self.stream = None;
                    drop(card.paint_desktop(
                        &self.engine,
                        self.layout,
                        crossfade,
                        self.desktop_monitor,
                    ));
                }
            } else if !animating && !card.sampled {
                if let Some(monitor) = self.desktop_monitor
                    && let Some(wp_hwnd) = capture::find_live_wallpaper_hwnd()
                    && let Ok(stream) = Capture::start_desktop(wp_hwnd, monitor)
                {
                    self.stream = Some(stream);
                } else if !card.sampled {
                    card.paint_desktop(&self.engine, self.layout, crossfade, self.desktop_monitor)?;
                }
            }
        } else if !capture::available(window) {
            self.stream = None;
            super::evict_cached_preview(selected_key);
            card.fallback()?;
        } else if let Some(stream) = &mut self.stream {
            match card.preview(&self.engine, stream, self.layout, crossfade, allow_cache) {
                Ok(PreviewUpdate::Painted(Some(snapshot))) => {
                    super::store_cached_preview(selected_key, snapshot);
                }
                Ok(_) => {}
                Err(_) => {
                    self.stream = None;
                    super::evict_cached_preview(selected_key);
                    card.fallback()?;
                }
            }
        } else if !animating && self.stream_failed_for != Some(selected) {
            self.stream = Capture::start(window).ok();
            if self.stream.is_none() {
                self.stream_failed_for = Some(selected);
                card.sampled = true;
            }
        }

        // Pump all in-progress side-card snapshots (bounded to MAX_CONCURRENT_SNAPSHOTS).
        let mut remaining = Vec::with_capacity(self.snapshots.len());
        for (i, mut stream, started) in self.snapshots.drain(..) {
            let Some(card) = self.cards.get_mut(&i) else {
                continue;
            };
            let is_desktop = windows[i].hwnd == 0;
            let key = PreviewKey::new(windows[i].hwnd, windows[i].pid);
            let available = is_desktop || capture::available(&windows[i]);
            if !available {
                super::evict_cached_preview(key);
                card.fallback()?;
            } else if started.elapsed() > SNAPSHOT_TIMEOUT {
                if is_desktop {
                    drop(card.paint_desktop(
                        &self.engine,
                        self.layout,
                        crossfade,
                        self.desktop_monitor,
                    ));
                } else if card.has_preview {
                    // Keep the valid warm cached preview rather than reverting to an icon.
                    card.sampled = true;
                } else {
                    card.fallback()?;
                }
            } else {
                match card.preview(
                    &self.engine,
                    &mut stream,
                    self.layout,
                    crossfade,
                    allow_cache && !is_desktop,
                ) {
                    Ok(PreviewUpdate::Pending) => remaining.push((i, stream, started)),
                    Ok(PreviewUpdate::Painted(maybe_snapshot)) => {
                        if !is_desktop && let Some(snapshot) = maybe_snapshot {
                            super::store_cached_preview(key, snapshot);
                        }
                    }
                    Err(_) => {
                        if is_desktop {
                            drop(card.paint_desktop(
                                &self.engine,
                                self.layout,
                                crossfade,
                                self.desktop_monitor,
                            ));
                        } else {
                            super::evict_cached_preview(key);
                            card.fallback()?;
                        }
                    }
                }
            }
        }
        self.snapshots = remaining;

        // Start new side-card snapshots only when the spring has settled so WGC
        // session creation never stutters mid-transition.
        if !animating {
            while self.snapshots.len() < MAX_CONCURRENT_SNAPSHOTS {
                let next = self.stack.iter().rev().find_map(|&(i, _)| {
                    (i != selected
                        && !self.cards[&i].sampled
                        && !self.snapshots.iter().any(|(idx, _, _)| *idx == i))
                    .then_some(i)
                });
                let Some(i) = next else { break };
                if windows[i].hwnd == 0 {
                    if let Some(monitor) = self.desktop_monitor
                        && let Some(wp_hwnd) = capture::find_live_wallpaper_hwnd()
                        && let Ok(stream) = Capture::start_desktop(wp_hwnd, monitor)
                    {
                        self.snapshots.push((i, stream, Instant::now()));
                    } else if let Some(card) = self.cards.get_mut(&i) {
                        drop(card.paint_desktop(
                            &self.engine,
                            self.layout,
                            crossfade,
                            self.desktop_monitor,
                        ));
                    }
                } else if capture::available(&windows[i])
                    && let Ok(stream) = Capture::start_snapshot(&windows[i])
                {
                    self.snapshots.push((i, stream, Instant::now()));
                } else if let Some(card) = self.cards.get_mut(&i) {
                    let key = PreviewKey::new(windows[i].hwnd, windows[i].pid);
                    super::evict_cached_preview(key);
                    card.fallback()?;
                }
            }
        }
        self.commit()
    }

    fn commit(&self) -> Result<()> {
        // SAFETY: called on the owning UI thread after all surface draws have ended.
        unsafe { self.engine.dcomp_device.Commit() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows_sys::Win32::{
        Foundation::HWND, Graphics::Gdi::UpdateWindow, UI::WindowsAndMessaging::*,
    };

    struct Fixture(HWND);

    impl Drop for Fixture {
        fn drop(&mut self) {
            // SAFETY: the test creates and destroys each fixture on the same thread.
            unsafe {
                DestroyWindow(self.0);
            }
        }
    }

    fn fixture(style: u32, extended: u32) -> Result<Fixture> {
        // SAFETY: STATIC is a system class. No user data or custom callbacks.
        let hwnd = unsafe {
            CreateWindowExW(
                extended | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                windows::core::w!("STATIC").as_ptr(),
                std::ptr::null(),
                WS_POPUP | style,
                32,
                32,
                320,
                180,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        Ok(Fixture(hwnd))
    }

    #[test]
    fn radial_wedge_rotates_about_its_own_center() {
        use crate::dock::dcomp::rotated_matrix;

        let half = 335.0_f32;
        let (tx, ty) = (625.0_f32, 205.0_f32);
        for angle_deg in [0.0_f32, 45.0, 90.0, 180.0, 270.0] {
            let [m11, m12, m21, m22, m31, m32] =
                rotated_matrix(1.0, 1.0, tx, ty, angle_deg, (tx + half, ty + half));
            let x = half * m11 + half * m21 + m31;
            let y = half * m12 + half * m22 + m32;
            assert!(
                (x - (tx + half)).abs() < 0.01 && (y - (ty + half)).abs() < 0.01,
                "{angle_deg} degrees moved the wedge center to ({x}, {y})"
            );
        }
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop with D3D11 and window capture"]
    fn composition_and_capture_smoke() -> Result<()> {
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                // SAFETY: balances the successful initialization below.
                unsafe {
                    CoUninitialize();
                }
            }
        }
        // SAFETY: the test owns this thread and releases the scene before COM.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        let _apartment = Apartment;
        let target = fixture(0, WS_EX_NOREDIRECTIONBITMAP)?;
        const SS_WHITERECT: u32 = 6;
        let source = fixture(SS_WHITERECT, 0)?;
        // SAFETY: only the test's blank fixture is shown and captured.
        unsafe {
            ShowWindow(source.0, SW_SHOWNOACTIVATE);
            UpdateWindow(source.0);
        }
        let window = RunningWindow {
            hwnd: source.0 as usize,
            pid: std::process::id(),
            title: "Fixture".into(),
            exe_path: "".into(),
            aumid: "".into(),
            is_foreground: false,
        };
        let windows: [RunningWindow; 3] = std::array::from_fn(|_| window.clone());
        let mut scene = Scene::new(
            target.0 as usize,
            320.0,
            180.0,
            &windows,
            AltTabStyle::CoverFlow,
            true,
        )?;
        scene.focus(1, &window)?;
        scene.arrange(1, 0.5)?;
        scene.arrange(1, 0.0)?;
        let mut stream = Capture::start(&window)?;
        let start = Instant::now();
        let card = scene.cards.get_mut(&1).unwrap();
        while matches!(
            card.preview(&scene.engine, &mut stream, scene.layout, false, false)?,
            PreviewUpdate::Pending
        ) {
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "WGC frame timed out"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(card.image.state.content.get().is_some_and(|id| id != 0));
        card.fallback()?;
        assert!(card.surface.is_none());
        scene.commit()
    }

    #[test]
    fn switcher_icon_px_scales_for_high_dpi() {
        assert_eq!(switcher_icon_px(1.0), 128);
        assert_eq!(switcher_icon_px(1.25), 128);
        assert_eq!(switcher_icon_px(1.5), 256);
        assert_eq!(switcher_icon_px(2.0), 256);
    }
}
