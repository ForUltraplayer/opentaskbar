//! Direct2D painters for the System & Controls Dynamic Island cards and compact pills.
// Direct2D drawing is FFI; every call runs inside `DcompEngine::draw_surface`.
#![allow(clippy::undocumented_unsafe_blocks)]

use crate::dock::dcomp::*;
use crate::dock::dynamic_island::{IslandDetailLayout, quick_pill_layout};
use crate::ui::flyout::FlyoutIcon;
use crate::widgets::IslandDetailSpec;
use crate::widgets::island_system::{
    ProcessList, SystemCard, SystemPill, SystemSlider, WirelessRow, glyph, speaker_glyph,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
};
use windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush;

type Rect = (f32, f32, f32, f32);

const PILL_PAD: f32 = 10.0;
const PILL_SPARK_W: f32 = 44.0;

/// Drawing helpers over one surface draw; every rect is offset by `origin`.
struct Ink<'a> {
    engine: &'a DcompEngine,
    dc: &'a ID2D1DeviceContext,
    origin: (f32, f32),
    pal: design::Palette,
    is_dark: bool,
}

impl Ink<'_> {
    fn d2d(&self, r: Rect) -> D2D_RECT_F {
        D2D_RECT_F {
            left: r.0 - self.origin.0,
            top: r.1 - self.origin.1,
            right: r.2 - self.origin.0,
            bottom: r.3 - self.origin.1,
        }
    }

    fn point(&self, x: f32, y: f32) -> Vector2 {
        Vector2 {
            X: x - self.origin.0,
            Y: y - self.origin.1,
        }
    }

    /// Text and line ink for neutral fills (`ink` at `alpha`).
    fn neutral(&self) -> Rgb {
        if self.is_dark {
            (0xff, 0xff, 0xff)
        } else {
            (0x00, 0x00, 0x00)
        }
    }

    unsafe fn brush(&self, color: Rgb, alpha: f32) -> Result<ID2D1SolidColorBrush> {
        unsafe {
            self.dc
                .CreateSolidColorBrush(&color_rgba(color.0, color.1, color.2, alpha), None)
        }
    }

    unsafe fn fill(&self, r: Rect, radius: f32, color: Rgb, alpha: f32) -> Result<()> {
        if r.2 - r.0 <= 0.0 || r.3 - r.1 <= 0.0 {
            return Ok(());
        }
        unsafe {
            let brush = self.brush(color, alpha)?;
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: self.d2d(r),
                    radiusX: radius,
                    radiusY: radius,
                },
                &brush,
            );
        }
        Ok(())
    }

    unsafe fn outline(&self, r: Rect, radius: f32, color: Rgb, alpha: f32) -> Result<()> {
        unsafe {
            let brush = self.brush(color, alpha)?;
            self.dc.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: self.d2d((r.0 + 0.5, r.1 + 0.5, r.2 - 0.5, r.3 - 0.5)),
                    radiusX: radius,
                    radiusY: radius,
                },
                &brush,
                1.0,
                None,
            );
        }
        Ok(())
    }

    unsafe fn vline(&self, x: f32, top: f32, bottom: f32, color: Rgb, alpha: f32) -> Result<()> {
        unsafe {
            let brush = self.brush(color, alpha)?;
            self.dc
                .DrawLine(self.point(x, top), self.point(x, bottom), &brush, 1.0, None);
        }
        Ok(())
    }

    fn format(&self, size: f32, bold: bool, align: u8) -> Result<IDWriteTextFormat> {
        self.engine
            .cached_text_format(design::fonts::scaled_size(size), bold, align)
    }

    /// Advance width of `text`, used to lay out left-aligned pill content.
    fn measure(&self, text: &str, size: f32, bold: bool) -> f32 {
        measure_text(self.engine, text, size, bold)
    }

    /// Single-line text with tabular numerals; `align` is 0 center, 1 leading, 2 trailing.
    #[allow(clippy::too_many_arguments)]
    unsafe fn text(
        &self,
        text: &str,
        size: f32,
        bold: bool,
        align: u8,
        r: Rect,
        color: Rgb,
        alpha: f32,
    ) -> Result<()> {
        if text.is_empty() || r.2 - r.0 < 1.0 {
            return Ok(());
        }
        let fmt = self.format(size, bold, align)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let layout = self.engine.dwrite_factory.CreateTextLayout(
                &wide,
                &fmt,
                r.2 - r.0,
                (r.3 - r.1).max(1.0),
            )?;
            let _ = layout.SetTypography(
                &self.engine.tnum_typo,
                windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: wide.len() as u32,
                },
            );
            let brush = self.brush(color, alpha)?;
            self.dc.DrawTextLayout(
                self.point(r.0, r.1),
                &layout,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        Ok(())
    }

    unsafe fn glyph(&self, glyph: &str, r: Rect, size: f32, color: Rgb, alpha: f32) -> Result<()> {
        unsafe { draw_fluent_str_d2d(self.engine, self.dc, glyph, self.d2d(r), size, color, alpha) }
    }

    /// Smoothed line chart of `values` (`0..=1`) with a translucent area under it.
    unsafe fn sparkline(&self, r: Rect, values: &[f32], color: Rgb, area_alpha: f32) -> Result<()> {
        if values.len() < 2 || r.2 - r.0 < 4.0 || r.3 - r.1 < 4.0 {
            return Ok(());
        }
        let step = (r.2 - r.0) / (values.len() - 1) as f32;
        let points: Vec<Vector2> = values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let y = r.3 - 1.0 - v.clamp(0.0, 1.0) * (r.3 - r.1 - 2.0);
                self.point(r.0 + i as f32 * step, y)
            })
            .collect();
        let build = |closed: bool| -> Result<ID2D1PathGeometry> {
            unsafe {
                let path = self.engine.d2d_factory.CreatePathGeometry()?;
                let sink = path.Open()?;
                sink.BeginFigure(
                    points[0],
                    if closed {
                        D2D1_FIGURE_BEGIN_FILLED
                    } else {
                        D2D1_FIGURE_BEGIN_HOLLOW
                    },
                );
                for pair in points.windows(2) {
                    let mid = (pair[0].X + pair[1].X) * 0.5;
                    sink.AddBezier(
                        &windows::Win32::Graphics::Direct2D::Common::D2D1_BEZIER_SEGMENT {
                            point1: Vector2 {
                                X: mid,
                                Y: pair[0].Y,
                            },
                            point2: Vector2 {
                                X: mid,
                                Y: pair[1].Y,
                            },
                            point3: pair[1],
                        },
                    );
                }
                if closed {
                    let bottom = r.3 - self.origin.1;
                    let last = points[points.len() - 1];
                    sink.AddLine(Vector2 {
                        X: last.X,
                        Y: bottom,
                    });
                    sink.AddLine(Vector2 {
                        X: points[0].X,
                        Y: bottom,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                } else {
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                }
                sink.Close()?;
                Ok(path.into())
            }
        };
        unsafe {
            if area_alpha > 0.0 {
                let area = build(true)?;
                self.dc
                    .FillGeometry(&area, &self.brush(color, area_alpha)?, None);
            }
            let line = build(false)?;
            self.dc.DrawGeometry(
                &line,
                &self.brush(color, 0.95)?,
                1.5,
                Some(&self.engine.round_stroke),
            );
        }
        Ok(())
    }

    unsafe fn icon(&self, icon: &FlyoutIcon, r: Rect) -> Result<bool> {
        let Some(pitch) = bgra_upload_pitch(icon.width, icon.height, icon.bgra.len()) else {
            return Ok(false);
        };
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        unsafe {
            let bitmap = self.dc.CreateBitmap(
                D2D_SIZE_U {
                    width: icon.width,
                    height: icon.height,
                },
                Some(icon.bgra.as_ptr().cast()),
                pitch,
                &raw const props,
            )?;
            self.dc.DrawBitmap(
                &bitmap,
                Some(&self.d2d(r)),
                1.0,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
        }
        Ok(true)
    }

    /// Battery capsule with a terminal nub; a bolt sits inside while charging.
    unsafe fn battery(&self, r: Rect, percent: u32, charging: bool) -> Result<()> {
        let pal = &self.pal;
        let edge = if charging {
            pal.success
        } else {
            pal.text_secondary
        };
        let body = (r.0, r.1, r.2 - 3.0, r.3);
        let h = r.3 - r.1;
        unsafe {
            self.outline(body, 4.0, edge, 0.9)?;
            self.fill(
                (body.2 + 1.0, r.1 + h * 0.32, r.2, r.3 - h * 0.32),
                1.0,
                edge,
                0.9,
            )?;
            let inner = (body.0 + 2.0, body.1 + 2.0, body.2 - 2.0, body.3 - 2.0);
            let fill_w = (inner.2 - inner.0) * (percent.min(100) as f32 / 100.0);
            let fill = if charging {
                pal.success
            } else if percent <= 20 {
                pal.danger
            } else {
                pal.text_primary
            };
            self.fill(
                (inner.0, inner.1, inner.0 + fill_w, inner.3),
                2.0,
                fill,
                if charging { 0.95 } else { 0.72 },
            )?;
            if charging {
                self.glyph("\u{E945}", body, (h - 2.0).max(8.0), pal.surface, 1.0)?;
            }
        }
        Ok(())
    }

    /// Thin value bar: track plus fill.
    unsafe fn bar(&self, r: Rect, ratio: f32, color: Rgb) -> Result<()> {
        let radius = (r.3 - r.1) * 0.5;
        unsafe {
            self.fill(
                r,
                radius,
                self.neutral(),
                if self.is_dark { 0.14 } else { 0.10 },
            )?;
            let fill_w = (r.2 - r.0) * ratio.clamp(0.0, 1.0);
            if fill_w >= 1.0 {
                self.fill(
                    (r.0, r.1, r.0 + fill_w.max(radius * 2.0), r.3),
                    radius,
                    color,
                    0.95,
                )?;
            }
        }
        Ok(())
    }

    /// Button chrome: hover/pressed lift a soft fill; `on` uses the selected fill.
    unsafe fn button(
        &self,
        r: Rect,
        radius: f32,
        on: bool,
        hovered: bool,
        pressed: bool,
    ) -> Result<()> {
        let pal = &self.pal;
        unsafe {
            if on {
                let alpha = if pressed { 0.78 } else { 1.0 };
                self.fill(r, radius, pal.selected_fill, alpha)?;
            } else {
                let base = if self.is_dark { 0.07 } else { 0.05 };
                let lift = if pressed {
                    0.10
                } else if hovered {
                    0.05
                } else {
                    0.0
                };
                self.fill(r, radius, self.neutral(), base + lift)?;
            }
        }
        Ok(())
    }
}

fn card_glyph(card: &SystemCard, widget_id: &str) -> &'static str {
    match card {
        SystemCard::Wireless { .. } => "\u{E702}",
        SystemCard::Storage { .. } => glyph::STORAGE,
        SystemCard::Stats(_) => "\u{E950}",
        SystemCard::Net(_) => "\u{E968}",
        SystemCard::Audio(audio) => speaker_glyph(audio.volume, audio.muted),
        SystemCard::Quick(_) => "\u{E713}",
        SystemCard::Timer { .. } => match widget_id {
            "focus" => glyph::FOCUS,
            "stopwatch" => glyph::STOPWATCH,
            _ => glyph::COUNTDOWN,
        },
        SystemCard::Day { .. } => glyph::BRIGHTNESS,
    }
}

