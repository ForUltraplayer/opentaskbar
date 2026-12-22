use crate::dock::*;

impl DockState {
    pub(crate) fn update_tray_pin_visuals(&mut self, tray: DipRect, pill: DipRect) {
        let base = self.size_profile().cell;
        let cell = tray_pin_cell(base);
        let dpi = self.dpi;
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let (pill_cross_start, pill_cross_end) = axis.cross_span(pill);
        let pill_cross_center = (pill_cross_start + pill_cross_end) * 0.5;
        let edge = effective_edge(&self.settings);
        let (tray_rem_scale, tray_rem_opacity) =
            self.edit.tray_removal_pose().unwrap_or((1.0, 1.0));
        // Never walk past the pinned list: a reload that removed a pin should
        // already have rebuilt (pruned) the visuals, but clamp defensively so a
        // stale count can never panic here; excess visuals are hidden below.
        let count = self
            .tray_pin_visuals
            .len()
            .min(self.settings.user_pinned_background_apps.len());
        for index in 0..count {
            let Some(path) = self.active_tray_pins.get(index) else {
                break;
            };
            // Cache the live surface key on the pin itself: building it here was
            // one `String` per pin per frame, and pins change far less often.
            {
                let visual = &mut self.tray_pin_visuals[index];
                if visual.source != *path {
                    visual.source.clear();
                    visual.source.push_str(path);
                    tray::live_pin_surface_key_into(path, &mut visual.live_key);
                }
            }
            let live_key = self.tray_pin_visuals[index].live_key.as_str();
            let loaded = self
                .icon_surfaces
                .get(live_key)
                .or_else(|| self.icon_surfaces.get(path));
            let has_icon = loaded.is_some();
            let surface_gen = loaded.map_or(0, |entry| entry.generation);
            let tray_icon_px =
                loaded.map_or(icon_cache::ICON_PX as f32, |entry| entry.surface_px as f32);
            if self.tray_pin_visuals[index].source != *path
                || self.tray_pin_visuals[index].has_icon != has_icon
                || self.tray_pin_visuals[index].bound_surface_gen != surface_gen
            {
                let path = path.clone();
                let (mut surface, backdrop) = match loaded {
                    Some(entry) => (Some(entry.surface.clone()), entry.backdrop.clone()),
                    None => (None, None),
                };
                let label = self
                    .tray_live_labels
                    .get(&path)
                    .cloned()
                    .unwrap_or_else(|| tray::friendly_name(&path));
                if surface.is_none() {
                    surface = self.fallback_surface_for(&label);
                }
                let visual = &mut self.tray_pin_visuals[index];
                Self::bind_icon_group(
                    &visual.glyph,
                    &visual.backdrop,
                    surface.as_ref(),
                    backdrop.as_ref(),
                );
                visual.source = path;
                visual.has_icon = has_icon;
                visual.bound_surface_gen = surface_gen;
                visual.label = label;
            }
            let Some(path) = self.active_tray_pins.get(index) else {
                break;
            };
            let pressed = self.pressed_tray_pin.as_deref() == Some(path);
            if let Some(label) = self.tray_live_labels.get(path) {
                self.tray_pin_visuals[index].label.clone_from(label);
            }
            let visual = &self.tray_pin_visuals[index];
            let pin_rect = axis.phys_rect(
                axis.main_span(pill),
                tray_pin_rect_for_axis(axis, tray, cell, self.widget_gap(), count, index),
            );
            let (main_start, main_end) = axis.main_span(pin_rect);
            let main_center = (main_start + main_end) * 0.5;
            let cross_center = if axis == layout::DockAxis::Vertical {
                pill_cross_center
            } else {
                (pin_rect.1 + pin_rect.3) * 0.5
            };
            let press_dip = (1.0 - self.tray_pin_visuals[index].press_scale) * 8.0;
            let cross_shift = if axis == layout::DockAxis::Vertical {
                -layout::bounce_direction(edge) * press_dip
            } else {
                press_dip
            };
            let bg_main_size = (cell - 4.0).max(1.0);
            let bg_cross_size = if axis == layout::DockAxis::Vertical {
                bg_main_size
            } else {
                base * 0.78
            };
            let (bg_x, bg_y) = axis.point(
                main_center - bg_main_size * 0.5,
                cross_center - bg_cross_size * 0.5 + cross_shift,
            );
            if tray_rem_opacity < 1.0 {
                visual.bg.hide();
            } else if pressed || self.hovered_tray_pin == Some(index) {
                visual.bg.set_content(Some(if pressed {
                    &self.shell_bg_press
                } else {
                    &self.shell_bg_hover
                }));
                let (scale_x, scale_y) = if axis == layout::DockAxis::Vertical {
                    ((cell - 4.0) / base, (cell - 4.0) / base)
                } else {
                    ((cell - 4.0) / base, 0.78)
                };
                visual
                    .bg
                    .set_transform(scale_x, scale_y, bg_x * dpi, bg_y * dpi);
            } else {
                visual.bg.hide();
            }
            let dim = base * 0.64 * visual.hover_scale * visual.press_scale * tray_rem_scale;
            let scale = dim * dpi / tray_icon_px;
            let (icon_x, icon_y) = axis.point(
                main_center - dim * 0.5,
                cross_center - dim * 0.5 + cross_shift,
            );
            visual.icon.set_rect_and_opacity(
                scale,
                scale,
                icon_x * dpi,
                icon_y * dpi,
                tray_rem_opacity,
            );
        }
        for visual in self.tray_pin_visuals.iter().skip(count) {
            visual.bg.hide();
            visual.icon.hide();
        }
    }

