//! Direct2D painters for the System & Controls Dynamic Island cards and compact pills.
// Direct2D drawing is FFI; every call runs inside `DcompEngine::draw_surface`.
#![allow(clippy::undocumented_unsafe_blocks)]

use crate::dock::dcomp::ink::Ink;
use crate::dock::dcomp::*;
use crate::dock::dynamic_island::{IslandDetailLayout, quick_pill_layout};
use crate::ui::flyout::FlyoutIcon;
use crate::widgets::IslandDetailSpec;
use crate::widgets::island_system::{
    ProcessList, SystemCard, SystemPill, SystemSlider, WirelessRow, glyph, speaker_glyph,
};
use opentaskbar_core::settings::PeriodProgressChipMode;

type Rect = (f32, f32, f32, f32);

const PILL_PAD: f32 = 10.0;
const PILL_SPARK_W: f32 = 44.0;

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
            let ink = Ink::new(self, dc, (pl, pt), is_dark)?;
            let fg = pal.text_primary;
            let muted = pal.text_secondary;
            let accent = pal.widget_accent;
            let accent_fg = ink.accent_foreground();
            let soft = if is_dark { 0.07 } else { 0.05 };

            let dir = opentaskbar_ui::direction::direction();
            let title = sys.title;
            let (t_gl, t_gr) = opentaskbar_ui::direction::mirror_span(
                dir,
                title.0,
                title.2,
                title.0,
                title.0 + 18.0,
            );
            let (t_xl, t_xr) = opentaskbar_ui::direction::mirror_span(
                dir,
                title.0,
                title.2,
                title.0 + 26.0,
                title.2,
            );
            ink.glyph(
                card_glyph(card, &spec.widget_id),
                (t_gl, title.1, t_gr, title.3),
                15.0,
                fg,
                0.92,
            )?;
            ink.text(
                &spec.title,
                13.0,
                true,
                1,
                (t_xl, title.1, t_xr, title.3),
                fg,
                0.98,
            )?;

            let hovered = |i: usize| state.hovered == Some(i);
            let pressed = |i: usize| state.pressed == Some(i);

            match card {
                SystemCard::Wireless { devices, empty } => {
                    use opentaskbar_ui::chip_spec::WirelessChipState;
                    if devices.is_empty()
                        && let Some(&row) = sys.rows.first()
                    {
                        ink.text(empty, 13.0, false, 1, row, muted, 0.92)?;
                    }
                    for (device, &row) in devices.iter().zip(&sys.rows) {
                        let mr = |l: f32, r: f32| {
                            opentaskbar_ui::direction::mirror_span(dir, row.0, row.2, l, r)
                        };
                        let cap_w = 30.0;
                        let cap_l = row.2 - cap_w;
                        let (cl, cr) = mr(cap_l, row.2);
                        let cap = (cl, row.1 + 6.0, cr, row.3 - 6.0);
                        ink.battery(
                            cap,
                            if device.state == WirelessChipState::Disconnected {
                                0
                            } else {
                                device.percent
                            },
                            device.charging,
                        )?;
                        let pct = match device.state {
                            WirelessChipState::Disconnected => "—".to_owned(),
                            WirelessChipState::Sleeping => {
                                format!("~{}", crate::widgets::format_percent(device.percent))
                            }
                            WirelessChipState::Low => {
                                format!("△ {}", crate::widgets::format_percent(device.percent))
                            }
                            WirelessChipState::Critical => {
                                format!("! {}", crate::widgets::format_percent(device.percent))
                            }
                            WirelessChipState::Charging => {
                                format!("⚡ {}", crate::widgets::format_percent(device.percent))
                            }
                            WirelessChipState::Normal => {
                                crate::widgets::format_percent(device.percent)
                            }
                        };
                        let pct_col = match device.state {
                            WirelessChipState::Charging => {
                                crate::dock::dcomp::chips::wireless_battery::emerald_rgb(is_dark)
                            }
                            WirelessChipState::Low => {
                                crate::dock::dcomp::chips::wireless_battery::warning_text_rgb(
                                    &pal, is_dark,
                                )
                            }
                            WirelessChipState::Critical => {
                                crate::dock::dcomp::chips::wireless_battery::danger_text_rgb(
                                    &pal, is_dark,
                                )
                            }
                            WirelessChipState::Sleeping | WirelessChipState::Disconnected => muted,
                            WirelessChipState::Normal => fg,
                        };
                        let pct_w = ink.measure(&pct, 13.0, true);
                        let (pl, pr) = mr(cap_l - 8.0 - pct_w - 4.0, cap_l - 8.0);
                        ink.text(&pct, 13.0, true, 2, (pl, row.1, pr, row.3), pct_col, 0.98)?;
                        let (gl, gr) = mr(row.0, row.0 + 18.0);
                        ink.glyph(device.glyph, (gl, row.1, gr, row.3), 15.0, fg, 0.9)?;
                        let (nl, nr) = mr(row.0 + 26.0, cap_l - pct_w - 20.0);
                        ink.text(
                            &device.name,
                            13.0,
                            false,
                            1,
                            (nl, row.1, nr, row.3),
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
                        ink.fill(tile, 12.0, ink.theme_ink(), soft)?;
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
                                let mr = |l: f32, r: f32| {
                                    opentaskbar_ui::direction::mirror_span(dir, row.0, row.2, l, r)
                                };
                                let (il, ir) = mr(row.0, row.0 + 18.0);
                                let icon_rect = (il, row.1 + 2.0, ir, row.1 + 20.0);
                                let drew = match &process.icon {
                                    Some(icon) => ink.icon(icon, icon_rect)?,
                                    None => false,
                                };
                                if !drew {
                                    ink.glyph("\u{ECAA}", icon_rect, 14.0, muted, 0.9)?;
                                }
                                ink.text(&process.value, 13.0, true, 2, row, fg, 0.98)?;
                                let (nl, nr) = mr(row.0 + 26.0, row.2 - 56.0);
                                ink.text(
                                    &process.name,
                                    13.0,
                                    false,
                                    1,
                                    (nl, row.1, nr, row.3),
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
                        ink.fill(chart, 12.0, ink.theme_ink(), soft)?;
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
                        let md = |l: f32, r: f32| {
                            opentaskbar_ui::direction::mirror_span(dir, drop.0, drop.2, l, r)
                        };
                        ink.button(drop, 10.0, false, hovered(0), pressed(0))?;
                        ink.outline(drop, 10.0, pal.border_rgb, 0.8)?;
                        let (sl, sr) = md(drop.0 + 10.0, drop.0 + 28.0);
                        ink.glyph(
                            speaker_glyph(audio.volume, audio.muted),
                            (sl, drop.1, sr, drop.3),
                            15.0,
                            fg,
                            0.92,
                        )?;
                        let (tl, tr) = md(drop.0 + 36.0, drop.2 - 32.0);
                        ink.text(
                            &audio.device,
                            13.0,
                            false,
                            1,
                            (tl, drop.1, tr, drop.3),
                            fg,
                            0.98,
                        )?;
                        let (cl, cr) = md(drop.2 - 28.0, drop.2 - 10.0);
                        ink.glyph(
                            glyph::CHEVRON_DOWN,
                            (cl, drop.1, cr, drop.3),
                            11.0,
                            muted,
                            0.9,
                        )?;
                    }
                    for (index, slider) in sys.sliders.iter().enumerate() {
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
                        if hovered(layout.buttons.len() + index) {
                            ink.outline(slider.track, 10.0, accent, 1.0)?;
                        }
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
                        let whole = (main.0.min(more.0), main.1, main.2.max(more.2), main.3);
                        let main_span = |left, right| {
                            opentaskbar_ui::direction::mirror_span(dir, main.0, main.2, left, right)
                        };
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
                        let divider = if dir.is_rtl() { more.2 } else { more.0 };
                        ink.vline(divider, more.1 + 8.0, more.3 - 8.0, ink_c, 0.28)?;
                        let (glyph_left, glyph_right) = main_span(main.0 + 10.0, main.0 + 28.0);
                        ink.glyph(
                            tile.glyph,
                            (glyph_left, main.1, glyph_right, main.3),
                            15.0,
                            ink_c,
                            0.95,
                        )?;
                        let (text_left, text_right) = main_span(main.0 + 34.0, main.2 - 4.0);
                        ink.text(
                            tile.label,
                            13.0,
                            true,
                            1,
                            (text_left, main.1, text_right, main.3),
                            ink_c,
                            0.98,
                        )?;
                        ink.glyph(
                            opentaskbar_ui::direction::glyph(glyph::CHEVRON_RIGHT),
                            more,
                            10.0,
                            ink_c,
                            0.9,
                        )?;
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
                        let span = |left, right| {
                            opentaskbar_ui::direction::mirror_span(dir, rect.0, rect.2, left, right)
                        };
                        let (glyph_left, glyph_right) = span(rect.0 + 10.0, rect.0 + 28.0);
                        ink.glyph(
                            tile.glyph,
                            (glyph_left, rect.1, glyph_right, rect.3),
                            15.0,
                            ink_c,
                            0.95,
                        )?;
                        let (text_left, text_right) = span(rect.0 + 34.0, rect.2 - 6.0);
                        ink.text(
                            tile.label,
                            13.0,
                            true,
                            1,
                            (text_left, rect.1, text_right, rect.3),
                            ink_c,
                            0.98,
                        )?;
                    }
                    for (index, slider) in sys.sliders.iter().enumerate() {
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
                        if hovered(layout.buttons.len() + index) {
                            ink.outline(slider.track, 10.0, accent, 1.0)?;
                        }
                    }
                }
                SystemCard::Timer { clock, countdown } => {
                    if let Some(&value) = sys.values.first() {
                        let size = if countdown.is_some() { 40.0 } else { 34.0 };
                        ink.text(clock, size, true, 1, value, fg, 0.98)?;
                        if let Some(countdown) = countdown {
                            let total = format!("/ {}", countdown.total);
                            ink.text(&total, 13.0, false, 2, value, muted, 0.95)?;
                        }
                    }
                    if let Some(countdown) = countdown {
                        let chip_w = ink.measure(&countdown.status, 11.0, true) + 16.0;
                        let (ml, mr) = opentaskbar_ui::direction::mirror_span(
                            dir,
                            title.0,
                            title.2,
                            title.2 - chip_w,
                            title.2,
                        );
                        let chip = (ml, title.1, mr, title.3);
                        let (chip_color, chip_fill) = if countdown.running {
                            (accent, 0.18)
                        } else {
                            (muted, 0.12)
                        };
                        ink.fill(chip, 8.0, chip_color, chip_fill)?;
                        ink.text(&countdown.status, 11.0, true, 0, chip, chip_color, 0.98)?;
                        if let Some(bar) = sys.timeline {
                            ink.bar(bar, countdown.ratio, accent)?;
                        }
                    }
                    for (i, (action, &rect)) in spec.actions.iter().zip(&layout.buttons).enumerate()
                    {
                        if action.id.starts_with("preset:") {
                            // `primary` marks the configured duration.
                            if action.primary {
                                ink.fill(rect, 8.0, accent, 0.18)?;
                                ink.text(&action.label, 12.0, true, 0, rect, accent, 0.98)?;
                            } else {
                                ink.button(rect, 8.0, false, hovered(i), pressed(i))?;
                                ink.text(&action.label, 12.0, false, 0, rect, fg, 0.92)?;
                            }
                        } else if action.primary {
                            let alpha = if pressed(i) {
                                0.78
                            } else if hovered(i) {
                                1.0
                            } else {
                                0.92
                            };
                            ink.fill(rect, 12.0, accent, alpha)?;
                            ink.text(&action.label, 13.0, true, 0, rect, accent_fg, 0.98)?;
                        } else {
                            ink.button(rect, 12.0, false, hovered(i), pressed(i))?;
                            ink.outline(rect, 12.0, pal.border_rgb, 0.8)?;
                            ink.text(&action.label, 13.0, true, 0, rect, fg, 0.98)?;
                        }
                    }
                }
                SystemCard::Day {
                    percent,
                    hours,
                    segments,
                    start_label,
                    end_label,
                    remaining,
                    metrics,
                } => {
                    ink.text(remaining, 12.0, false, 2, title, muted, 0.95)?;
                    if let Some(&value) = sys.values.first() {
                        ink.text(percent, 34.0, true, 1, value, fg, 0.98)?;
                    }
                    for ((value, label), &cell) in metrics.iter().zip(&sys.tiles) {
                        ink.fill(cell, 8.0, ink.theme_ink(), soft)?;
                        let (l, t, r, b) = (cell.0 + 10.0, cell.1, cell.2 - 10.0, cell.3);
                        ink.text(value, 15.0, true, 1, (l, t + 4.0, r, t + 26.0), fg, 0.98)?;
                        ink.text(
                            label,
                            11.0,
                            false,
                            1,
                            (l, t + 26.0, r, b - 4.0),
                            muted,
                            0.95,
                        )?;
                    }
                    if let Some(line) = sys.timeline {
                        let count = (*segments).max(1);
                        let gap = if count > 24 { 2.0 } else { 3.0 };
                        let cell = ((line.2 - line.0) - gap * (count - 1) as f32) / count as f32;
                        for idx in 0..count {
                            let visual = opentaskbar_ui::direction::grid_col(
                                dir,
                                idx as usize,
                                count as usize,
                            );
                            let x = line.0 + visual as f32 * (cell + gap);
                            let passed = (idx as f32) < *hours;
                            let (color, alpha) = if passed {
                                (accent, 0.9)
                            } else {
                                (ink.theme_ink(), soft)
                            };
                            ink.fill((x, line.1, x + cell, line.3), 2.0, color, alpha)?;
                        }
                    }
                    if let Some(labels) = sys.timeline_labels {
                        ink.text(start_label, 12.0, false, 1, labels, muted, 0.9)?;
                        ink.text(end_label, 12.0, false, 2, labels, muted, 0.9)?;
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
        dc: &ID2D1RenderTarget,
        pill: &SystemPill,
        width_dips: f32,
        height_dips: f32,
        is_dark: bool,
    ) -> Result<()> {
        let flex = (width_dips - self.system_pill_width(pill)).max(0.0);
        let ink = Ink::new(self, dc, (0.0, 0.0), is_dark)?;
        // SAFETY: caller guarantees `dc` is live between BeginDraw and EndDraw.
        unsafe { paint_pill(&ink, pill, width_dips, height_dips, flex) }
    }

    /// Paints a Period Progress dock chip in its configured display mode (`Both`, `Bar`, or `Percent`)
    /// without a prefix unit label (unit stays in tooltip and flyout).
    ///
    /// # Safety
    /// `dc` must be between `BeginDraw` and `EndDraw` with the DPI transform applied.
    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn draw_period_progress_chip(
        &self,
        dc: &ID2D1RenderTarget,
        percent: &str,
        ratio: f32,
        mode: PeriodProgressChipMode,
        width_dips: f32,
        height_dips: f32,
        is_dark: bool,
    ) -> Result<()> {
        let ink = Ink::new(self, dc, (0.0, 0.0), is_dark)?;
        let fg = ink.pal.text_primary;
        let accent = ink.pal.widget_accent;
        let compact = height_dips <= 42.0;
        let pad = if compact { 9.0 } else { 10.0 };
        let cy = height_dips * 0.5;
        let seg_h = if compact { 11.0 } else { 12.0 };
        let seg_top = (cy - seg_h * 0.5).round();
        let lit = (ratio.clamp(0.0, 1.0) * 10.0).round() as usize;

        let dir = opentaskbar_ui::direction::direction();
        let m = |l: f32, r: f32| opentaskbar_ui::direction::mirror_span(dir, 0.0, width_dips, l, r);
        // SAFETY: caller guarantees `dc` is live between BeginDraw and EndDraw.
        unsafe {
            match mode {
                PeriodProgressChipMode::Percent => {
                    ink.text(
                        percent,
                        12.5,
                        true,
                        0,
                        (4.0, 0.0, (width_dips - 4.0).max(8.0), height_dips),
                        fg,
                        0.98,
                    )?;
                }
                PeriodProgressChipMode::Bar => {
                    let avail_w = (width_dips - pad * 2.0).max(30.0);
                    let gap = 2.0_f32;
                    let seg_w = ((avail_w - gap * 9.0) / 10.0).clamp(3.0, 5.0).floor();
                    let total_w = seg_w * 10.0 + gap * 9.0;
                    let start_x = ((width_dips - total_w) * 0.5).round().max(pad);
                    for i in 0..10 {
                        let left = (start_x + i as f32 * (seg_w + gap)).round();
                        if left + seg_w > width_dips - pad + 1.0 {
                            break;
                        }
                        let (ml, mr) = m(left, left + seg_w);
                        let (color, alpha) = if i < lit {
                            (accent, 0.95)
                        } else {
                            (ink.theme_ink(), if ink.is_dark { 0.14 } else { 0.10 })
                        };
                        ink.fill((ml, seg_top, mr, seg_top + seg_h), 1.5, color, alpha)?;
                    }
                }
                PeriodProgressChipMode::Both => {
                    let pct_w = ink.measure(percent, 12.5, true);
                    let (pl, pr) = m(pad, pad + pct_w + 1.0);
                    ink.text(percent, 12.5, true, 1, (pl, 0.0, pr, height_dips), fg, 0.98)?;
                    let dx = pad + pct_w + 7.0;
                    let avail_w = (width_dips - pad - dx).max(30.0);
                    let gap = 2.0_f32;
                    let seg_w = ((avail_w - gap * 9.0) / 10.0).clamp(3.0, 5.0).floor();
                    for i in 0..10 {
                        let left = (dx + i as f32 * (seg_w + gap)).round();
                        if left + seg_w > width_dips - pad + 1.0 {
                            break;
                        }
                        let (ml, mr) = m(left, left + seg_w);
                        let (color, alpha) = if i < lit {
                            (accent, 0.95)
                        } else {
                            (ink.theme_ink(), if ink.is_dark { 0.14 } else { 0.10 })
                        };
                        ink.fill((ml, seg_top, mr, seg_top + seg_h), 1.5, color, alpha)?;
                    }
                }
            }
        }
        Ok(())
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
        self.paint_system_pill_surface(
            pill,
            width_dips,
            height_dips,
            dpi,
            is_dark,
            |engine, w, h, paint| engine.draw_surface(w, h, |dc, _, _| paint(dc)),
        )
    }

    /// The body of [`Self::create_system_pill_surface`] over an arbitrary
    /// render target (the drag ghost paints it into a DIB).
    pub(crate) fn paint_system_pill_surface<R>(
        &self,
        pill: &SystemPill,
        width_dips: f32,
        height_dips: f32,
        dpi: f32,
        is_dark: bool,
        target: impl FnOnce(
            &DcompEngine,
            u32,
            u32,
            &mut dyn FnMut(&ID2D1RenderTarget) -> Result<()>,
        ) -> Result<R>,
    ) -> Result<R> {
        let w_px = surface_px(width_dips, dpi);
        let h_px = surface_px(height_dips, dpi);
        let flex = (width_dips - self.system_pill_width(pill)).max(0.0);
        self.draw_chip_to(target, w_px, h_px, |dc| unsafe {
            let prev = set_dpi_transform(dc, dpi);
            let ink = Ink::new(self, dc, (0.0, 0.0), is_dark)?;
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
pub(super) fn measure_text(engine: &DcompEngine, text: &str, size: f32, bold: bool) -> f32 {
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
            memory,
            gpu,
            temperature,
            ..
        } => {
            let mut w = PILL_PAD + measure(cpu_label, 11.0, false) + 4.0 + measure(cpu, 13.0, true);
            w += 8.0 + PILL_SPARK_W;
            if let Some((label, value)) = memory {
                w += 17.0 + measure(label, 11.0, false) + 4.0 + measure(value, 13.0, true);
            }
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
        SystemPill::Day {
            label,
            percent,
            mode,
            ..
        } => {
            let percent_width = || measure(percent, 12.5, true).max(measure("100%", 12.5, true));
            let progress_width = match mode {
                PeriodProgressChipMode::Both => percent_width() + 8.0 + 68.0,
                PeriodProgressChipMode::Bar => 68.0,
                PeriodProgressChipMode::Percent => percent_width(),
            };
            PILL_PAD * 2.0 + measure(label, 11.0, false) + 5.0 + progress_width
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
    let accent_fg = ink.accent_foreground();
    let cy = height * 0.5;
    let dir = opentaskbar_ui::direction::direction();
    let full = |l: f32, r: f32| -> Rect {
        let (ml, mr) = opentaskbar_ui::direction::mirror_span(dir, 0.0, width, l, r);
        (ml, 0.0, mr, height)
    };
    let flip = |r: Rect| -> Rect {
        let (ml, mr) = opentaskbar_ui::direction::mirror_span(dir, 0.0, width, r.0, r.2);
        (ml, r.1, mr, r.3)
    };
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
        let (sx, _) = opentaskbar_ui::direction::mirror_span(dir, 0.0, width, *x, *x);
        unsafe { ink.vline(sx, cy - 8.0, cy + 8.0, pal.border_rgb, 0.9)? };
        *x += 9.0;
        Ok(())
    };
    unsafe {
        match pill {
            SystemPill::Wireless(row) => {
                use opentaskbar_ui::chip_spec::WirelessChipState;
                let Some(WirelessRow {
                    glyph: device_glyph,
                    name,
                    percent,
                    state,
                    ..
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
                let pct_col = match state {
                    WirelessChipState::Charging => {
                        crate::dock::dcomp::chips::wireless_battery::emerald_rgb(ink.is_dark)
                    }
                    WirelessChipState::Low => {
                        crate::dock::dcomp::chips::wireless_battery::warning_text_rgb(
                            &pal,
                            ink.is_dark,
                        )
                    }
                    WirelessChipState::Critical => {
                        crate::dock::dcomp::chips::wireless_battery::danger_text_rgb(
                            &pal,
                            ink.is_dark,
                        )
                    }
                    _ => muted,
                };
                ink.glyph(device_glyph, full(x, x + 18.0), 15.0, fg, 0.92)?;
                x += 24.0;
                let cap = (
                    width - PILL_PAD - 25.0,
                    cy - 6.0,
                    width - PILL_PAD,
                    cy + 6.0,
                );
                ink.battery(
                    flip(cap),
                    if *state == WirelessChipState::Disconnected {
                        0
                    } else {
                        *percent
                    },
                    *state == WirelessChipState::Charging,
                )?;
                let pct = match state {
                    WirelessChipState::Disconnected => "—".to_owned(),
                    WirelessChipState::Sleeping => {
                        format!("~{}", crate::widgets::format_percent(*percent))
                    }
                    WirelessChipState::Low => {
                        format!("△ {}", crate::widgets::format_percent(*percent))
                    }
                    WirelessChipState::Critical => {
                        format!("! {}", crate::widgets::format_percent(*percent))
                    }
                    WirelessChipState::Charging => {
                        format!("⚡ {}", crate::widgets::format_percent(*percent))
                    }
                    WirelessChipState::Normal => crate::widgets::format_percent(*percent),
                };
                let pct_w = ink.measure(&pct, 12.0, true);
                let pct_l = cap.0 - 6.0 - pct_w;
                ink.text(&pct, 12.0, true, 1, full(pct_l, cap.0), pct_col, 0.98)?;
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
                ink.bar(
                    flip((x, cy - 3.0, x + bar_w, cy + 3.0)),
                    *used_ratio,
                    accent,
                )?;
                x += bar_w + 8.0;
                put(&mut x, capacity, 12.0, false, muted, 0.0)?;
            }
            SystemPill::Stats {
                cpu_label,
                cpu,
                history,
                memory,
                gpu,
                temperature,
            } => {
                put(&mut x, cpu_label, 11.0, false, muted, 4.0)?;
                put(&mut x, cpu, 13.0, true, fg, 8.0)?;
                ink.sparkline(
                    flip((x, cy - 9.0, x + PILL_SPARK_W, cy + 9.0)),
                    history,
                    accent,
                    0.0,
                )?;
                x += PILL_SPARK_W;
                if let Some((label, value)) = memory {
                    separator(&mut x)?;
                    put(&mut x, label, 11.0, false, muted, 4.0)?;
                    put(&mut x, value, 13.0, true, fg, 0.0)?;
                }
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
                    flip((spark_l, cy - 9.0, width - PILL_PAD, cy + 9.0)),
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
                ink.bar(
                    flip((x, cy - 3.0, bar_r, cy + 3.0)),
                    value as f32 / 100.0,
                    accent,
                )?;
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
                        (accent, 1.0, accent_fg)
                    } else {
                        (ink.theme_ink(), if ink.is_dark { 0.10 } else { 0.07 }, fg)
                    };
                    ink.fill(whole, 13.0, fill, alpha)?;
                    ink.vline(more.0, more.1 + 6.0, more.3 - 6.0, ink_c, 0.35)?;
                    ink.glyph(g, main, 14.0, ink_c, 0.98)?;
                    ink.glyph(
                        opentaskbar_ui::direction::glyph(glyph::CHEVRON_RIGHT),
                        more,
                        9.0,
                        ink_c,
                        0.95,
                    )?;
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
                        (accent, 1.0, accent_fg)
                    } else {
                        (ink.theme_ink(), if ink.is_dark { 0.10 } else { 0.07 }, fg)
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
                let color = if *focus { pal.danger } else { muted };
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
                mode,
            } => {
                let compact = height <= 42.0;
                let pad = if compact { 10.0 } else { PILL_PAD };
                let mut dx = pad;
                put(&mut dx, label, 11.0, false, muted, 5.0)?;
                if *mode != PeriodProgressChipMode::Bar {
                    put(&mut dx, percent, 12.5, true, fg, 8.0)?;
                }
                if *mode == PeriodProgressChipMode::Percent {
                    return Ok(());
                }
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
                        (ink.theme_ink(), if ink.is_dark { 0.14 } else { 0.10 })
                    };
                    let (ml, mr) =
                        opentaskbar_ui::direction::mirror_span(dir, 0.0, width, left, left + seg_w);
                    ink.fill((ml, seg_top, mr, seg_top + seg_h), 1.5, color, alpha)?;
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
    let rtl = opentaskbar_ui::direction::direction().is_rtl();
    let cy = (track.1 + track.3) * 0.5;
    let radius = 7.0;
    let usable = (track.2 - track.0 - radius * 2.0).max(1.0);
    let thumb_x = if rtl {
        track.2 - radius - usable * ratio
    } else {
        track.0 + radius + usable * ratio
    };
    let (fl, fr) = if rtl {
        (thumb_x, track.2)
    } else {
        (track.0, thumb_x)
    };
    unsafe {
        ink.bar((track.0, cy - 2.5, track.2, cy + 2.5), 0.0, color)?;
        ink.fill((fl, cy - 2.5, fr, cy + 2.5), 2.5, color, 0.95)?;
        let brush = ink.brush(color, 1.0);
        ink.dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: ink.point(thumb_x, cy),
                radiusX: radius,
                radiusY: radius,
            },
            brush,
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
    let dir = opentaskbar_ui::direction::direction();
    let radius = (track.3 - track.1) * 0.5;
    let pal = ink.pal;
    let fill = if ink.is_dark {
        pal.text_primary
    } else {
        pal.surface
    };
    let fill_rgba = opentaskbar_design::tokens::Rgba::from_rgb(fill.0, fill.1, fill.2);
    let glyph_fg = fill_rgba.best_foreground(None, 4.5);
    let glyph_c = (glyph_fg.r, glyph_fg.g, glyph_fg.b);
    unsafe {
        ink.fill(
            track,
            radius,
            ink.theme_ink(),
            if ink.is_dark { 0.16 } else { 0.10 },
        )?;
        let fill_w = (track.2 - track.0) * ratio;
        if fill_w >= 1.0 {
            let clamped = fill_w.max(radius * 2.0).min(track.2 - track.0);
            let (fl, fr) = if dir.is_rtl() {
                (track.2 - clamped, track.2)
            } else {
                (track.0, track.0 + clamped)
            };
            ink.fill((fl, track.1, fr, track.3), radius, fill, 1.0)?;
        }
        ink.outline(track, radius, pal.border_rgb, 0.9)?;
        let glyph_on_fill = ratio >= 0.14;
        let (gl, gr) = opentaskbar_ui::direction::mirror_span(
            dir,
            track.0,
            track.2,
            track.0 + 10.0,
            track.0 + 32.0,
        );
        ink.glyph(
            g,
            (gl, track.1, gr, track.3),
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