/// Interaction state of the expanded card's buttons.
pub(crate) struct SystemCardState {
    pub hovered: Option<usize>,
    pub pressed: Option<usize>,
}

impl DcompEngine {
    /// Expanded System & Controls card, drawn into the detail panel of `layout`.
    pub(crate) fn create_island_system_surface(
        &self,
        card: &SystemCard,
        spec: &IslandDetailSpec,
        layout: &IslandDetailLayout,
        dpi: f32,
        is_dark: bool,
        state: &SystemCardState,
    ) -> Result<IDCompositionSurface> {
        let pal = design::active_palette(is_dark);
        let dpi = dpi.max(0.5);
        let (pl, pt, pr, pb) = layout.panel;
        let w_px = ((pr - pl).max(1.0) * dpi).ceil() as u32;
        let h_px = ((pb - pt).max(1.0) * dpi).ceil() as u32;
        let Some(sys) = layout.system.as_ref() else {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        };
        self.draw_surface(w_px, h_px, |dc, _, _| unsafe {
            let prev = set_dpi_transform(dc, dpi);
            let ink = Ink {
                engine: self,
                dc,
                origin: (pl, pt),
                pal,
                is_dark,
            };
            let fg = pal.text_primary;
            let muted = pal.text_secondary;
            let accent = pal.widget_accent;
            let soft = if is_dark { 0.07 } else { 0.05 };

            let title = sys.title;
            ink.glyph(
                card_glyph(card, &spec.widget_id),
                (title.0, title.1, title.0 + 18.0, title.3),
                15.0,
                fg,
                0.92,
            )?;
            ink.text(
                &spec.title,
                13.0,
                true,
                1,
                (title.0 + 26.0, title.1, title.2, title.3),
                fg,
                0.98,
            )?;

            let hovered = |i: usize| state.hovered == Some(i);
            let pressed = |i: usize| state.pressed == Some(i);

            match card {
                SystemCard::Wireless { devices, empty } => {
                    if devices.is_empty()
                        && let Some(&row) = sys.rows.first()
                    {
                        ink.text(empty, 13.0, false, 1, row, muted, 0.92)?;
                    }
                    for (device, &row) in devices.iter().zip(&sys.rows) {
                        let cap_w = 30.0;
                        let cap = (row.2 - cap_w, row.1 + 6.0, row.2, row.3 - 6.0);
                        ink.battery(cap, device.percent, device.charging)?;
                        let pct = crate::widgets::format_percent(device.percent);
                        let pct_w = ink.measure(&pct, 13.0, true);
                        ink.text(
                            &pct,
                            13.0,
                            true,
                            2,
                            (cap.0 - 8.0 - pct_w - 4.0, row.1, cap.0 - 8.0, row.3),
                            fg,
                            0.98,
                        )?;
                        ink.glyph(
                            device.glyph,
                            (row.0, row.1, row.0 + 18.0, row.3),
                            15.0,
                            fg,
                            0.9,
                        )?;
                        ink.text(
                            &device.name,
                            13.0,
                            false,
                            1,
                            (row.0 + 26.0, row.1, cap.0 - pct_w - 20.0, row.3),
                            fg,
                            0.98,
                        )?;
                    }
                }
                SystemCard::Storage { drives, empty } => {
                    if drives.is_empty()
                        && let Some(&row) = sys.rows.first()
                    {
                        ink.text(empty, 13.0, false, 1, row, muted, 0.92)?;
                    }
                    for (drive, &row) in drives.iter().zip(&sys.rows) {
                        let line = (row.0, row.1, row.2, row.1 + 18.0);
                        ink.text(&drive.label, 13.0, false, 1, line, fg, 0.98)?;
                        ink.text(&drive.capacity, 12.0, false, 2, line, muted, 0.92)?;
                        ink.bar((row.0, row.3 - 6.0, row.2, row.3), drive.used_ratio, accent)?;
                    }
                }
                SystemCard::Stats(stats) => {
                    for (metric, &tile) in stats.metrics.iter().zip(&sys.tiles) {
                        ink.fill(tile, 12.0, ink.neutral(), soft)?;
                        ink.text(
                            &metric.label,
                            12.0,
                            false,
                            1,
                            (tile.0 + 12.0, tile.1 + 8.0, tile.2 - 12.0, tile.1 + 26.0),
                            muted,
                            0.95,
                        )?;
                        if let Some(temp) = &metric.temperature {
                            let tw = ink.measure(temp, 11.0, true) + 16.0;
                            let pill = (
                                tile.2 - 10.0 - tw,
                                tile.1 + 8.0,
                                tile.2 - 10.0,
                                tile.1 + 26.0,
                            );
                            ink.fill(pill, 9.0, pal.surface, 0.9)?;
                            ink.outline(pill, 9.0, pal.border_rgb, 0.9)?;
                            ink.text(temp, 11.0, true, 0, pill, muted, 0.98)?;
                        }
                        ink.text(
                            &metric.value,
                            24.0,
                            true,
                            1,
                            (tile.0 + 12.0, tile.1 + 28.0, tile.2 - 12.0, tile.1 + 60.0),
                            fg,
                            0.98,
                        )?;
                        ink.sparkline(
                            (tile.0 + 10.0, tile.1 + 64.0, tile.2 - 10.0, tile.3 - 10.0),
                            &metric.history,
                            accent,
                            0.16,
                        )?;
                    }
                    if let Some(header) = sys.row_header {
                        ink.text(&stats.app_label, 12.0, false, 1, header, muted, 0.92)?;
                        ink.text(&stats.cpu_label, 12.0, false, 2, header, muted, 0.92)?;
                    }
                    match &stats.processes {
                        ProcessList::Ready(rows) => {
                            for (process, &row) in rows.iter().zip(&sys.rows) {
                                let icon_rect = (row.0, row.1 + 2.0, row.0 + 18.0, row.1 + 20.0);
                                let drew = match &process.icon {
                                    Some(icon) => ink.icon(icon, icon_rect)?,
                                    None => false,
                                };
                                if !drew {
                                    ink.glyph("\u{ECAA}", icon_rect, 14.0, muted, 0.9)?;
                                }
                                ink.text(&process.value, 13.0, true, 2, row, fg, 0.98)?;
                                ink.text(
                                    &process.name,
                                    13.0,
                                    false,
                                    1,
                                    (row.0 + 26.0, row.1, row.2 - 56.0, row.3),
                                    fg,
                                    0.98,
                                )?;
                            }
                        }
                        ProcessList::Status(message) => {
                            if let Some(&row) = sys.rows.first() {
                                ink.text(message, 12.0, false, 1, row, muted, 0.9)?;
                            }
                        }
                    }
                }
                SystemCard::Net(net) => {
                    if let Some(chart) = sys.chart {
                        ink.fill(chart, 12.0, ink.neutral(), soft)?;
                        let plot = (chart.0 + 6.0, chart.1 + 8.0, chart.2 - 6.0, chart.3 - 4.0);
                        ink.sparkline(plot, &net.down_history, accent, 0.16)?;
                        ink.sparkline(plot, &net.up_history, pal.warning, 0.12)?;
                    }
                    for ((label, value), &block) in
                        [(&net.down_label, &net.down), (&net.up_label, &net.up)]
                            .into_iter()
                            .zip(&sys.values)
                    {
                        ink.text(
                            label,
                            13.0,
                            false,
                            1,
                            (block.0, block.1, block.2, block.1 + 18.0),
                            muted,
                            0.95,
                        )?;
                        let value_rect = (block.0, block.1 + 18.0, block.2, block.3);
                        ink.text(value, 24.0, true, 1, value_rect, fg, 0.98)?;
                        let value_w = ink.measure(value, 24.0, true);
                        ink.text(
                            &net.unit,
                            13.0,
                            false,
                            1,
                            (block.0 + value_w + 6.0, block.1 + 22.0, block.2, block.3),
                            muted,
                            0.92,
                        )?;
                    }
                }
                SystemCard::Audio(audio) => {
                    if let Some(caption) = sys.caption {
                        ink.text(&audio.device_label, 12.0, false, 1, caption, muted, 0.92)?;
                    }
                    if let Some(&drop) = layout.buttons.first() {
                        ink.button(drop, 10.0, false, hovered(0), pressed(0))?;
                        ink.outline(drop, 10.0, pal.border_rgb, 0.8)?;
                        ink.glyph(
                            speaker_glyph(audio.volume, audio.muted),
                            (drop.0 + 10.0, drop.1, drop.0 + 28.0, drop.3),
                            15.0,
                            fg,
                            0.92,
                        )?;
                        ink.text(
                            &audio.device,
                            13.0,
                            false,
                            1,
                            (drop.0 + 36.0, drop.1, drop.2 - 32.0, drop.3),
                            fg,
                            0.98,
                        )?;
                        ink.glyph(
                            glyph::CHEVRON_DOWN,
                            (drop.2 - 28.0, drop.1, drop.2 - 10.0, drop.3),
                            11.0,
                            muted,
                            0.9,
                        )?;
                    }
                    for slider in &sys.sliders {
                        let value = if audio.muted { 0 } else { audio.volume };
                        ink.text(&audio.volume_label, 13.0, false, 1, slider.label, fg, 0.98)?;
                        ink.text(
                            &crate::widgets::format_percent(value),
                            13.0,
                            true,
                            2,
                            slider.label,
                            fg,
                            0.98,
                        )?;
                        paint_thumb_slider(&ink, slider.track, value as f32 / 100.0, accent)?;
                    }
                }
                SystemCard::Quick(quick) => {
                    let tiles = [&quick.wifi, &quick.bluetooth];
                    for (tile_index, tile) in tiles.into_iter().enumerate() {
                        let main_i = tile_index * 2;
                        let (Some(&main), Some(&more)) =
                            (layout.buttons.get(main_i), layout.buttons.get(main_i + 1))
                        else {
                            continue;
                        };
                        let whole = (main.0, main.1, more.2, more.3);
                        ink.button(whole, 12.0, tile.on, false, false)?;
                        if !tile.on {
                            ink.outline(whole, 12.0, pal.border_rgb, 0.8)?;
                        }
                        let ink_c = if tile.on { pal.selected_fg } else { fg };
                        for (i, rect) in [(main_i, main), (main_i + 1, more)] {
                            if hovered(i) || pressed(i) {
                                ink.fill(
                                    rect,
                                    12.0,
                                    ink.neutral(),
                                    if pressed(i) { 0.12 } else { 0.06 },
                                )?;
                            }
                        }
                        ink.vline(more.0, more.1 + 8.0, more.3 - 8.0, ink_c, 0.28)?;
                        ink.glyph(
                            tile.glyph,
                            (main.0 + 10.0, main.1, main.0 + 28.0, main.3),
                            15.0,
                            ink_c,
                            0.95,
                        )?;
                        ink.text(
                            &tile.label,
                            13.0,
                            true,
                            1,
                            (main.0 + 34.0, main.1, main.2 - 4.0, main.3),
                            ink_c,
                            0.98,
                        )?;
                        ink.glyph(glyph::CHEVRON_RIGHT, more, 10.0, ink_c, 0.9)?;
                    }
                    for (offset, tile) in [&quick.night_light, &quick.do_not_disturb]
                        .into_iter()
                        .enumerate()
                    {
                        let i = 4 + offset;
                        let Some(&rect) = layout.buttons.get(i) else {
                            continue;
                        };
                        ink.button(rect, 12.0, tile.on, hovered(i), pressed(i))?;
                        if !tile.on {
                            ink.outline(rect, 12.0, pal.border_rgb, 0.8)?;
                        }
                        let ink_c = if tile.on { pal.selected_fg } else { fg };
                        ink.glyph(
                            tile.glyph,
                            (rect.0 + 10.0, rect.1, rect.0 + 28.0, rect.3),
                            15.0,
                            ink_c,
                            0.95,
                        )?;
                        ink.text(
                            &tile.label,
                            13.0,
                            true,
                            1,
                            (rect.0 + 34.0, rect.1, rect.2 - 6.0, rect.3),
                            ink_c,
                            0.98,
                        )?;
                    }
                    for slider in &sys.sliders {
                        let (label, value, ratio, glyph_s) = match slider.kind {
                            SystemSlider::Brightness => {
                                let value = quick.brightness.unwrap_or(0);
                                (
                                    &quick.brightness_label,
                                    value,
                                    f32::from(value) / 100.0,
                                    glyph::BRIGHTNESS,
                                )
                            }
                            _ => (
                                &quick.opacity_label,
                                quick.opacity,
                                (f32::from(quick.opacity) - 20.0) / 80.0,
                                glyph::OPACITY,
                            ),
                        };
                        ink.text(label, 13.0, false, 1, slider.label, fg, 0.98)?;
                        ink.text(
                            &crate::widgets::format_percent(u32::from(value)),
                            13.0,
                            true,
                            2,
                            slider.label,
                            fg,
                            0.98,
                        )?;
                        paint_pill_slider(&ink, slider.track, ratio, glyph_s)?;
                    }
                }
                SystemCard::Timer { clock } => {
                    if let Some(&value) = sys.values.first() {
                        ink.text(clock, 34.0, true, 1, value, fg, 0.98)?;
                    }
                    for (i, (action, &rect)) in spec.actions.iter().zip(&layout.buttons).enumerate()
                    {
                        if action.primary {
                            let alpha = if pressed(i) {
                                0.78
                            } else if hovered(i) {
                                1.0
                            } else {
                                0.92
                            };
                            ink.fill(rect, 12.0, accent, alpha)?;
                            ink.text(&action.label, 13.0, true, 0, rect, (0xff, 0xff, 0xff), 0.98)?;
                        } else {
                            ink.button(rect, 12.0, false, hovered(i), pressed(i))?;
                            ink.outline(rect, 12.0, pal.border_rgb, 0.8)?;
                            ink.text(&action.label, 13.0, true, 0, rect, fg, 0.98)?;
                        }
                    }
                }
                SystemCard::Day { percent, hours } => {
                    if let Some(&value) = sys.values.first() {
                        ink.text(percent, 34.0, true, 1, value, fg, 0.98)?;
                    }
                    if let Some(line) = sys.timeline {
                        let gap = 3.0;
                        let cell = ((line.2 - line.0) - gap * 23.0) / 24.0;
                        for hour in 0..24 {
                            let x = line.0 + hour as f32 * (cell + gap);
                            let passed = (hour as f32) < *hours;
                            let (color, alpha) = if passed {
                                (accent, 0.9)
                            } else {
                                (ink.neutral(), soft)
                            };
                            ink.fill((x, line.1, x + cell, line.3), 2.0, color, alpha)?;
                        }
                    }
                    if let Some(labels) = sys.timeline_labels {
                        ink.text("00:00", 12.0, false, 1, labels, muted, 0.9)?;
                        ink.text("24:00", 12.0, false, 2, labels, muted, 0.9)?;
                    }
                }
            }
            dc.SetTransform(&raw const prev);
            Ok(())
        })
    }