    /// Draws every folder stack: hover/press backdrop inside the pill and the
    /// native folder icon scaled from the bottom baseline (`ICON_PX` surfaces).
    pub(crate) fn update_stack_visuals(
        &mut self,
        rects: &[DipRect],
        pill: DipRect,
        pill_h: f32,
        icon_size: f32,
    ) {
        let dpi = self.dpi;
        if !self.stack_visuals.is_empty() {
            self.ensure_folder_fallback_surface();
        }
        let edge = effective_edge(&self.settings);
        let axis = layout::axis_for_edge(edge);
        let (cross_start, cross_end) = axis.cross_span(pill);
        let cross_center = (cross_start + cross_end) * 0.5;
        let base = self.size_profile().cell;
        let (_, icon_base_bottom, _) =
            app_icon_vertical_metrics(pill.1, pill.3 - pill.1, icon_size);
        let glyph_scale = if self.icon_bubble.is_some() {
            BUBBLE_GLYPH_SCALE
        } else {
            1.0
        };
        for (index, &rect) in rects.iter().enumerate().take(self.stack_visuals.len()) {
            let path = self.stack_visuals[index].path.as_str();
            let loaded = self.icon_surfaces.get(path);
            let has_icon = loaded.is_some();
            let surface_gen = loaded.map_or(0, |entry| entry.generation);
            let stack_icon_px =
                loaded.map_or(icon_cache::ICON_PX as f32, |entry| entry.surface_px as f32);
            if self.stack_visuals[index].bound_source != path
                || self.stack_visuals[index].bound_has_icon != has_icon
                || self.stack_visuals[index].bound_surface_gen != surface_gen
            {
                let path = path.to_owned();
                let label = self.stack_visuals[index].label.clone();
                // Only a real extracted icon may carry a halo; the native
                // folder fallback is pictorial and always binds bare.
                if !self.icon_surfaces.contains_key(&path) {
                    let _ = self.folder_fallback_surface();
                }
                let (mut surface, backdrop) = match self.icon_surfaces.get(&path) {
                    Some(entry) => (Some(entry.surface.clone()), entry.backdrop.clone()),
                    None => (self.folder_fallback_surf.clone(), None),
                };
                if surface.is_none() {
                    surface = self.fallback_surface_for(&label);
                }
                let visual = &mut self.stack_visuals[index];
                Self::bind_icon_group(
                    &visual.glyph,
                    &visual.backdrop,
                    surface.as_ref(),
                    backdrop.as_ref(),
                );
                visual.bound_source = path;
                visual.bound_has_icon = has_icon;
                visual.bound_surface_gen = surface_gen;
            }
            let pressed = self.pressed_stack == Some(index);
            let hovered = self.hovered_stack == Some(index);
            let fisheye_on = fisheye_enabled(&self.settings);
            let scale = self.stack_visuals[index].scale;
            let press_scale = self.stack_visuals[index].press_scale;
            let lift = if fisheye_on {
                self.slot_lift(scale, pill.1, pill_h)
            } else {
                0.0
            };
            let visual = &self.stack_visuals[index];
            let (rem_scale, rem_opacity) = self
                .edit
                .stack_removal_pose(&visual.path)
                .unwrap_or((1.0, 1.0));
            let (main_start, main_end) = axis.main_span(rect);
            let (main_start, main_end) = axis.phys_main_span(
                axis.main_span(pill),
                main_start + visual.slide_x,
                main_end + visual.slide_x,
            );
            let main_center = (main_start + main_end) * 0.5;
            let (bg_x, bg_y) = axis.point(main_center - base * 0.5, cross_center - base * 0.5);
            let box_x_px = (bg_x * dpi).round();
            let box_y_px = (bg_y * dpi).round();
            if rem_opacity < 1.0 {
                visual.bg.hide();
            } else if pressed && !fisheye_on {
                visual.bg.set_content(Some(&self.shell_bg_press));
                visual.bg.set_transform(1.0, 1.0, box_x_px, box_y_px);
            } else if hovered && !fisheye_on {
                visual.bg.set_content(Some(&self.shell_bg_hover));
                visual.bg.set_transform(1.0, 1.0, box_x_px, box_y_px);
            } else {
                visual.bg.hide();
            }
            let dim = icon_size * scale.max(1.0) * press_scale * rem_scale;
            let press_dip = (1.0 - press_scale) * 14.0;
            let lift_away = layout::bounce_direction(edge) * lift;
            let cross_icon_center = if axis == layout::DockAxis::Vertical {
                cross_center + lift_away - layout::bounce_direction(edge) * press_dip
            } else {
                icon_base_bottom - lift + press_dip - dim * 0.5
            };
            let main_icon_center = main_center;
            let (icon_x, icon_y) = axis.point(
                main_icon_center - dim * glyph_scale * 0.5,
                cross_icon_center - dim * glyph_scale * 0.5,
            );
            visual.icon.set_rect_and_opacity(
                dim * glyph_scale * dpi / stack_icon_px,
                dim * glyph_scale * dpi / stack_icon_px,
                icon_x * dpi,
                icon_y * dpi,
                rem_opacity,
            );
        }
        for visual in self.stack_visuals.iter().skip(rects.len()) {
            visual.bg.hide();
            visual.icon.hide();
        }
    }

