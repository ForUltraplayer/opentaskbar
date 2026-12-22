//! Transparent edit chrome. Surfaces rasterize once per size/theme; frames
//! animate only compositor transforms, clips and opacity.
use super::*;
use dcomp::{color_rgba, rrect};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DASH_STYLE_DASH, D2D1_ELLIPSE, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::core::Result;
use windows_numerics::Vector2;

const DONE_CIRCLE: f32 = 32.0;
const HOVER_RADIUS: f32 = 10.0;
const SHADOW_BLUR: f32 = 8.0;

/// A rounded solid plate without per-size rasterization: a 1x1 surface scaled
/// to the target, inside a parent whose rounded clip shapes it.
struct Plate {
    clip_node: VisualNode,
    clip: IDCompositionRectangleClip,
    fill: VisualNode,
}

impl Plate {
    fn new(engine: &DcompEngine, parent: &VisualNode, rgba: (u8, u8, u8, f32)) -> Result<Self> {
        let clip_node = engine.create_node()?;
        let clip = engine.create_rect_clip()?;
        clip_node.set_clip(&clip);
        let fill = engine.create_node()?;
        fill.try_set_content(Some(&engine.create_rounded_rect_surface(1, 1, 0.0, rgba)?))?;
        clip_node.add_child(&fill);
        parent.add_child(&clip_node);
        Ok(Self {
            clip_node,
            clip,
            fill,
        })
    }

    fn place(&self, rect: Option<DipRect>, radius: f32, opacity: f32, dpi: f32) {
        let Some((l, t, r, b)) = rect.filter(|_| opacity > 0.0) else {
            self.fill.hide();
            return;
        };
        let px = |v: f32| (v * dpi).round();
        let (l, t, r, b) = (px(l), px(t), px(r), px(b));
        DcompEngine::update_rounded_clip_rect(&self.clip, l, t, r, b, radius * dpi, radius * dpi);
        self.clip_node.set_transform(1.0, 1.0, 0.0, 0.0);
        self.fill
            .set_rect_and_opacity((r - l).max(1.0), (b - t).max(1.0), l, t, opacity);
    }
}

pub(super) struct Visuals {
    pub(super) items: Vec<Item>,
    pub(super) done_rect: DipRect,
    pub(super) viewport: (DockAxis, f32, f32),
    well: VisualNode,
    well_size: (u32, u32),
    hover: Plate,
    placeholder: Plate,
    badge_layer: VisualNode,
    badge_clip: IDCompositionRectangleClip,
    badge: IDCompositionSurface,
    grip: IDCompositionSurface,
    done: VisualNode,
    done_sep: VisualNode,
}

pub(super) struct Item {
    badge: VisualNode,
    grip: VisualNode,
    pub(super) hit: Option<(ContentItem, DipRect)>,
    pub(super) removable_rect: Option<(RemovableItem, DipRect)>,
    pub(super) badge_hit: Option<(RemovableItem, Badge, String)>,
}

/// Drag lift shadows. They exist in both modes, rasterized once per size.
#[derive(Default)]
pub(in crate::dock) struct Shadows {
    ghost: Option<Shadow>,
    widget: Option<Shadow>,
}

struct Shadow {
    node: VisualNode,
    key: (u32, u32, bool),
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
                &rrect(
                    w * 0.28,
                    r - 0.75 * dpi,
                    w * 0.72,
                    h * 0.5 + 0.75 * dpi,
                    dpi,
                ),
                &ink,
            );
        }
        Ok(())
    })
}

/// Horizontal 6-dot drag grip (3×2) shown centered at the top inner edge of movable items.
fn grip_surface(
    engine: &DcompEngine,
    dpi: f32,
    palette: &design::Palette,
) -> Result<IDCompositionSurface> {
    let w = (16.0 * dpi).ceil() as u32;
    let h = (7.0 * dpi).ceil() as u32;
    engine.draw_surface(w, h, |dc, fw, fh| {
        let (r, g, b) = palette.text_primary;
        let dot_r = (1.05 * dpi).max(1.0);
        let cols = [fw * 0.22, fw * 0.50, fw * 0.78];
        let rows = [fh * 0.30, fh * 0.72];
        // SAFETY: draw_surface owns the active context and the brush is local.
        unsafe {
            let brush = dc.CreateSolidColorBrush(&color_rgba(r, g, b, 1.0), None)?;
            for &cx in &cols {
                for &cy in &rows {
                    let dot = D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: dot_r,
                        radiusY: dot_r,
                    };
                    dc.FillEllipse(&raw const dot, &brush);
                }
            }
        }
        Ok(())
    })
}