    /// Paints a compact System & Controls capsule directly onto an active D2D context
    /// so Dock chips (`DayProgress`, `Timed`) share the exact Dynamic Island pill renderer.
    ///
    /// # Safety
    /// `dc` must be between `BeginDraw` and `EndDraw` with the DPI transform applied.
    pub(crate) unsafe fn draw_system_pill(
        &self,
        dc: &ID2D1DeviceContext,
        pill: &SystemPill,
        width_dips: f32,
        height_dips: f32,
        is_dark: bool,
    ) -> Result<()> {
        let pal = design::active_palette(is_dark);
        let flex = (width_dips - self.system_pill_width(pill)).max(0.0);
        let ink = Ink {
            engine: self,
            dc,
            origin: (0.0, 0.0),
            pal,
            is_dark,
        };
        // SAFETY: caller guarantees `dc` is live between BeginDraw and EndDraw.
        unsafe { paint_pill(&ink, pill, width_dips, height_dips, flex) }
    }

    /// Left-aligned compact capsule content for a System & Controls widget.
    pub(crate) fn create_system_pill_surface(
        &self,
        pill: &SystemPill,
        width_dips: f32,
        height_dips: f32,
        dpi: f32,
        is_dark: bool,
    ) -> Result<IDCompositionSurface> {
        let pal = design::active_palette(is_dark);
        let w_px = (width_dips * dpi).ceil().max(1.0) as u32;
        let h_px = (height_dips * dpi).ceil().max(1.0) as u32;
        let flex = (width_dips - self.system_pill_width(pill)).max(0.0);
        self.draw_surface(w_px, h_px, |dc, _, _| unsafe {
            let prev = set_dpi_transform(dc, dpi);
            let ink = Ink {
                engine: self,
                dc,
                origin: (0.0, 0.0),
                pal,
                is_dark,
            };
            paint_pill(&ink, pill, width_dips, height_dips, flex)?;
            dc.SetTransform(&raw const prev);
            Ok(())
        })
    }