    /// Draws the Recycle Bin like an app icon: same size and baseline, with the
    /// same magnification, lift, mouse-over and click effects.
    pub(crate) fn update_recycle_bin_visual(
        &mut self,
        cell: DipRect,
        pill: DipRect,
        pill_h: f32,
        now: Instant,
    ) {
        let dpi = self.dpi;
        let profile = self.size_profile();
        let animations = self.icon_animations;
        let click = slot_click_pose(
            &animations,
            self.bin_bounce_started,
            BounceKind::Launch,
            now,
        );
        let hover = self
            .hover_effects
            .iter()
            .find(|hover| hover.key == RECYCLE_BIN_EFFECT_KEY)
            .and_then(|hover| hover.pose(&animations.mouseover, now));
        let mut pose = [click, hover]
            .into_iter()
            .flatten()
            .fold(IconPose::REST, IconPose::combine);
        if let Some((rem_scale, rem_opacity)) = self.edit.recycle_bin_removal_pose() {
            pose.scale_x *= rem_scale;
            pose.scale_y *= rem_scale;
            pose.opacity *= rem_opacity;
        }

        let dim = profile.icon * self.bin_hover_scale * self.bin_press_scale;
        let (width, height) = (dim * pose.scale_x, dim * pose.scale_y);
        let edge = effective_edge(&self.settings);
        let axis = layout::axis_for_edge(edge);
        let small = layout::small_dock_factor(pill_h);
        let lift_away = bounce_direction(edge) * pose.lift * small;
        let shift = pose.shift * small;
        let (main_bounce, cross_bounce) = (shift, lift_away);
        let lift = self.icon_lift(
            self.bin_hover_scale,
            profile_max_scale_with_animations(&self.settings, &self.icon_animations),
            pill.1,
            pill_h,
        );
        let press_dip = (1.0 - self.bin_press_scale) * 14.0;
        let (x, y) = if axis == layout::DockAxis::Vertical {
            let (main_start, main_end) = axis.main_span(cell);
            let (cross_start, cross_end) = axis.cross_span(pill);
            let main_center = (main_start + main_end) * 0.5 + main_bounce;
            let cross_center = (cross_start + cross_end) * 0.5
                + cross_bounce
                + lift * layout::small_dock_factor(pill_h)
                - bounce_direction(edge) * (press_dip + dim * pose.sink);
            axis.point(main_center - width * 0.5, cross_center - height * 0.5)
        } else {
            let (_, icon_base_bottom, _) = app_icon_vertical_metrics(pill.1, pill_h, profile.icon);
            let main_start = axis.phys_x_from_width(axis.main_span(pill), cell.0, profile.cell);
            (
                main_start + (profile.cell - width) * 0.5 + main_bounce,
                icon_base_bottom - lift + cross_bounce + press_dip + dim * pose.sink - height,
            )
        };

        if pose.opacity < 1.0 || self.bin_fading {
            self.bin_node.set_opacity(pose.opacity);
            self.bin_fading = pose.opacity < 1.0;
        }
        // In an icon bubble the artwork shrinks to sit inside it, as app icons do.
        let center_px = ((x + width * 0.5) * dpi, (y + height * 0.5) * dpi);
        let glyph_scale = if let Some(bubble) = &self.icon_bubble {
            let bubble_scale = (width / profile.icon).max(0.01);
            let drawn =
                (icon_container_size_dips_with(self.size_profile()) * dpi).ceil() * bubble_scale;
            self.bin_bg.set_content(Some(bubble));
            self.bin_bg.set_rect_and_opacity(
                bubble_scale,
                bubble_scale,
                center_px.0 - drawn * 0.5,
                center_px.1 - drawn * 0.5,
                pose.opacity,
            );
            BUBBLE_GLYPH_SCALE
        } else {
            // No icon bubble: reveal the same luminous glass pill the system
            // shell buttons (Start / Search / Task View) show on hover/press.
            // The pill stays at the cell's resting centre while the glyph lifts.
            let hover_t = ((self.bin_hover_scale - 1.0) / 0.07).clamp(0.0, 1.0);
            let (surface, bg_s) = if self.pressed_bin {
                (Some(&self.shell_bg_press), 0.94_f32)
            } else if self.hovered_bin || hover_t > 0.04 {
                let bg_s = if self.hovered_bin && hover_t <= 0.04 {
                    1.0
                } else {
                    0.86 + 0.14 * hover_t
                };
                (Some(&self.shell_bg_hover), bg_s)
            } else {
                (None, 1.0)
            };
            if let Some(surface) = surface {
                let (cell_main_start, cell_main_end) = axis.main_span(cell);
                let (cell_main_start, cell_main_end) =
                    axis.phys_main_span(axis.main_span(pill), cell_main_start, cell_main_end);
                let (cell_cross_start, cell_cross_end) = axis.cross_span(cell);
                let centre = axis.point(
                    (cell_main_start + cell_main_end) * 0.5,
                    (cell_cross_start + cell_cross_end) * 0.5,
                );
                let shell_px = (profile.cell * dpi).ceil();
                self.bin_bg.set_content(Some(surface));
                self.bin_bg.set_rect_and_opacity(
                    bg_s,
                    bg_s,
                    centre.0 * dpi - shell_px * bg_s * 0.5,
                    centre.1 * dpi - shell_px * bg_s * 0.5,
                    pose.opacity,
                );
            } else {
                self.bin_bg.hide();
            }
            1.0
        };
        let surf_px = self.active_bin_surf_px().max(1.0);
        self.bin_node.set_rotated_transform(
            width * glyph_scale * dpi / surf_px,
            height * glyph_scale * dpi / surf_px,
            (x + width * (1.0 - glyph_scale) * 0.5) * dpi,
            (y + height * (1.0 - glyph_scale) * 0.5) * dpi,
            pose.angle_degrees,
            center_px,
        );
    }

    /// `"{label} ({count})"` tooltip for a folder stack. Reads ONLY from the
    /// in-memory `FolderSnapshotCache` and triggers an async background scan if
    /// stale or missing (zero synchronous `read_dir` on hover).
    pub(crate) fn stack_tooltip_text(&mut self, index: usize) -> Option<String> {
        let now = Instant::now();
        let (path, label) = {
            let visual = self.stack_visuals.get(index)?;
            (visual.path.clone(), visual.label.clone())
        };
        let cached = self.folder_snapshots.get(&path);
        let count = cached.and_then(|snap| snap.total_count);
        let stale_or_missing = cached.is_none_or(|snap| !snap.is_fresh(now));
        if stale_or_missing {
            self.refresh_folder_snapshot_async(&path);
        }
        Some(layout::stack_tooltip(&label, count))
    }
}