/// The single "editing" cue: a faint accent well with a dashed border over the content viewport.
fn well_surface(
    engine: &DcompEngine,
    size: (u32, u32),
    radius: f32,
    dpi: f32,
    palette: &design::Palette,
    glass: bool,
) -> Result<IDCompositionSurface> {
    let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
        dashStyle: D2D1_DASH_STYLE_DASH,
        ..Default::default()
    };
    // SAFETY: factory outlives the stroke style.
    let dashed = unsafe {
        windows::Win32::Graphics::Direct2D::ID2D1Factory::CreateStrokeStyle(
            &engine.d2d_factory,
            &raw const stroke_props,
            None,
        )?
    };
    engine.draw_surface(size.0, size.1, |dc, w, h| {
        let (fr, fg, fb) = palette.selected_fill;
        let (sr, sg, sb) = palette.selected_stroke;
        let inset = 0.5 * dpi;
        let radius = (radius * dpi - inset).clamp(0.0, w.min(h) * 0.5);
        let shape = rrect(inset, inset, w - inset, h - inset, radius);
        // SAFETY: draw_surface owns the active context and the brushes are local.
        unsafe {
            let fill = dc.CreateSolidColorBrush(
                &color_rgba(fr, fg, fb, if glass { 0.04 } else { 0.06 }),
                None,
            )?;
            let stroke = dc.CreateSolidColorBrush(&color_rgba(sr, sg, sb, 0.48), None)?;
            dc.FillRoundedRectangle(&raw const shape, &fill);
            dc.DrawRoundedRectangle(&raw const shape, &stroke, dpi, Some(&dashed));
        }
        Ok(())
    })
}

/// Soft rounded shadow: stacked insets approximate a Gaussian falloff.
fn shadow_surface(
    engine: &DcompEngine,
    size: (u32, u32),
    radius: f32,
    blur: f32,
    alpha: f32,
) -> Result<IDCompositionSurface> {
    const STEPS: u8 = 8;
    engine.draw_surface(size.0, size.1, |dc, w, h| {
        // SAFETY: draw_surface owns the active context and the brush is local.
        unsafe {
            let brush =
                dc.CreateSolidColorBrush(&color_rgba(0, 0, 0, alpha / f32::from(STEPS)), None)?;
            for step in 0..STEPS {
                let inset = blur * (f32::from(step) + 0.5) / f32::from(STEPS);
                let r = (radius + blur - inset).clamp(0.0, ((w.min(h)) * 0.5 - inset).max(0.0));
                dc.FillRoundedRectangle(&rrect(inset, inset, w - inset, h - inset, r), &brush);
            }
        }
        Ok(())
    })
}