    /// Natural width of a compact System & Controls capsule.
    pub(crate) fn system_pill_width(&self, pill: &SystemPill) -> f32 {
        pill_width(pill, &|text, size, bold| {
            measure_text(self, text, size, bold)
        })
    }
}

/// Advance width of single-line `text` in the island UI font.
fn measure_text(engine: &DcompEngine, text: &str, size: f32, bold: bool) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let Ok(fmt) = engine.cached_text_format(design::fonts::scaled_size(size), bold, 1) else {
        return 0.0;
    };
    engine.measure_chip_text(text, &fmt, 40.0)
}

/// Minimum widths of the flexible element of each pill (name, bar, unit).
const FLEX_NAME_MAX: f32 = 140.0;
const FLEX_BAR_MIN: f32 = 72.0;

fn pill_width(pill: &SystemPill, measure: &dyn Fn(&str, f32, bool) -> f32) -> f32 {
    let pct = |v: u32| crate::widgets::format_percent(v);
    match pill {
        SystemPill::Wireless(row) => match row {
            Some(row) => {
                PILL_PAD
                    + 24.0
                    + measure(&row.name, 13.0, true).min(FLEX_NAME_MAX)
                    + 10.0
                    + measure(&pct(row.percent), 12.0, true)
                    + 6.0
                    + 25.0
                    + PILL_PAD
            }
            None => PILL_PAD * 2.0 + 24.0 + measure("—", 13.0, true),
        },
        SystemPill::Storage {
            label, capacity, ..
        } => {
            PILL_PAD
                + 24.0
                + measure(label, 13.0, true)
                + 8.0
                + FLEX_BAR_MIN
                + 8.0
                + measure(capacity, 12.0, false)
                + PILL_PAD
        }
        SystemPill::Stats {
            cpu_label,
            cpu,
            gpu,
            temperature,
            ..
        } => {
            let mut w = PILL_PAD + measure(cpu_label, 11.0, false) + 4.0 + measure(cpu, 13.0, true);
            w += 8.0 + PILL_SPARK_W;
            if let Some((label, value)) = gpu {
                w += 17.0 + measure(label, 11.0, false) + 4.0 + measure(value, 13.0, true);
            }
            if let Some(temp) = temperature {
                w += 17.0 + measure(temp, 12.0, false);
            }
            w + PILL_PAD
        }
        SystemPill::Net { down, up, unit, .. } => {
            PILL_PAD
                + measure("↓", 13.0, true)
                + 3.0
                + measure(down, 13.0, true)
                + 8.0
                + measure("↑", 13.0, true)
                + 3.0
                + measure(up, 13.0, true)
                + 6.0
                + measure(unit, 11.0, false)
                + 10.0
                + PILL_SPARK_W
                + PILL_PAD
        }
        SystemPill::Audio { volume, .. } => {
            PILL_PAD
                + 26.0
                + 84.0
                + 8.0
                + measure(&pct(*volume), 12.0, true).max(measure("100%", 12.0, true))
                + PILL_PAD
        }
        SystemPill::Quick { .. } => crate::dock::dynamic_island::QUICK_PILL_WIDTH_DIPS,
        SystemPill::Timer { text, .. } => {
            PILL_PAD + 26.0 + measure(text, 13.0, true) + PILL_PAD + 2.0
        }
        SystemPill::Day { label, percent, .. } => {
            PILL_PAD
                + measure(label, 11.0, false)
                + 4.0
                + measure(percent, 13.0, true).max(measure("100%", 13.0, true))
                + 10.0
                + 68.0
                + PILL_PAD
        }
    }
}

