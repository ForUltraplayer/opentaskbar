//! Transparent edit chrome. Rasterize once per size/theme, then animate only
//! compositor transforms and opacity, independent of the dock's glass backend.
use super::*;
use dcomp::{color_rgba, rrect};
use windows::Win32::Graphics::Direct2D::{D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;
use windows::core::Result;
use windows_numerics::Vector2;

pub(super) fn done_span(vertical: bool) -> f32 {
    if vertical { 50.0 } else { 112.0 }
}

pub(super) struct Visuals {
    pub(super) items: Vec<Item>,
    pub(super) done_rect: DipRect,
    pub(super) viewport: (DockAxis, f32, f32),
    done: VisualNode,
    badge: IDCompositionSurface,
    strip: VisualNode,
}

pub(super) struct Item {
    frame: VisualNode,
    badge: VisualNode,
    size: (u32, u32),
    pub(super) hit: Option<(ContentItem, DipRect)>,
    pub(super) badge_hit: Option<(&'static str, Badge)>,
}

fn badge_surface(
    engine: &DcompEngine,
    dpi: f32,
    palette: &design::Palette,
) -> Result<IDCompositionSurface> {
    let size = (2.0 * BADGE_RADIUS * dpi).ceil() as u32;
    engine.draw_surface(size, size, |dc, w, h| {
        let r = w * 0.5;
        let (red, green, blue) = palette.danger;
        // SAFETY: draw_surface owns the active context and the brushes are local.
        unsafe {
            let fill = dc.CreateSolidColorBrush(&color_rgba(red, green, blue, 1.0), None)?;
            let ink = dc.CreateSolidColorBrush(&color_rgba(255, 255, 255, 1.0), None)?;
            let circle = D2D1_ELLIPSE {
                point: Vector2 { X: r, Y: r },
                radiusX: r - dpi * 0.5,
                radiusY: r - dpi * 0.5,
            };
            dc.FillEllipse(&raw const circle, &fill);
            dc.DrawEllipse(&raw const circle, &ink, dpi, None);
            dc.FillRoundedRectangle(
                &rrect(w * 0.26, r - dpi, w * 0.74, h * 0.5 + dpi, dpi),
                &ink,
            );
        }
        Ok(())
    })
}

fn frame_surface(
    engine: &DcompEngine,
    size: (u32, u32),
    dpi: f32,
    palette: &design::Palette,
) -> Result<IDCompositionSurface> {
    engine.draw_surface(size.0, size.1, |dc, w, h| {
        let (red, green, blue) = palette.text_primary;
        let (a, b, c) = palette.elevated;
        let inset = 0.75 * dpi;
        let radius = (10.0 * dpi).min(w.min(h) * 0.35);
        // SAFETY: draw_surface owns the active context and the brushes are local.
        unsafe {
            let stroke = dc.CreateSolidColorBrush(&color_rgba(red, green, blue, 0.55), None)?;
            dc.DrawRoundedRectangle(
                &rrect(inset, inset, w - inset, h - inset, radius),
                &stroke,
                dpi,
                None,
            );
            let bg = dc.CreateSolidColorBrush(&color_rgba(a, b, c, 0.92), None)?;
            let ink = dc.CreateSolidColorBrush(&color_rgba(red, green, blue, 0.95), None)?;
            let cx = w - 8.0 * dpi;
            let cy = h * 0.5;
            dc.FillRoundedRectangle(
                &rrect(
                    cx - 6.0 * dpi,
                    cy - 9.0 * dpi,
                    cx + 6.0 * dpi,
                    cy + 9.0 * dpi,
                    5.0 * dpi,
                ),
                &bg,
            );
            for col in [-2.0, 2.0] {
                for row in [-4.5, 0.0, 4.5] {
                    let dot = D2D1_ELLIPSE {
                        point: Vector2 {
                            X: cx + col * dpi,
                            Y: cy + row * dpi,
                        },
                        radiusX: 1.25 * dpi,
                        radiusY: 1.25 * dpi,
                    };
                    dc.FillEllipse(&raw const dot, &ink);
                }
            }
        }
        Ok(())
    })
}

fn done_surface(
    engine: &DcompEngine,
    dpi: f32,
    vertical: bool,
    palette: &design::Palette,
) -> Result<IDCompositionSurface> {
    let label = loc::t("StickyNoteDone");
    let (w, h) = if vertical {
        (42.0, 38.0)
    } else {
        (100.0, 30.0)
    };
    let text = if vertical {
        format!("✓\n{label}")
    } else {
        format!("✓  {label}")
    };
    let format =
        engine.fitted_text_format(&text, &[13.0, 12.0, 11.0, 10.0, 9.0, 8.0], 0, w - 6.0)?;
    let utf16: Vec<_> = text.encode_utf16().collect();
    engine.draw_surface(
        (w * dpi).ceil() as u32,
        (h * dpi).ceil() as u32,
        |dc, _, _| {
            let (red, green, blue) = palette.selected_fill;
            let (a, b, c) = palette.selected_fg;
            // SAFETY: local objects and the drawing context are valid until EndDraw.
            unsafe {
                let bg = dc.CreateSolidColorBrush(&color_rgba(red, green, blue, 1.0), None)?;
                let ink = dc.CreateSolidColorBrush(&color_rgba(a, b, c, 1.0), None)?;
                let prev = dcomp::set_dpi_transform(dc, dpi);
                let shape = rrect(0.0, 0.0, w, h, h * 0.5);
                dc.FillRoundedRectangle(&raw const shape, &bg);
                dc.DrawText(
                    &utf16,
                    &format,
                    &raw const shape.rect,
                    &ink,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                dc.SetTransform(&raw const prev);
            }
            Ok(())
        },
    )
}

impl DockState {
    pub(in crate::dock) fn clear_edit_visuals(&mut self) {
        if self.edit.visuals.take().is_some() {
            self.edit_root.remove_all_children();
        }
    }

    pub(in crate::dock) fn sync_edit_visuals(
        &mut self,
        cells: &[ContentCell],
        pill: DipRect,
        sm: &ScrollMetrics,
    ) {
        if self.edit.progress <= 0.0 {
            return;
        }
        if let Err(error) = self.position_edit_visuals(cells, pill, sm) {
            self.clear_edit_visuals();
            opentaskbar_core::log::warn(format!("Could not create dock editing controls: {error}"));
        }
    }

    fn position_edit_visuals(
        &mut self,
        cells: &[ContentCell],
        pill: DipRect,
        sm: &ScrollMetrics,
    ) -> Result<()> {
        let dpi = self.dpi;
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let vertical = axis == DockAxis::Vertical;
        let palette = design::active_palette(self.is_dark);
        if self.edit.visuals.is_none() {
            let strip = self.dcomp.create_node()?;
            strip.set_clip(&self.scroll_clip);
            let done = self.dcomp.create_node()?;
            done.try_set_content(Some(&done_surface(&self.dcomp, dpi, vertical, &palette)?))?;
            let badge = badge_surface(&self.dcomp, dpi, &palette)?;
            self.edit_root.add_child(&strip);
            self.edit_root.add_child(&done);
            self.edit.visuals = Some(Visuals {
                strip,
                done,
                done_rect: pill,
                viewport: (axis, sm.vp_left, sm.vp_right),
                badge,
                items: Vec::new(),
            });
        }
        let p = self.edit.progress;
        let (_, end) = axis.main_span(pill);
        let (t, b) = axis.cross_span(pill);
        let mid = (t + b) * 0.5;
        let (width, height) = if vertical {
            (42.0, 38.0)
        } else {
            (100.0, 30.0)
        };
        let (x, y) = axis.point(
            end - done_span(vertical) + 6.0 + 10.0 * (1.0 - p),
            mid - if vertical { width } else { height } * 0.5,
        );
        let Some(v) = self.edit.visuals.as_mut() else {
            return Ok(());
        };
        let (left_inset, right_inset) =
            scroll_chevron_insets(sm.can_scroll_left, sm.can_scroll_right);
        v.viewport = (axis, sm.vp_left + left_inset, sm.vp_right - right_inset);
        v.done_rect = (x, y, x + width, y + height);
        v.done
            .set_rect_and_opacity(1.0, 1.0, (x * dpi).round(), (y * dpi).round(), p);
        for item in &mut v.items {
            item.hit = None;
            item.badge_hit = None;
        }
        // Use the eased transition as the input to a damped overshoot.
        let badge_scale = 1.0 + 2.5 * (p - 1.0).powi(3) + 1.5 * (p - 1.0).powi(2);
        for cell in cells {
            let (slot, id, slide) = match cell.item {
                ContentItem::App(i) if !self.slots[i].is_exiting() => {
                    (i, None, self.slots[i].slide_x)
                }
                ContentItem::Stack(i) => {
                    (self.slots.len() + i, None, self.stack_visuals[i].slide_x)
                }
                ContentItem::Widget(i) => {
                    let w = &self.widget_visuals[i];
                    (
                        self.slots.len() + self.stack_visuals.len() + i,
                        Some(w.id),
                        w.slide_x,
                    )
                }
                ContentItem::Tray => (
                    self.slots.len() + self.stack_visuals.len() + self.widget_visuals.len(),
                    None,
                    self.edit.tray_slide,
                ),
                _ => continue,
            };
            let (l, r) = axis.main_span(cell.rect);
            let (top, bottom) = axis.cross_span(cell.rect);
            let top = top.max(t + 3.0);
            let bottom = bottom.min(b - 3.0);
            let mut rect = axis.rect(l + slide, top, r + slide, bottom);
            let drag_center = match cell.item {
                ContentItem::App(i) => self
                    .drag
                    .filter(|d| d.active && d.idx == i)
                    .map(|d| d.current_x - d.grab_offset_x),
                ContentItem::Stack(i) => self
                    .stack_drag
                    .filter(|d| d.active && d.from_index == i)
                    .map(|d| d.current_x - d.grab_offset_x),
                ContentItem::Tray => self
                    .tray_drag
                    .filter(|d| d.active)
                    .map(|d| d.current_x - d.grab_offset_x),
                _ => None,
            };
            let mut dragging = drag_center.is_some();
            if let Some(center) = drag_center {
                let half = (r - l) * 0.5;
                rect = axis.rect(center - half, top - 2.0, center + half, bottom - 2.0);
            } else if let ContentItem::Widget(i) = cell.item
                && let Some(drag) = self.widget_drag.filter(|d| d.active && d.from_index == i)
            {
                rect = dragged_widget_rect(axis, rect, drag, sm, true);
                dragging = true;
            }
            let (left, right) = axis.main_span(rect);
            if right < sm.vp_left || left > sm.vp_right || right - left < 12.0 {
                continue;
            }
            while slot >= v.items.len() {
                let frame = self.dcomp.create_node()?;
                let badge = self.dcomp.create_node()?;
                badge.try_set_content(Some(&v.badge))?;
                v.strip.add_child(&frame);
                v.strip.add_child(&badge);
                v.items.push(Item {
                    frame,
                    badge,
                    size: (0, 0),
                    hit: None,
                    badge_hit: None,
                });
            }
            let item = &mut v.items[slot];
            item.hit = Some((cell.item, rect));
            let size = (
                ((rect.2 - rect.0) * dpi).round() as u32,
                ((rect.3 - rect.1) * dpi).round() as u32,
            );
            if item.size != size {
                item.frame.try_set_content(Some(&frame_surface(
                    &self.dcomp,
                    size,
                    dpi,
                    &palette,
                )?))?;
                item.size = size;
            }
            let alpha = self
                .edit
                .removal
                .filter(|r| Some(r.id) == id)
                .map_or(p, |r| p * (1.0 - r.progress));
            item.frame.set_rect_and_opacity(
                1.0,
                1.0,
                (rect.0 * dpi).round(),
                (rect.1 * dpi).round(),
                if dragging { alpha } else { alpha * 0.84 },
            );
            if let Some(id) = id
                && !dragging
            {
                let badge = Badge::new(rect, badge_scale, dpi);
                let scale = badge.radius * 2.0 * dpi / (2.0 * BADGE_RADIUS * dpi).ceil();
                item.badge.set_rect_and_opacity(
                    scale,
                    scale,
                    (badge.x - badge.radius) * dpi,
                    (badge.y - badge.radius) * dpi,
                    alpha,
                );
                item.badge_hit = Some((id, badge));
            }
        }
        for item in &v.items {
            if item.hit.is_none() {
                item.frame.hide();
            }
            if item.badge_hit.is_none() {
                item.badge.hide();
            }
        }
        Ok(())
    }
}