fn done_surface(
    engine: &DcompEngine,
    dpi: f32,
    _layout: DoneLayout,
    _height: f32,
    palette: &design::Palette,
) -> Result<IDCompositionSurface> {
    let (w, h) = (DONE_CIRCLE, DONE_CIRCLE);
    let check_w = 14.0;
    engine.draw_surface(
        (w * dpi).ceil() as u32,
        (h * dpi).ceil() as u32,
        |dc, _, _| {
            let (red, green, blue) = palette.selected_fill;
            let (sr, sg, sb) = palette.selected_stroke;
            let (ir, ig, ib) = palette.selected_fg;
            // SAFETY: local objects and the drawing context are valid until EndDraw.
            unsafe {
                let bg = dc.CreateSolidColorBrush(&color_rgba(red, green, blue, 1.0), None)?;
                let stroke = dc.CreateSolidColorBrush(&color_rgba(sr, sg, sb, 1.0), None)?;
                let ink = dc.CreateSolidColorBrush(&color_rgba(ir, ig, ib, 1.0), None)?;
                let prev = dcomp::set_dpi_transform(dc, dpi);
                let shape = rrect(0.5, 0.5, w - 0.5, h - 0.5, h * 0.5 - 0.5);
                dc.FillRoundedRectangle(&raw const shape, &bg);
                dc.DrawRoundedRectangle(&raw const shape, &stroke, 1.0, None);
                // Vector check mark, crisp at every DPI.
                let x0 = (w - check_w) * 0.5;
                let mid = h * 0.5;
                let point = |x: f32, y: f32| Vector2 {
                    X: x0 + x * check_w,
                    Y: mid + (y - 0.5) * check_w * 0.75,
                };
                dc.DrawLine(point(0.0, 0.55), point(0.36, 0.92), &ink, 2.0, None);
                dc.DrawLine(point(0.36, 0.92), point(1.0, 0.1), &ink, 2.0, None);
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
            self.edit_under.remove_all_children();
            self.edit.shadows.widget = None;
        }
    }

    pub(in crate::dock) fn sync_edit_visuals(
        &mut self,
        cells: &[layout::PlacedCell],
        pill: DipRect,
        sm: &ScrollMetrics,
    ) {
        if self.edit.chrome.value <= 0.0 && self.edit.reserve.value <= 0.0 {
            return;
        }
        if let Err(error) = self.position_edit_visuals(cells, pill, sm) {
            self.clear_edit_visuals();
            opentaskbar_core::log::warn(format!("Could not create dock editing controls: {error}"));
        }
    }

    fn create_edit_visuals(&mut self, axis: DockAxis, pill_h: f32) -> Result<()> {
        let palette = design::active_palette(self.is_dark);
        let well = self.dcomp.create_node()?;
        self.edit_under.add_child(&well);
        let hover = Plate::new(
            &self.dcomp,
            &self.edit_under,
            (
                palette.hover.0,
                palette.hover.1,
                palette.hover.2,
                if self.is_dark { 0.55 } else { 0.70 },
            ),
        )?;
        let placeholder = Plate::new(
            &self.dcomp,
            &self.edit_under,
            (palette.accent.0, palette.accent.1, palette.accent.2, 0.10),
        )?;
        let badge_layer = self.dcomp.create_node()?;
        let badge_clip = self.dcomp.create_rect_clip()?;
        badge_layer.set_clip(&badge_clip);
        let done_sep = self.dcomp.create_node()?;
        let (r, g, b) = palette.sep_rgb;
        done_sep.try_set_content(Some(&self.dcomp.create_rounded_rect_surface(
            1,
            1,
            0.0,
            (r, g, b, 1.0),
        )?))?;
        let done = self.dcomp.create_node()?;
        let thickness = pill_h - 2.0 * layout::cell_inset_dips(pill_h);
        done.try_set_content(Some(&done_surface(
            &self.dcomp,
            self.dpi,
            self.edit.layout,
            thickness.min(28.0),
            &palette,
        )?))?;
        self.edit_root.add_child(&badge_layer);
        self.edit_root.add_child(&done_sep);
        self.edit_root.add_child(&done);
        self.edit.visuals = Some(Visuals {
            items: Vec::new(),
            done_rect: (0.0, 0.0, 0.0, 0.0),
            viewport: (axis, 0.0, 0.0),
            well,
            well_size: (0, 0),
            hover,
            placeholder,
            badge_layer,
            badge_clip,
            badge: badge_surface(&self.dcomp, self.dpi, &palette)?,
            grip: grip_surface(&self.dcomp, self.dpi, &palette)?,
            done,
            done_sep,
        });
        Ok(())
    }

    fn position_edit_visuals(
        &mut self,
        cells: &[layout::PlacedCell],
        pill: DipRect,
        sm: &ScrollMetrics,
    ) -> Result<()> {
        let dpi = self.dpi;
        let edge = effective_edge(&self.settings);
        let axis = layout::axis_for_edge(edge);
        let vertical = axis == DockAxis::Vertical;
        let (start, end) = axis.main_span(pill);
        let pill_span = (start, end);
        let rtl_horiz = layout::rtl_horizontal(axis);
        let (t, b) = axis.cross_span(pill);
        if self.edit.visuals.is_none() {
            self.create_edit_visuals(axis, b - t)?;
        }
        let p = self.edit.chrome.unit();
        let reserve = self.edit.reserve.unit();
        let inward = layout::bounce_direction(edge);
        let (win_w, win_h) = self.window_dips_for_layout();
        let headroom = if inward < 0.0 {
            t
        } else {
            (if vertical { win_w } else { win_h }) - b
        };
        let overhang = headroom.clamp(0.0, 8.0);
        let glass = dcomp::ChipChrome::for_dock(&self.settings) == dcomp::ChipChrome::Glass;
        let palette = design::active_palette(self.is_dark);
        let radius = self.pill_radius_dips;
        let any_drag = self.drag_in_motion();
        let source = self
            .content_order_drag
            .as_ref()
            .filter(|_| any_drag)
            .map(|drag| drag.source);
        let hovered = self.edit.hovered.filter(|_| !any_drag && p >= 1.0);
        let hovered_removable = self
            .edit
            .hovered_removable
            .as_ref()
            .filter(|_| !any_drag && p >= 1.0)
            .cloned();
        let removal = self.edit.removal.clone();
        let base_cell = self.size_profile().cell;
        let shell_cross_start = t + (b - t - base_cell) * 0.5;
        let cell_inset = layout::cell_inset_dips(b - t);
        let shell_slots: Vec<(usize, RemovableItem, DipRect, String)> = {
            let extra_base =
                self.slots.len() + self.stack_visuals.len() + self.widget_visuals.len() + 1;
            let mut extra = Vec::with_capacity(ShellButton::ALL.len() + 1);
            for kind in ShellButton::ALL {
                if !is_shell_button_visible(&self.settings, kind) {
                    continue;
                }
                let main_start = self.shell_center_x_in(kind, sm) - base_cell * 0.5;
                let rect = axis.rect(
                    main_start,
                    shell_cross_start.max(t + 2.0),
                    main_start + base_cell,
                    (shell_cross_start + base_cell).min(b - 2.0),
                );
                extra.push((
                    extra_base + kind.index(),
                    RemovableItem::Shell(kind),
                    rect,
                    kind.label(),
                ));
            }
            if self.settings.show_recycle_bin {
                let rect = axis.rect(
                    sm.right_anchor_x - base_cell,
                    (t + cell_inset).max(t + 2.0),
                    sm.right_anchor_x,
                    (b - cell_inset).min(b - 2.0),
                );
                extra.push((
                    extra_base + ShellButton::ALL.len(),
                    RemovableItem::RecycleBin,
                    rect,
                    loc::t(loc::Key::RecycleBin).to_owned(),
                ));
            }
            extra
        };
        let _ = self.edit.layout;
        let viewport_end = end - self.edit.reserve_dips();
        let Some(v) = self.edit.visuals.as_mut() else {
            return Ok(());
        };
        let px = |value: f32| (value * dpi).round();

        // Well over the viewport; its size does not change while Done grows.
        let well = axis.phys_rect(pill_span, axis.rect(start, t, viewport_end, b));
        let size = (
            px(well.2 - well.0).max(1.0) as u32,
            px(well.3 - well.1).max(1.0) as u32,
        );
        if v.well_size != size {
            v.well.try_set_content(Some(&well_surface(
                &self.dcomp,
                size,
                radius,
                dpi,
                &palette,
                glass,
            )?))?;
            v.well_size = size;
        }
        v.well
            .set_rect_and_opacity(1.0, 1.0, px(well.0), px(well.1), p);

        // Icon-only circular Done button after the viewport, sliding in as the pill grows.
        let (done_main, done_cross) = (DONE_CIRCLE, DONE_CIRCLE);
        let mid = (t + b) * 0.5;
        let slide = 10.0 * (1.0 - reserve);
        let sep = axis.phys_rect(
            pill_span,
            axis.rect(
                viewport_end + 8.0 + slide,
                mid - (b - t) * 0.3,
                viewport_end + 9.0 + slide,
                mid + (b - t) * 0.3,
            ),
        );
        v.done_sep.set_rect_and_opacity(
            px(sep.2 - sep.0).max(1.0),
            px(sep.3 - sep.1).max(1.0),
            px(sep.0),
            px(sep.1),
            reserve,
        );
        let lead = 12.0;
        let done = axis.phys_rect(
            pill_span,
            axis.rect(
                viewport_end + lead + slide,
                mid - done_cross * 0.5,
                viewport_end + lead + slide + done_main,
                mid + done_cross * 0.5,
            ),
        );
        v.done_rect = done;
        let done_opacity = match self.edit.pressed.as_ref().map(|press| &press.control) {
            Some(Control::Done) => 1.0,
            _ if self.edit.hovered_control == Some(Control::Done) => 1.0,
            _ => 0.88,
        };
        let done_scale =
            if self.edit.pressed.as_ref().map(|press| &press.control) == Some(&Control::Done) {
                0.95
            } else {
                1.0
            };
        let (done_w, done_h) = (done.2 - done.0, done.3 - done.1);
        v.done.set_rect_and_opacity(
            done_scale,
            done_scale,
            px(done.0 + done_w * (1.0 - done_scale) * 0.5),
            px(done.1 + done_h * (1.0 - done_scale) * 0.5),
            reserve * done_opacity,
        );

        // Badges overhang the inward side, so their clip extends past the pill.
        let (left_inset, right_inset) =
            scroll_chevron_insets(sm.can_scroll_left, sm.can_scroll_right);
        v.viewport = (axis, sm.vp_left + left_inset, sm.vp_right - right_inset);
        let (cross_lo, cross_hi) = if inward < 0.0 {
            (t - overhang, b)
        } else {
            (t, b + overhang)
        };
        let clip_span = axis.phys_main_span(pill_span, v.viewport.1, v.viewport.2);
        let clip = axis.rect(clip_span.0, cross_lo, clip_span.1, cross_hi);
        DcompEngine::update_clip_rect(
            &v.badge_clip,
            px(clip.0),
            px(clip.1),
            px(clip.2),
            px(clip.3),
        );
        v.badge_layer.set_opacity(if any_drag { 0.0 } else { 1.0 });

        for item in &mut v.items {
            item.hit = None;
            item.removable_rect = None;
            item.badge_hit = None;
        }
        // A damped overshoot on the chrome spring pops the badges in.
        let badge_scale = 1.0 + 2.5 * (p - 1.0).powi(3) + 1.5 * (p - 1.0).powi(2);
        let mut hover_rect = None;
        let mut placeholder_rect = None;
        for cell in cells {
            let (slot, removable, slide) = match cell.item {
                ContentItem::App(i) if !self.slots[i].is_exiting() => {
                    let rem = app_slot_removable(&self.slots[i], i)
                        .map(|target| (target, self.slots[i].label.clone()));
                    (i, rem, self.slots[i].slide_x)
                }
                ContentItem::Stack(i) => {
                    let stack = &self.stack_visuals[i];
                    (
                        self.slots.len() + i,
                        Some((
                            RemovableItem::Stack {
                                path: stack.path.clone(),
                            },
                            stack.label.clone(),
                        )),
                        stack.slide_x,
                    )
                }
                ContentItem::Widget(i) => {
                    let w = &self.widget_visuals[i];
                    (
                        self.slots.len() + self.stack_visuals.len() + i,
                        Some((
                            RemovableItem::Widget(w.id.clone()),
                            widget_accessible_name(w.id.as_str()),
                        )),
                        w.slide_x,
                    )
                }
                ContentItem::Tray => (
                    self.slots.len() + self.stack_visuals.len() + self.widget_visuals.len(),
                    Some((RemovableItem::Tray, loc::t(loc::Key::TrayApps).to_owned())),
                    self.edit.tray_slide,
                ),
                _ => continue,
            };
            let (l, r) = axis.main_span(cell.rect);
            let (top, bottom) = axis.cross_span(cell.rect);
            let rect = axis.phys_rect(
                pill_span,
                axis.rect(l + slide, top.max(t + 2.0), r + slide, bottom.min(b - 2.0)),
            );
            if source == Some(cell.item) {
                placeholder_rect = Some(rect);
            }
            if r + slide < sm.vp_left || l + slide > sm.vp_right || r - l < 12.0 {
                continue;
            }
            while slot >= v.items.len() {
                let badge = self.dcomp.create_node()?;
                badge.try_set_content(Some(&v.badge))?;
                v.badge_layer.add_child(&badge);
                let grip = self.dcomp.create_node()?;
                grip.try_set_content(Some(&v.grip))?;
                v.badge_layer.add_child(&grip);
                v.items.push(Item {
                    badge,
                    grip,
                    hit: None,
                    removable_rect: None,
                    badge_hit: None,
                });
            }
            let item = &mut v.items[slot];
            item.hit = Some((cell.item, rect));
            if hovered == Some(cell.item) {
                hover_rect = Some(rect);
            }
            // Show the 6-dot drag grip on movable items (widgets, apps, stacks).
            let show_grip = source != Some(cell.item)
                && matches!(
                    cell.item,
                    ContentItem::Widget(_) | ContentItem::App(_) | ContentItem::Stack(_)
                );
            if show_grip {
                let (m0, m1) = axis.main_span(rect);
                let (c0, _) = axis.cross_span(rect);
                let grip_main = (m0 + m1) * 0.5 - 8.0;
                let grip_cross = c0 + 1.5;
                let (gx, gy) = axis.point(grip_main, grip_cross);
                let grip_alpha = p * if hovered == Some(cell.item) {
                    0.95
                } else {
                    0.65
                };
                item.grip
                    .set_rect_and_opacity(1.0, 1.0, px(gx), px(gy), grip_alpha);
            } else {
                item.grip.hide();
            }
            let Some((target, label)) = removable.filter(|_| source != Some(cell.item)) else {
                continue;
            };
            item.removable_rect = Some((target.clone(), rect));
            let badge = Badge::new_for_dir(rect, edge, overhang, badge_scale, dpi, rtl_horiz);
            if badge.hover_only && hovered_removable.as_ref() != Some(&target) {
                continue;
            }
            let alpha = removal
                .as_ref()
                .filter(|r| r.item == target)
                .map_or(p, |r| p * (1.0 - r.progress));
            let scale = badge.radius * 2.0 * dpi / (2.0 * BADGE_RADIUS * dpi).ceil();
            item.badge.set_rect_and_opacity(
                scale,
                scale,
                (badge.x - badge.radius) * dpi,
                (badge.y - badge.radius) * dpi,
                alpha,
            );
            item.badge_hit = Some((target, badge, label));
        }
        // System shell buttons (Start, Search, Task View) and Recycle Bin.
        for (slot, target, rect, label) in shell_slots {
            let (l, r) = axis.main_span(rect);
            if r < sm.vp_left || l > sm.vp_right || r - l < 12.0 {
                continue;
            }
            let rect = axis.phys_rect(pill_span, rect);
            while slot >= v.items.len() {
                let badge = self.dcomp.create_node()?;
                badge.try_set_content(Some(&v.badge))?;
                v.badge_layer.add_child(&badge);
                let grip = self.dcomp.create_node()?;
                grip.try_set_content(Some(&v.grip))?;
                v.badge_layer.add_child(&grip);
                v.items.push(Item {
                    badge,
                    grip,
                    hit: None,
                    removable_rect: None,
                    badge_hit: None,
                });
            }
            let item = &mut v.items[slot];
            item.grip.hide();
            item.removable_rect = Some((target.clone(), rect));
            let badge = Badge::new_for_dir(rect, edge, overhang, badge_scale, dpi, rtl_horiz);
            if badge.hover_only && hovered_removable.as_ref() != Some(&target) {
                continue;
            }
            let alpha = removal
                .as_ref()
                .filter(|r| r.item == target)
                .map_or(p, |r| p * (1.0 - r.progress));
            let scale = badge.radius * 2.0 * dpi / (2.0 * BADGE_RADIUS * dpi).ceil();
            item.badge.set_rect_and_opacity(
                scale,
                scale,
                (badge.x - badge.radius) * dpi,
                (badge.y - badge.radius) * dpi,
                alpha,
            );
            item.badge_hit = Some((target, badge, label));
        }
        for item in &v.items {
            if item.badge_hit.is_none() {
                item.badge.hide();
            }
            if item.hit.is_none() {
                item.grip.hide();
            }
        }
        let corner = HOVER_RADIUS * layout::small_dock_factor(b - t);
        v.hover.place(hover_rect, corner, p, dpi);
        v.placeholder.place(placeholder_rect, corner, p, dpi);
        Ok(())
    }

    /// Lift shadows under the app ghost and a lifted widget, in every mode.
    /// Each rect comes with its lift (`0.0..=1.0`), which fades the shadow in
    /// on grab and out as the item lands, on the compositor opacity only.
    pub(in crate::dock) fn sync_drag_shadows(
        &mut self,
        ghost: Option<(DipRect, f32)>,
        widget: Option<(DipRect, f32)>,
    ) {
        let edge = effective_edge(&self.settings);
        let away = -layout::bounce_direction(edge) * 2.0;
        let axis = layout::axis_for_edge(edge);
        let widget = widget.map(|(rect, lift)| {
            let (l, r) = axis.main_span(rect);
            let (t, b) = axis.cross_span(rect);
            (axis.rect(l, t + away, r, b + away), lift)
        });
        let ghost = ghost.map(|((l, _, r, b), lift)| {
            let w = r - l;
            ((l + w * 0.18, b - 4.0, r - w * 0.18, b + 4.0), lift)
        });
        let alpha = if self.is_dark { 0.28 } else { 0.18 };
        let results = [
            (ghost, 4.0, true, alpha + 0.06),
            (widget, SHADOW_BLUR, false, alpha),
        ]
        .map(|(rect, blur, is_ghost, alpha)| self.place_shadow(rect, blur, is_ghost, alpha));
        for result in results {
            if let Err(error) = result {
                opentaskbar_core::log::warn(format!("Could not draw dock drag shadow: {error}"));
            }
        }
    }

    fn place_shadow(
        &mut self,
        rect: Option<(DipRect, f32)>,
        blur: f32,
        ghost: bool,
        alpha: f32,
    ) -> Result<()> {
        let dpi = self.dpi;
        let slot = if ghost {
            &mut self.edit.shadows.ghost
        } else {
            &mut self.edit.shadows.widget
        };
        let Some(((l, t, r, b), lift)) = rect else {
            if let Some(shadow) = slot {
                shadow.node.hide();
            }
            return Ok(());
        };
        let key = (
            ((r - l + 2.0 * blur) * dpi).ceil() as u32,
            ((b - t + 2.0 * blur) * dpi).ceil() as u32,
            self.is_dark,
        );
        if slot.is_none() {
            let node = self.dcomp.create_node()?;
            if ghost {
                self.edit_shadow.add_child(&node);
            } else {
                self.edit_under.add_child(&node);
            }
            *slot = Some(Shadow {
                node,
                key: (0, 0, false),
            });
        }
        let Some(shadow) = slot.as_mut() else {
            return Ok(());
        };
        if shadow.key != key {
            let radius = if ghost {
                (b - t) * 0.5
            } else {
                dcomp::preview_chip_radius((b - t).min(r - l))
            };
            shadow.node.try_set_content(Some(&shadow_surface(
                &self.dcomp,
                (key.0, key.1),
                radius * dpi,
                blur * dpi,
                alpha,
            )?))?;
            shadow.key = key;
        }
        // Sub-pixel like the item it sits under, so the two never drift apart.
        shadow.node.set_rect_and_opacity(
            1.0,
            1.0,
            (l - blur) * dpi,
            (t - blur) * dpi,
            lift.clamp(0.0, 1.0),
        );
        Ok(())
    }
}