unsafe fn paint_pill(
    ink: &Ink<'_>,
    pill: &SystemPill,
    width: f32,
    height: f32,
    flex: f32,
) -> Result<()> {
    let pal = ink.pal;
    let fg = pal.text_primary;
    let muted = pal.text_secondary;
    let accent = pal.widget_accent;
    let cy = height * 0.5;
    let full = |l: f32, r: f32| (l, 0.0, r, height);
    let mut x = PILL_PAD;
    // Draws text at the cursor and advances it.
    let put =
        |x: &mut f32, text: &str, size: f32, bold: bool, color: Rgb, gap: f32| -> Result<()> {
            let w = ink.measure(text, size, bold);
            unsafe { ink.text(text, size, bold, 1, full(*x, *x + w + 1.0), color, 0.98)? };
            *x += w + gap;
            Ok(())
        };
    let separator = |x: &mut f32| -> Result<()> {
        *x += 8.0;
        unsafe { ink.vline(*x, cy - 8.0, cy + 8.0, pal.border_rgb, 0.9)? };
        *x += 9.0;
        Ok(())
    };
    unsafe {
        match pill {
            SystemPill::Wireless(row) => {
                let Some(WirelessRow {
                    glyph: device_glyph,
                    name,
                    percent,
                    charging,
                }) = row
                else {
                    ink.glyph("\u{E702}", full(x, x + 18.0), 15.0, fg, 0.9)?;
                    ink.text(
                        "—",
                        13.0,
                        true,
                        1,
                        full(x + 24.0, width - PILL_PAD),
                        muted,
                        0.9,
                    )?;
                    return Ok(());
                };
                ink.glyph(device_glyph, full(x, x + 18.0), 15.0, fg, 0.92)?;
                x += 24.0;
                let cap = (
                    width - PILL_PAD - 25.0,
                    cy - 6.0,
                    width - PILL_PAD,
                    cy + 6.0,
                );
                ink.battery(cap, *percent, *charging)?;
                let pct = crate::widgets::format_percent(*percent);
                let pct_w = ink.measure(&pct, 12.0, true);
                let pct_l = cap.0 - 6.0 - pct_w;
                ink.text(&pct, 12.0, true, 1, full(pct_l, cap.0), muted, 0.98)?;
                ink.text(name, 13.0, true, 1, full(x, pct_l - 10.0), fg, 0.98)?;
            }
            SystemPill::Storage {
                label,
                capacity,
                used_ratio,
            } => {
                ink.glyph(glyph::STORAGE, full(x, x + 18.0), 15.0, fg, 0.92)?;
                x += 24.0;
                put(&mut x, label, 13.0, true, fg, 8.0)?;
                let bar_w = FLEX_BAR_MIN + flex;
                ink.bar((x, cy - 3.0, x + bar_w, cy + 3.0), *used_ratio, accent)?;
                x += bar_w + 8.0;
                put(&mut x, capacity, 12.0, false, muted, 0.0)?;
            }
            SystemPill::Stats {
                cpu_label,
                cpu,
                history,
                gpu,
                temperature,
            } => {
                put(&mut x, cpu_label, 11.0, false, muted, 4.0)?;
                put(&mut x, cpu, 13.0, true, fg, 8.0)?;
                ink.sparkline(
                    (x, cy - 9.0, x + PILL_SPARK_W, cy + 9.0),
                    history,
                    accent,
                    0.0,
                )?;
                x += PILL_SPARK_W;
                if let Some((label, value)) = gpu {
                    separator(&mut x)?;
                    put(&mut x, label, 11.0, false, muted, 4.0)?;
                    put(&mut x, value, 13.0, true, fg, 0.0)?;
                }
                if let Some(temp) = temperature {
                    separator(&mut x)?;
                    put(&mut x, temp, 12.0, false, muted, 0.0)?;
                }
            }
            SystemPill::Net {
                down,
                up,
                unit,
                history,
            } => {
                put(&mut x, "↓", 13.0, true, accent, 3.0)?;
                put(&mut x, down, 13.0, true, fg, 8.0)?;
                put(&mut x, "↑", 13.0, true, pal.success, 3.0)?;
                put(&mut x, up, 13.0, true, fg, 6.0)?;
                put(&mut x, unit, 11.0, false, muted, 0.0)?;
                let spark_l = width - PILL_PAD - PILL_SPARK_W;
                ink.sparkline(
                    (spark_l, cy - 9.0, width - PILL_PAD, cy + 9.0),
                    history,
                    pal.success,
                    0.0,
                )?;
            }
            SystemPill::Audio {
                volume,
                muted: silent,
            } => {
                ink.glyph(
                    speaker_glyph(*volume, *silent),
                    full(x, x + 18.0),
                    15.0,
                    fg,
                    0.92,
                )?;
                x += 26.0;
                let value = if *silent { 0 } else { *volume };
                let pct = crate::widgets::format_percent(value);
                let pct_w = ink.measure(&pct, 12.0, true);
                let bar_r = width - PILL_PAD - pct_w - 8.0;
                ink.bar((x, cy - 3.0, bar_r, cy + 3.0), value as f32 / 100.0, accent)?;
                ink.text(
                    &pct,
                    12.0,
                    true,
                    2,
                    full(bar_r, width - PILL_PAD),
                    muted,
                    0.98,
                )?;
            }
            SystemPill::Quick {
                wifi,
                bluetooth,
                night_light,
                opacity,
            } => {
                let regions = quick_pill_layout(width, height);
                let split = |main: Rect, more: Rect, on: bool, g: &str| -> Result<()> {
                    let whole = (main.0, main.1, more.2, more.3);
                    let (fill, alpha, ink_c) = if on {
                        (accent, 1.0, (0xff, 0xff, 0xff))
                    } else {
                        (ink.neutral(), if ink.is_dark { 0.10 } else { 0.07 }, fg)
                    };
                    ink.fill(whole, 13.0, fill, alpha)?;
                    ink.vline(more.0, more.1 + 6.0, more.3 - 6.0, ink_c, 0.35)?;
                    ink.glyph(g, main, 14.0, ink_c, 0.98)?;
                    ink.glyph(glyph::CHEVRON_RIGHT, more, 9.0, ink_c, 0.95)?;
                    Ok(())
                };
                split(regions.wifi, regions.wifi_more, *wifi, glyph::WIFI)?;
                split(
                    regions.bluetooth,
                    regions.bluetooth_more,
                    *bluetooth,
                    glyph::BLUETOOTH,
                )?;
                for (rect, on, g) in [
                    (regions.night_light, *night_light, glyph::NIGHT_LIGHT),
                    (regions.do_not_disturb, false, glyph::DO_NOT_DISTURB),
                ] {
                    let (fill, alpha, ink_c) = if on {
                        (accent, 1.0, (0xff, 0xff, 0xff))
                    } else {
                        (ink.neutral(), if ink.is_dark { 0.10 } else { 0.07 }, fg)
                    };
                    ink.fill(rect, 13.0, fill, alpha)?;
                    ink.glyph(g, rect, 14.0, ink_c, 0.98)?;
                }
                ink.vline(regions.separator_x, cy - 9.0, cy + 9.0, pal.border_rgb, 0.9)?;
                ink.glyph(glyph::OPACITY, regions.opacity_icon, 14.0, fg, 0.9)?;
                let ratio = (f32::from(*opacity) - 20.0) / 80.0;
                paint_thumb_slider(ink, regions.opacity_track, ratio, accent)?;
                ink.text(
                    &crate::widgets::format_percent(u32::from(*opacity)),
                    12.0,
                    true,
                    2,
                    regions.opacity_value,
                    muted,
                    0.98,
                )?;
            }
            SystemPill::Timer {
                glyph: g,
                text,
                focus,
            } => {
                let color = if *focus { (0xd4, 0x54, 0x3b) } else { muted };
                let text_w = ink.measure(text, 13.0, true) + 2.0;
                let icon_space = if width >= text_w + 33.0 { 25.0 } else { 0.0 };
                let start = ((width - text_w - icon_space) * 0.5)
                    .clamp(0.0, PILL_PAD)
                    .round();
                if icon_space > 0.0 {
                    ink.glyph(g, full(start, start + 18.0), 15.0, color, 0.96)?;
                }
                ink.text(
                    text,
                    13.0,
                    true,
                    1,
                    full(start + icon_space, width - start),
                    fg,
                    0.98,
                )?;
            }
            SystemPill::Day {
                label,
                percent,
                ratio,
            } => {
                let compact = height <= 42.0;
                let pad = if compact { 10.0 } else { PILL_PAD };
                let mut dx = pad;
                put(&mut dx, label, 11.0, false, muted, 5.0)?;
                let pct_w = ink.measure(percent, 12.5, true);
                ink.text(percent, 12.5, true, 1, full(dx, dx + pct_w + 1.0), fg, 0.98)?;
                dx += pct_w + 8.0;
                let avail_w = (width - pad - dx).max(30.0);
                let gap = 2.0_f32;
                let seg_w = ((avail_w - gap * 9.0) / 10.0).clamp(3.0, 5.0).floor();
                let seg_h = if compact { 11.0 } else { 12.0 };
                let seg_top = (cy - seg_h * 0.5).round();
                let lit = (ratio.clamp(0.0, 1.0) * 10.0).round() as usize;
                for i in 0..10 {
                    let left = (dx + i as f32 * (seg_w + gap)).round();
                    if left + seg_w > width - pad + 1.0 {
                        break;
                    }
                    let (color, alpha) = if i < lit {
                        (accent, 0.95)
                    } else {
                        (ink.neutral(), if ink.is_dark { 0.14 } else { 0.10 })
                    };
                    ink.fill(
                        (left, seg_top, left + seg_w, seg_top + seg_h),
                        1.5,
                        color,
                        alpha,
                    )?;
                }
            }
        }
    }
    Ok(())
}

/// Thin track with a filled portion and a round thumb (volume, compact opacity).
unsafe fn paint_thumb_slider(ink: &Ink<'_>, track: Rect, ratio: f32, color: Rgb) -> Result<()> {
    let ratio = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let cy = (track.1 + track.3) * 0.5;
    let radius = 7.0;
    let usable = (track.2 - track.0 - radius * 2.0).max(1.0);
    let thumb_x = track.0 + radius + usable * ratio;
    unsafe {
        ink.bar((track.0, cy - 2.5, track.2, cy + 2.5), 0.0, color)?;
        ink.fill((track.0, cy - 2.5, thumb_x, cy + 2.5), 2.5, color, 0.95)?;
        let brush = ink.brush(color, 1.0)?;
        ink.dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: ink.point(thumb_x, cy),
                radiusX: radius,
                radiusY: radius,
            },
            &brush,
        );
    }
    Ok(())
}

/// Thick rounded value pill with a leading glyph (brightness, opacity).
unsafe fn paint_pill_slider(ink: &Ink<'_>, track: Rect, ratio: f32, g: &str) -> Result<()> {
    let ratio = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let radius = (track.3 - track.1) * 0.5;
    let pal = ink.pal;
    let (fill, glyph_c) = if ink.is_dark {
        ((0xed, 0xf0, 0xe9), (0x3a, 0x46, 0x3c))
    } else {
        ((0xff, 0xff, 0xff), pal.text_secondary)
    };
    unsafe {
        ink.fill(
            track,
            radius,
            ink.neutral(),
            if ink.is_dark { 0.16 } else { 0.10 },
        )?;
        let fill_r = track.0 + (track.2 - track.0) * ratio;
        if fill_r - track.0 >= 1.0 {
            ink.fill(
                (
                    track.0,
                    track.1,
                    fill_r.max(track.0 + radius * 2.0),
                    track.3,
                ),
                radius,
                fill,
                1.0,
            )?;
        }
        ink.outline(track, radius, pal.border_rgb, 0.9)?;
        let glyph_on_fill = ratio >= 0.14;
        ink.glyph(
            g,
            (track.0 + 10.0, track.1, track.0 + 32.0, track.3),
            15.0,
            if glyph_on_fill {
                glyph_c
            } else {
                pal.text_secondary
            },
            0.95,
        )?;
    }
    Ok(())
}
