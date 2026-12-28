#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
use crate::dock::visual::{ThemeFrameAction, theme_frame_action};
use crate::dock::*;
use windows_sys::Win32::Foundation::POINT;

impl DockState {
    pub(crate) fn step_animations(&mut self, now: Instant) -> (bool, Option<sync::FrameGeometry>) {
        // Only channels that feed the measured frame invalidate layout.
        // Compositor property animations (press / hover / indicator / glass)
        // are deduplicated by `VisualNode` and must not evict the hit-test
        // cache. Hit testing already remeasures while a frame is in flight, so
        // the settle transition below covers the final snapped values with a
        // single invalidation instead of one per tick.
        let was_moving = self.last_frame.is_some();
        let mut layout_moving = false;
        let edit_moving = self.step_edit_mode(now);
        if edit_moving {
            layout_moving = true;
        }
        let animations = self.icon_animations;
        let press_scale = press_scale_for(animations.press_depth);
        // With animations disabled there must be no spring/fisheye/bounce math on
        // the VSync path, and no exiting slots waiting for a close animation that
        // will never be ticked. Snap EVERY animated channel to target in one pass.
        if !self.animations_effective() {
            // Motion off: a pending theme transition cannot present frames.
            // Abort it and repaint the target once so no surface keeps the old
            // snapshot, then record the generation so no frame keeps waking.
            let theme = self.theme_status();
            if theme.transition_exists || self.theme_painted_generation != Some(theme.generation) {
                design::theme::ThemeManager::finish_theme_transition();
                self.rebuild_theme_surfaces();
                self.theme_painted_generation = Some(theme.generation);
            }
            // Applies the last pointer move; every drag channel jumps.
            self.step_drag_physics(0.0, now);
            let previous_count = self.slots.len();
            if self.content_order_drag.is_none() {
                self.slots.retain(|slot| !slot.is_exiting());
            }
            if self.slots.len() != previous_count {
                self.rebuild_visual_tree();
                self.sync_window_bounds();
                self.update_hovered_index_from_mouse();
                self.sync_preview_hover();
                self.request_missing_icons();
            }
            let active_drag = self.drag.filter(|d| d.active);
            let merge_target = active_drag.and_then(|d| d.merge_target);
            for (idx, slot) in self.slots.iter_mut().enumerate() {
                let running = !slot.windows.is_empty();
                slot.open_started = None;
                if !slot.is_exiting() {
                    slot.close_started = None;
                }
                slot.scale = if merge_target == Some(idx) {
                    MERGE_TARGET_SCALE
                } else {
                    1.0
                };
                slot.scale_velocity = 0.0;
                slot.slide_x = 0.0;
                slot.slide_vel_x = 0.0;
                let dragging_this = active_drag.is_some_and(|d| d.idx == idx);
                slot.press_scale = if self.pressed_idx == Some(idx) && !dragging_this {
                    press_scale
                } else {
                    1.0
                };
                slot.press_vel = 0.0;
                slot.bounce_started = None;
                slot.attention_started = None;
                slot.indicator_presence = if running { 1.0 } else { 0.0 };
                slot.indicator_presence_vel = 0.0;
                slot.indicator_active = if running && (slot.is_foreground || slot.attention_lit()) {
                    1.0
                } else {
                    0.0
                };
                slot.indicator_active_vel = 0.0;
            }
            let mut awake_snapped = Vec::new();
            for (idx, widget) in self.widget_visuals.iter_mut().enumerate() {
                widget.slide_x = 0.0;
                widget.slide_vel_x = 0.0;
                if let Some(anim) = widget.awake_anim.take() {
                    widget.width_dips = anim.target_width;
                    widget.last_key.clear();
                    awake_snapped.push(idx);
                }
                if let Some(anim) = widget.power_mode_anim.take() {
                    widget.width_dips = anim.target_width;
                    widget.last_key.clear();
                    awake_snapped.push(idx);
                }
            }
            if !awake_snapped.is_empty() {
                for idx in awake_snapped {
                    self.paint_dock_widget_chip(idx);
                }
                self.sync_window_bounds();
            }
            self.edit.tray_slide = 0.0;
            self.edit.tray_velocity = 0.0;
            self.hover_effects.clear();
            self.shell_scales = [1.0; ShellButton::ALL.len()];
            self.shell_velocities = [0.0; ShellButton::ALL.len()];
            for kind in ShellButton::ALL {
                let i = kind.index();
                self.shell_press_scales[i] = if self.pressed_shell == Some(kind) {
                    0.86
                } else {
                    1.0
                };
                self.shell_press_vels[i] = 0.0;
            }
            for (idx, sv) in self.stack_visuals.iter_mut().enumerate() {
                sv.scale = 1.0;
                sv.scale_velocity = 0.0;
                sv.slide_x = 0.0;
                sv.slide_vel_x = 0.0;
                sv.press_scale = if self.pressed_stack == Some(idx) {
                    0.86
                } else {
                    1.0
                };
                sv.press_vel = 0.0;
            }
            self.tray_hover_scale = if self.hovered_tray { 1.08 } else { 1.0 };
            self.tray_hover_vel = 0.0;
            self.tray_press_scale = if self.pressed_tray { 0.86 } else { 1.0 };
            self.tray_press_vel = 0.0;
            self.bin_hover_scale = 1.0;
            self.bin_hover_vel = 0.0;
            self.bin_press_scale = if self.pressed_bin { press_scale } else { 1.0 };
            self.bin_press_vel = 0.0;
            self.bin_bounce_started = None;
            for (idx, pin) in self.tray_pin_visuals.iter_mut().enumerate() {
                pin.hover_scale = if self.hovered_tray_pin == Some(idx) {
                    1.08
                } else {
                    1.0
                };
                pin.hover_vel = 0.0;
                let pressed = self
                    .active_tray_pins
                    .get(idx)
                    .is_some_and(|p| self.pressed_tray_pin.as_deref() == Some(p.as_str()));
                pin.press_scale = if pressed { 0.86 } else { 1.0 };
                pin.press_vel = 0.0;
            }
            // Motion off (reduced motion): the slide jumps to its target and
            // any native flight plus its settle timer are dropped.
            self.snap_hide_slide();
            self.glass_light.snap();
            // Reflow and indicator slide end on the computed layout.
            self.snap_reflow();
            self.badge_motion.snap();
            self.sync_window_input_and_visibility();
            self.scroll_offset = self
                .scroll_target
                .clamp(0.0, self.live_scroll_metrics().max_scroll);
            self.dock_frame_due = false;
            self.last_frame = None;
            // The snap above may have moved every animated cell.
            self.invalidate_layout();
            return (false, None);
        }
        if self.drag.is_none() && self.stack_drag.is_none() && self.widget_drag.is_none() {
            let previous_count = self.slots.len();
            self.slots.retain(|slot| !slot.exit_finished(now));
            if self.slots.len() != previous_count {
                // App indices shift: a landing ghost could hide the wrong slot.
                self.landing = None;
                self.rebuild_visual_tree();
                self.sync_window_bounds();
                self.update_hovered_index_from_mouse();
                self.sync_preview_hover();
                self.request_missing_icons();
            }
        }
        let dt = self
            .last_frame
            .map_or(1.0 / 60.0, |prev| now.duration_since(prev).as_secs_f32())
            .clamp(0.001, 0.05);
        self.last_frame = Some(now);

        // Continuous inertial scrolling matching reference DockScrollViewer (`tau = 0.045s`).
        let scroll_k = 1.0 - (-dt / 0.045).exp();
        // Stationary drag must NOT keep `moving = true` when no transition is running.
        // The pointer of an item drag is applied here, once per frame, before
        // the slide springs its reorder retargets step.
        let (drag_moving, mut prepared) = self.step_drag_physics(dt, now);
        let mut moving = drag_moving || edit_moving;
        if drag_moving {
            layout_moving = true;
        }

        let scroll_before = self.scroll_offset;
        let max_scroll = prepared
            .get_or_insert_with(|| self.prepare_frame(now, None))
            .scroll
            .max_scroll;
        self.scroll_target = self.scroll_target.clamp(0.0, max_scroll);
        if self.scroll_pan.is_none() {
            let sdiff = self.scroll_target - self.scroll_offset;
            if sdiff.abs() > 0.3 {
                self.scroll_offset = (self.scroll_offset + sdiff * scroll_k).clamp(0.0, max_scroll);
                moving = true;
                layout_moving = true;
            } else if (self.scroll_offset - self.scroll_target).abs() > 0.0 {
                self.scroll_offset = self.scroll_target;
                layout_moving = true;
            }
        } else {
            self.scroll_offset = self.scroll_offset.clamp(0.0, max_scroll);
        }

        // Asymmetric auto-hide (brisk Fluid reveal, soft Gentle tuck). A
        // native flight plays on the compositor and must never be stepped
        // here; the stepped fallback (glass host active) advances once per
        // frame.
        if !self.hide_native && self.hide_motion.step(dt) {
            moving = true;
        }
        // The glass hover light follows the pointer with its own stepped
        // springs; it only moves while the light is enabled and unsettled.
        if self.glass_light_available() && self.glass_light.step(dt) {
            moving = true;
        }
        let ordering = self.content_order_drag.is_some();
        self.sync_window_input_and_visibility();

        // Hiding the native window can cancel the active drag and its preview.
        if ordering && self.content_order_drag.is_none() {
            prepared = None;
        }

        let mut growth = prepared.and_then(|frame| frame.growth);
        // Hit testing precedes the springs. Reuse the exact cells for drawing
        // unless this tick subsequently changes their geometry.
        if self.scroll_offset != scroll_before || self.reflow_in_motion() {
            prepared = None;
        }
        let reflow_moving = self.step_reflow(now, dt);
        moving |= reflow_moving;
        layout_moving |= reflow_moving;

        // Fisheye targets come from the *resting* layout (frozen per hover
        // session) and the budget is computed once per frame: O(N), and the
        // arch cannot feed back into its own targets.
        let active_drag = self.drag.filter(|d| d.active);
        let merge_target = active_drag.and_then(|d| d.merge_target);
        let mut hover = std::mem::take(&mut self.frame_scratch.hover);
        self.fisheye_targets(now, &mut hover, &mut growth);
        let (scale_targets, stack_targets) = (&hover.apps, &hover.stacks);
        // Crisp critically damped tracking while hovering, softer decay on exit.
        let (stiffness, damping) =
            layout::fisheye_spring_params(self.hover_mouse_x.is_some() || merge_target.is_some());
        // Magnification speed scales time: stiffness by its square keeps the
        // spring critically damped. Shell buttons keep the stock motion.
        let speed = animations.magnify_speed as f32 / 100.0;
        let (icon_stiffness, icon_damping) = (stiffness * speed * speed, damping * speed);
        let max_scale = profile_max_scale_with_animations(&self.settings, &self.icon_animations)
            .min(self.session_max_scale)
            .max(MERGE_TARGET_SCALE);
        for (idx, slot) in self.slots.iter_mut().enumerate() {
            if slot.exit_finished(now) {
                continue;
            }
            if let Some(started) = slot.open_started {
                if open_progress(Some(started), slot.open_duration, now) < 1.0 {
                    moving = true;
                    layout_moving = true;
                } else {
                    slot.open_started = None;
                }
            }
            if slot.close_started.is_some() {
                if close_progress(slot.close_started, slot.close_duration, now) < 1.0 {
                    moving = true;
                    layout_moving = true;
                } else {
                    slot.close_started = None;
                }
            }
            let pres_target = if !slot.windows.is_empty() && !slot.is_exiting() {
                1.0
            } else {
                0.0
            };
            let act_target = if (slot.is_foreground || slot.attention_lit())
                && !slot.windows.is_empty()
                && !slot.is_exiting()
            {
                1.0
            } else {
                0.0
            };
            if step_scalar_spring(
                &mut slot.indicator_presence,
                &mut slot.indicator_presence_vel,
                pres_target,
                dt,
                SPRING_INDICATOR_PRESENCE,
            ) {
                moving = true;
            }
            if step_scalar_spring(
                &mut slot.indicator_active,
                &mut slot.indicator_active_vel,
                act_target,
                dt,
                SPRING_INDICATOR_ACTIVE,
            ) {
                moving = true;
            }

            if slot.is_exiting() {
                continue;
            }

            let target = if merge_target == Some(idx) {
                MERGE_TARGET_SCALE
            } else {
                scale_targets.get(idx).copied().unwrap_or(1.0)
            };
            let (scale, velocity, settled) = layout::step_spring_with(
                slot.scale,
                target,
                slot.scale_velocity,
                dt,
                max_scale,
                icon_stiffness,
                icon_damping,
            );
            if slot.scale != scale && growth != Some(0.0) {
                prepared = None;
            }
            slot.scale = scale;
            slot.scale_velocity = velocity;
            if !settled {
                moving = true;
                layout_moving = true;
            }

            // Reorder & seamless drag-landing slide spring (`SPRING_SLIDE`).
            if step_scalar_spring(
                &mut slot.slide_x,
                &mut slot.slide_vel_x,
                0.0,
                dt,
                SPRING_SLIDE,
            ) {
                moving = true;
                layout_moving = true;
            }

            // Tactile press-down squish + springy release.
            let dragging_this = active_drag.is_some_and(|d| d.idx == idx);
            let press_target = if self.pressed_idx == Some(idx) && !dragging_this {
                press_scale
            } else {
                1.0
            };
            let press_params = if press_target < 0.99 {
                SPRING_PRESS_DOWN
            } else {
                SPRING_PRESS_RELEASE
            };
            if step_scalar_spring(
                &mut slot.press_scale,
                &mut slot.press_vel,
                press_target,
                dt,
                press_params,
            ) {
                moving = true;
            }

            if slot.bounce_started.is_some() {
                if slot_click_pose(&animations, slot.bounce_started, slot.bounce_kind, now)
                    .is_some()
                {
                    moving = true;
                } else {
                    slot.bounce_started = None;
                }
            }

            if slot.attention_started.is_some() {
                if slot_attention_pose(&animations, slot.attention_started, now).is_some() {
                    moving = true;
                } else {
                    // The effect is over (0 FPS idle) but the amber highlight stays.
                    slot.attention_started = None;
                }
            }
        }

        // System shell buttons (Start / Search / Task View / Notification Center) deliberately opt out of app-icon
        // fisheye magnification. Instead, direct hover/press drives a crisp in-place spring
        // (gentle centered lift + luminous glass pill reveal) with zero neighbor spillover.
        let shell_targets = ShellButton::ALL.map(|kind| {
            if self.pressed_shell == Some(kind) {
                0.92
            } else if self.hovered_shell == Some(kind) {
                1.07
            } else {
                1.0
            }
        });
        moving |= step_shell_spring(
            &mut self.shell_scales,
            &mut self.shell_velocities,
            shell_targets,
            dt,
            1.10,
            stiffness * 1.15,
            damping * 1.1,
        );
        for kind in ShellButton::ALL {
            let i = kind.index();
            let press_target = if self.pressed_shell == Some(kind) {
                0.86
            } else {
                1.0
            };
            let press_params = if press_target < 0.99 {
                SPRING_PRESS_DOWN
            } else {
                SPRING_PRESS_RELEASE
            };
            if step_scalar_spring(
                &mut self.shell_press_scales[i],
                &mut self.shell_press_vels[i],
                press_target,
                dt,
                press_params,
            ) {
                moving = true;
            }
        }

        // Folder stacks share the exact same fisheye magnification wave, peak budget,
        // and critically damped spring as app icons, plus a tactile press spring.
        if !self.stack_visuals.is_empty() {
            let hover_x = if active_drag.is_some()
                || self.stack_drag.is_some_and(|d| d.active)
                || self.widget_drag.is_some_and(|d| d.active)
            {
                None
            } else {
                self.stack_hover_x.or(self.hover_mouse_x)
            };
            let (stack_k, stack_c) = layout::fisheye_spring_params(hover_x.is_some());
            for (idx, sv) in self.stack_visuals.iter_mut().enumerate() {
                let target = stack_targets.get(idx).copied().unwrap_or(1.0);
                let (scale, velocity, settled) = layout::step_spring_with(
                    sv.scale,
                    target,
                    sv.scale_velocity,
                    dt,
                    max_scale.max(1.0),
                    stack_k * speed * speed,
                    stack_c * speed,
                );
                if sv.scale != scale && growth != Some(0.0) {
                    prepared = None;
                }
                sv.scale = scale;
                sv.scale_velocity = velocity;
                moving |= !settled;
                if !settled {
                    layout_moving = true;
                }
                let press_target = if self.pressed_stack == Some(idx) {
                    0.86
                } else {
                    1.0
                };
                let press_params = if press_target < 0.99 {
                    SPRING_PRESS_DOWN
                } else {
                    SPRING_PRESS_RELEASE
                };
                moving |= step_scalar_spring(
                    &mut sv.press_scale,
                    &mut sv.press_vel,
                    press_target,
                    dt,
                    press_params,
                );
            }
        }

        // Trailing button subtle hover & press springs (`tray_node`, `bin_node`, `tray_pin_visuals`).
        let tray_ht = if self.hovered_tray { 1.08 } else { 1.0 };
        moving |= step_scalar_spring(
            &mut self.tray_hover_scale,
            &mut self.tray_hover_vel,
            tray_ht,
            dt,
            SPRING_TRAILING_HOVER,
        );
        let tray_pt = if self.pressed_tray { 0.86 } else { 1.0 };
        moving |= step_scalar_spring(
            &mut self.tray_press_scale,
            &mut self.tray_press_vel,
            tray_pt,
            dt,
            if tray_pt < 0.99 {
                SPRING_PRESS_DOWN
            } else {
                SPRING_PRESS_RELEASE
            },
        );
        // The Recycle Bin is a trailing shell button: it gets the same gentle
        // in-place lift as Start/Search/Task View (1.07, stock shell motion:
        // no magnify-speed scaling), not app-icon fisheye magnification.
        let bin_ht = bin_hover_target(self.hovered_bin);
        let (bin_scale, bin_velocity, bin_settled) = layout::step_spring_with(
            self.bin_hover_scale,
            bin_ht,
            self.bin_hover_vel,
            dt,
            1.10,
            stiffness * 1.15,
            damping * 1.1,
        );
        self.bin_hover_scale = bin_scale;
        self.bin_hover_vel = bin_velocity;
        moving |= !bin_settled;
        if self.bin_bounce_started.is_some() {
            if slot_click_pose(
                &animations,
                self.bin_bounce_started,
                BounceKind::Launch,
                now,
            )
            .is_some()
            {
                moving = true;
            } else {
                self.bin_bounce_started = None;
            }
        }
        let bin_pt = if self.pressed_bin {
            press_scale_for(animations.press_depth)
        } else {
            1.0
        };
        moving |= step_scalar_spring(
            &mut self.bin_press_scale,
            &mut self.bin_press_vel,
            bin_pt,
            dt,
            if bin_pt < 0.99 {
                SPRING_PRESS_DOWN
            } else {
                SPRING_PRESS_RELEASE
            },
        );
        for (idx, pin) in self.tray_pin_visuals.iter_mut().enumerate() {
            let ht = if self.hovered_tray_pin == Some(idx) {
                1.08
            } else {
                1.0
            };
            moving |= step_scalar_spring(
                &mut pin.hover_scale,
                &mut pin.hover_vel,
                ht,
                dt,
                SPRING_TRAILING_HOVER,
            );
            let pressed = self
                .active_tray_pins
                .get(idx)
                .is_some_and(|p| self.pressed_tray_pin.as_deref() == Some(p.as_str()));
            let pt = if pressed { 0.86 } else { 1.0 };
            moving |= step_scalar_spring(
                &mut pin.press_scale,
                &mut pin.press_vel,
                pt,
                dt,
                if pt < 0.99 {
                    SPRING_PRESS_DOWN
                } else {
                    SPRING_PRESS_RELEASE
                },
            );
        }

        for stack in &mut self.stack_visuals {
            if step_scalar_spring(
                &mut stack.slide_x,
                &mut stack.slide_vel_x,
                0.0,
                dt,
                SPRING_SLIDE,
            ) {
                moving = true;
                layout_moving = true;
            }
        }
        let awake_motion = self.awake_motion_enabled();
        let power_mode_motion = self.power_mode_motion_enabled();
        let wireless_motion = self.animations_effective() && self.widget_anim_gate_open();
        let mut awake_repaint = Vec::new();
        let mut awake_settled = false;
        let mut chip_width_changed = false;
        for (idx, widget) in self.widget_visuals.iter_mut().enumerate() {
            let width_before = widget.width_dips;
            if (widget.slide_x != 0.0 || widget.slide_vel_x != 0.0)
                && step_scalar_spring(
                    &mut widget.slide_x,
                    &mut widget.slide_vel_x,
                    0.0,
                    dt,
                    SPRING_SLIDE,
                )
            {
                moving = true;
                layout_moving = true;
            }
            if let Some(mut anim) = widget.awake_anim.take() {
                if !awake_motion {
                    widget.width_dips = anim.target_width;
                    widget.last_key.clear();
                    awake_repaint.push(idx);
                    awake_settled = true;
                    layout_moving = true;
                } else if anim.step(&mut widget.width_dips, dt) {
                    widget.awake_anim = Some(anim);
                    awake_repaint.push(idx);
                    moving = true;
                    layout_moving = true;
                } else {
                    widget.width_dips = anim.target_width;
                    widget.last_key.clear();
                    awake_repaint.push(idx);
                    awake_settled = true;
                    layout_moving = true;
                }
            }
            if let Some(mut anim) = widget.power_mode_anim.take() {
                if !power_mode_motion {
                    widget.width_dips = anim.target_width;
                    widget.last_key.clear();
                    awake_repaint.push(idx);
                    awake_settled = true;
                } else if anim.step(&mut widget.width_dips, dt) {
                    widget.power_mode_anim = Some(anim);
                    awake_repaint.push(idx);
                    moving = true;
                } else {
                    widget.width_dips = anim.target_width;
                    widget.last_key.clear();
                    awake_repaint.push(idx);
                    awake_settled = true;
                }
            }
            if let Some(mut anim) = widget.wireless_anim.take() {
                if !wireless_motion {
                    widget.last_key.clear();
                    awake_repaint.push(idx);
                } else if anim.step(dt) {
                    widget.wireless_anim = Some(anim);
                    widget.last_key.clear();
                    awake_repaint.push(idx);
                    moving = true;
                } else {
                    widget.last_key.clear();
                    awake_repaint.push(idx);
                }
            }
            chip_width_changed |= widget.width_dips != width_before;
        }
        if chip_width_changed {
            // The frame and its growth limit were measured with the old chip
            // width. Measure again, or the pill trails its content by a frame
            // and rests on the width before the last step.
            prepared = None;
            growth = None;
            layout_moving = true;
        }
        for idx in awake_repaint {
            self.paint_dock_widget_chip(idx);
        }
        if awake_settled {
            self.sync_window_bounds();
        }
        if (self.edit.tray_slide != 0.0 || self.edit.tray_velocity != 0.0)
            && step_scalar_spring(
                &mut self.edit.tray_slide,
                &mut self.edit.tray_velocity,
                0.0,
                dt,
                SPRING_SLIDE,
            )
        {
            moving = true;
            layout_moving = true;
        }
        moving |= self.has_pending_hover_effect(now);
        moving |= self.badge_motion.step(now);
        if dcomp::flip_clock_anim_active(now) {
            for index in 0..self.widget_visuals.len() {
                if crate::widgets::registry::canonical_widget_id(
                    self.widget_visuals[index].id.as_str(),
                ) == "worldclock"
                {
                    self.widget_visuals[index].last_key.clear();
                    self.paint_dock_widget_chip(index);
                    moving = true;
                }
            }
        }

        // Keep resting geometry until both apps and folders have settled.
        let arch_active = self.slots.iter().any(|s| (s.scale - 1.0).abs() > 0.004)
            || self
                .stack_visuals
                .iter()
                .any(|s| (s.scale - 1.0).abs() > 0.004);
        if self.hover_mouse_x.is_none() && !arch_active {
            // The arch has fully decayed: end the hover session.
            self.hover_rest_sm = None;
        }

        if layout_moving || (was_moving && !moving) {
            // Cells moved, or the last animated frame just settled: evict the
            // cached hit-test frame exactly once.
            self.invalidate_layout();
        }
        if !moving {
            self.last_frame = None;
        }
        // Theme transitions ease the shared design snapshot. This dock paints
        // interpolated surfaces while the transition runs, then does exactly one
        // final rebuild at progress 1.0 (deferred until it is visible again if
        // its animation gate was closed). The global transition is never cleared
        // from one dock's gate: it expires by time and other docks keep theirs.
        // The rebuild cost is bounded to the transition window and only paid on
        // theme changes; it has not been measured.
        let theme = self.theme_status();
        match theme_frame_action(
            theme.transition_active,
            self.widget_anim_gate_open(),
            self.theme_painted_generation,
            theme.generation,
        ) {
            ThemeFrameAction::Repaint => {
                self.repaint_theme_surfaces();
                moving = true;
            }
            ThemeFrameAction::Rebuild => {
                self.rebuild_theme_surfaces();
                self.theme_painted_generation = Some(theme.generation);
            }
            ThemeFrameAction::None => {}
        }
        self.frame_scratch.hover = hover;
        // Scale and scroll can change the live cells, but the growth limit
        // depends only on the resting strip measured at this tick's timestamp.
        if prepared.is_none() && growth.is_some() {
            prepared = Some(self.prepare_frame(now, growth));
        }
        (moving, prepared)
    }

    pub(crate) fn begin_content_order_drag(&mut self, source: layout::ContentItem, pointer_x: f32) {
        let now = Instant::now();
        let sm = self.rest_scroll_metrics();
        let (_, top, _, height) = self.rest_pill_geometry_at(now);
        let cells: Vec<_> = self
            .content_cells(&sm, top, height, now, true)
            .into_iter()
            .filter(|cell| cell.item != layout::ContentItem::Start)
            // The tray is a separate, explicitly draggable group. Moving a
            // widget across it must not reorder or animate the background-apps
            // button as a side effect.
            .filter(|cell| layout::can_reorder_content_item(source, cell.item))
            .filter(|cell| !matches!(cell.item, layout::ContentItem::App(index) if self.slots[index].is_exiting()))
            .collect();
        let Some(from) = cells.iter().position(|cell| cell.item == source) else {
            return;
        };
        let visible = cells.iter().map(|cell| cell.token.clone()).collect();
        let spans = cells
            .iter()
            .map(|cell| {
                let (start, end) = cell.axis.main_span(cell.rect);
                (start, (end - start).max(1.0))
            })
            .collect();
        self.scroll_target = self.scroll_offset;
        self.arm_edit_hold(source);
        // Carry an interrupted landing into the next lift instead of
        // briefly resetting the same icon or widget to its resting size.
        let landing = self.landing_pose(source);
        self.landing = None;
        let shown_center = cells[from].center() + self.content_item_slide_x(source);
        let mut physics = DragPhysics::new(shown_center);
        if let Some(pose) = landing {
            physics.resume_lift(pose);
        }
        self.content_order_drag = Some(ContentOrderDrag {
            source,
            pointer_x,
            scroll_offset: self.scroll_offset,
            cells,
            visible,
            spans,
            from,
            target: from,
            preview: None,
            physics,
            centers: Vec::new(),
        });
    }

    pub(crate) fn live_content_cells(&self) -> Vec<layout::ContentCell> {
        let now = Instant::now();
        let (left, top, width, height) = self.live_pill_geometry_at(now);
        let sm =
            self.scroll_metrics_for_pill_at((left, top, left + width, top + height), now, false);
        self.content_cells(&sm, top, height, now, false)
    }

    pub(crate) fn movable_content_cells(&self) -> Vec<layout::ContentCell> {
        self.live_content_cells()
            .into_iter()
            .filter(|cell| match cell.item {
                layout::ContentItem::Start => false,
                layout::ContentItem::App(index) => !self.slots[index].is_exiting(),
                _ => true,
            })
            .collect()
    }

    pub(crate) fn content_item_slide_x(&self, item: layout::ContentItem) -> f32 {
        match item {
            layout::ContentItem::App(index) => {
                self.slots.get(index).map_or(0.0, |slot| slot.slide_x)
            }
            layout::ContentItem::Stack(index) => self
                .stack_visuals
                .get(index)
                .map_or(0.0, |stack| stack.slide_x),
            layout::ContentItem::Widget(index) => self
                .widget_visuals
                .get(index)
                .map_or(0.0, |widget| widget.slide_x),
            layout::ContentItem::Tray => self.edit.tray_slide,
            layout::ContentItem::Start => 0.0,
        }
    }

    pub(crate) fn content_slide_mut(
        &mut self,
        item: layout::ContentItem,
    ) -> Option<(&mut f32, &mut f32)> {
        match item {
            layout::ContentItem::App(index) => self
                .slots
                .get_mut(index)
                .map(|slot| (&mut slot.slide_x, &mut slot.slide_vel_x)),
            layout::ContentItem::Stack(index) => self
                .stack_visuals
                .get_mut(index)
                .map(|stack| (&mut stack.slide_x, &mut stack.slide_vel_x)),
            layout::ContentItem::Widget(index) => self
                .widget_visuals
                .get_mut(index)
                .map(|widget| (&mut widget.slide_x, &mut widget.slide_vel_x)),
            layout::ContentItem::Tray => {
                Some((&mut self.edit.tray_slide, &mut self.edit.tray_velocity))
            }
            layout::ContentItem::Start => None,
        }
    }

    fn slide_content_item(&mut self, item: layout::ContentItem, delta: f32) {
        if let Some((offset, _)) = self.content_slide_mut(item) {
            *offset += delta;
        }
    }

    pub(crate) fn update_content_order_drag(&mut self, pointer_x: f32) {
        self.apply_drag_target(Instant::now(), Some(pointer_x));
    }

    fn reorder_in_frame(
        &mut self,
        pointer_x: f32,
        frame: &sync::FrameGeometry,
        scratch: &mut FrameScratch,
    ) {
        self.disarm_edit_hold();
        let Some(drag) = self.content_order_drag.as_ref() else {
            return;
        };
        let center = drag.cells[drag.from].center()
            + (pointer_x - drag.pointer_x)
            + (self.scroll_offset - drag.scroll_offset);
        let target = drag_reorder_target_centers(
            &drag.spans,
            center,
            drag.from,
            drag.target,
            REORDER_HYSTERESIS_RATIO,
        );
        if target == drag.target {
            return;
        }
        let source = drag.source;
        let insertion = target + usize::from(target > drag.from);
        let moved = &drag.visible[drag.from];
        let preview = if source == layout::ContentItem::Tray {
            layout::move_content_token(
                &self.settings.dock_item_order,
                &drag.visible,
                moved,
                insertion,
            )
        } else {
            layout::move_content_token_before_trailing_tray(
                &self.settings.dock_item_order,
                &drag.visible,
                moved,
                insertion,
            )
        };
        let animate = self.animations_effective();
        let mut centers = self
            .content_order_drag
            .as_mut()
            .map(|drag| std::mem::take(&mut drag.centers))
            .unwrap_or_default();
        if animate {
            centers.clear();
            centers.extend(
                scratch
                    .placed_cells
                    .iter()
                    .map(|cell| (cell.item, cell.center())),
            );
        }
        if let Some(drag) = self.content_order_drag.as_mut() {
            drag.target = target;
            drag.preview = Some(preview);
        }
        if animate {
            // FLIP: each neighbour keeps its displayed place and velocity, and
            // the slide spring carries it on to its new cell.
            // Only the permutation changed. Keep the same widths, timestamp and viewport.
            self.place_frame_cells(frame, &scratch.widths, &mut scratch.placed_cells);
            for next in &scratch.placed_cells {
                if next.item != source
                    && let Some(&(_, previous)) =
                        centers.iter().find(|(item, _)| *item == next.item)
                {
                    self.slide_content_item(next.item, previous - next.center());
                }
            }
        }
        if let Some(drag) = self.content_order_drag.as_mut() {
            drag.centers = centers;
        }
        self.ensure_animation();
    }

    pub(crate) fn finish_content_order_drag(&mut self) {
        let Some(drag) = self.content_order_drag.take() else {
            return;
        };
        if let Some(order) = drag.preview {
            if let (layout::ContentItem::App(from), layout::ContentItem::App(to)) =
                (drag.source, drag.cells[drag.target].item)
            {
                self.reorder_group_members(from, to);
            }
            if self.edit.active() {
                edit_mode::save_widget_order(&mut self.settings, &order);
            }
            self.settings.dock_item_order = order;
            self.persist_pin_order();
        }
        self.hover_rest_sm = None;
        // The dragged item already owns the displayed position: it lands from
        // there into its new cell.
        self.land_content_item(drag.source, drag.physics);
        self.sync_edit_reserve();
        self.ensure_animation();
    }

    pub(crate) fn cancel_content_order_drag(&mut self) {
        self.end_app_drag_ghost();
        // With motion on, every item glides from its previewed place back to
        // its original cell instead of snapping there.
        let flip = self.animations_effective()
            && self
                .content_order_drag
                .as_ref()
                .is_some_and(|drag| drag.preview.is_some());
        let before = if flip {
            self.live_content_cells()
        } else {
            Vec::new()
        };
        if let Some(drag) = self.content_order_drag.take() {
            self.hover_rest_sm = None;
            if flip {
                for next in self.live_content_cells() {
                    if next.item != drag.source
                        && let Some(previous) =
                            before.iter().find(|previous| previous.item == next.item)
                    {
                        self.slide_content_item(next.item, previous.center() - next.center());
                    }
                }
            } else if drag.preview.is_some() {
                self.edit.tray_slide = 0.0;
                self.edit.tray_velocity = 0.0;
                for slot in &mut self.slots {
                    slot.slide_x = 0.0;
                    slot.slide_vel_x = 0.0;
                }
                for stack in &mut self.stack_visuals {
                    stack.slide_x = 0.0;
                    stack.slide_vel_x = 0.0;
                }
                for widget in &mut self.widget_visuals {
                    widget.slide_x = 0.0;
                    widget.slide_vel_x = 0.0;
                }
            }
            if drag.physics.raised() {
                self.land_content_item(drag.source, drag.physics);
            }
            if flip || self.landing.is_some() {
                self.ensure_animation();
            }
        }
        self.sync_edit_reserve();
    }

    pub(crate) fn update_drag(&mut self, mx: f32, cross: f32) {
        self.track_drag_pointer(mx, cross);
        if self.drag.is_some_and(|drag| drag.active) {
            self.apply_drag_target(Instant::now(), None);
        }
    }

    /// Records the pointer of an app drag and activates it past the threshold.
    /// Its reorder and merge targets follow on the next frame.
    pub(crate) fn track_drag_pointer(&mut self, mx: f32, cross: f32) {
        let Some(mut drag) = self.drag else {
            return;
        };
        drag.current_x = mx;
        let distance = if self.edit.active() {
            (mx - drag.start_x).abs()
        } else {
            (mx - drag.start_x).hypot(cross - drag.start_cross)
        };
        if !drag.active && distance >= DRAG_THRESHOLD_PX {
            drag.active = true;
            self.hover_mouse_x = None;
            self.hovered_idx = None;
            self.hovered_shell = None;
            self.hovered_stack = None;
            self.stack_hover_x = None;
            // No 450 ms bring-to-front gesture here: this path only runs for
            // internal icon drags (the dock has no OLE drop target for real
            // external file drags), and clipboard CF_HDROP presence is sticky
            // state from earlier copies, it must never activate an app
            // mid-reorder. (H2)
        }
        self.drag = Some(drag);
    }

    pub(crate) fn update_app_drag_ghost(&mut self, point: POINT) {
        let Some(mut drag) = self.drag.filter(|d| d.active) else {
            return;
        };
        let external =
            crate::dock::widget_drag_ghost::track_app(self.hwnd, point, &self.dcomp, || {
                self.app_ghost_frame(drag.idx, drag.grab_offset_x)
            });
        if external != drag.ghost_external {
            drag.ghost_external = external;
            if drag.merge_candidate.is_some() {
                // SAFETY: the merge timer belongs to this source dock.
                unsafe { KillTimer(self.hwnd as HWND, TIMER_DRAG_MERGE) };
            }
            drag.merge_candidate = None;
            drag.merge_target = None;
            if !external && let Some(order) = self.content_order_drag.as_mut() {
                // Adopt the pointer on re-entry, never spring across two screens.
                order
                    .physics
                    .track(drag.current_x - drag.grab_offset_x, false);
            }
            self.drag = Some(drag);
        }
    }

    pub(crate) fn end_app_drag_ghost(&self) {
        crate::dock::widget_drag_ghost::end_app(self.hwnd);
    }

    /// A direct reorder supplies a pointer. An app drag first checks the merge zone.
    pub(crate) fn apply_drag_target(
        &mut self,
        now: Instant,
        reorder: Option<f32>,
    ) -> sync::FrameGeometry {
        let mut scratch = std::mem::take(&mut self.frame_scratch);
        let frame = self.frame_geometry(now, &mut scratch);
        if let Some(pointer) = reorder {
            self.reorder_in_frame(pointer, &frame, &mut scratch);
        } else {
            self.sync_app_drag_target(&frame, &mut scratch);
        }
        self.frame_scratch = scratch;
        frame
    }

    fn sync_app_drag_target(&mut self, frame: &sync::FrameGeometry, scratch: &mut FrameScratch) {
        let Some(mut drag) = self.drag else {
            return;
        };
        if drag.active && !drag.ghost_external && !self.slots.is_empty() {
            let mx = drag.current_x;
            let center_x = mx - drag.grab_offset_x;
            let spans = &mut scratch.merge_spans;
            spans.resize(self.slots.len(), (0.0, 0.0));
            for cell in &scratch.placed_cells {
                if let layout::ContentItem::App(index) = cell.item {
                    let (main_start, main_end) = cell.axis.main_span(cell.rect);
                    spans[index] = (
                        main_start + self.slots[index].slide_x,
                        main_end - main_start,
                    );
                }
            }
            // Center 40% of another app slot enters the merge-to-group hold zone;
            // left/right 30% zones perform normal reorder.
            if let Some(cand) = drag_merge_zone_target(spans, drag.idx, center_x) {
                if drag.merge_candidate != Some(cand) {
                    drag.merge_candidate = Some(cand);
                    drag.merge_target = None;
                    unsafe {
                        SetTimer(
                            self.hwnd as HWND,
                            TIMER_DRAG_MERGE,
                            DRAG_MERGE_HOLD_MS,
                            None,
                        );
                    }
                }
            } else {
                if drag.merge_candidate.is_some() || drag.merge_target.is_some() {
                    drag.merge_candidate = None;
                    drag.merge_target = None;
                    unsafe {
                        let _ = KillTimer(self.hwnd as HWND, TIMER_DRAG_MERGE);
                    }
                }
                self.reorder_in_frame(mx, frame, scratch);
            }
        }
        self.drag = Some(drag);
    }

    /// Creates a new `DockAppGroup` (or appends to an existing group containing
    /// the target app) when an icon is dropped onto the center 40% merge zone
    /// of another app icon (pinned or merely running).
    pub(crate) fn merge_slots_into_app_group(
        &mut self,
        dragged_idx: usize,
        target_idx: usize,
    ) -> Option<String> {
        if dragged_idx == target_idx {
            return None;
        }
        let (Some(dragged), Some(target)) = (
            self.slots.get(dragged_idx).cloned(),
            self.slots.get(target_idx).cloned(),
        ) else {
            return None;
        };
        if dragged.launch_path.trim().is_empty()
            || target.launch_path.trim().is_empty()
            || dragged.is_exiting()
            || target.is_exiting()
        {
            return None;
        }
        let dragged_path = dragged.launch_path.clone();
        let target_path = target.launch_path.clone();
        let previous_groups = self.settings.app_groups.clone();

        if let Some(group) = self.settings.app_groups.iter_mut().find(|g| {
            g.executable_paths
                .iter()
                .any(|p| group_member_matches_slot(p, &target, &self.pins, &self.running_windows))
        }) {
            if !group
                .executable_paths
                .iter()
                .any(|p| group_member_matches_slot(p, &dragged, &self.pins, &self.running_windows))
            {
                group.executable_paths.push(dragged_path);
            }
        } else if let Some(group) = self.settings.app_groups.iter_mut().find(|g| {
            g.executable_paths
                .iter()
                .any(|p| group_member_matches_slot(p, &dragged, &self.pins, &self.running_windows))
        }) {
            if !group
                .executable_paths
                .iter()
                .any(|p| group_member_matches_slot(p, &target, &self.pins, &self.running_windows))
            {
                group.executable_paths.push(target_path);
            }
        } else {
            let name = match (target.label.trim(), dragged.label.trim()) {
                ("", "") => loc::t(
                    loc::Key::AppGroupDefaultName
                        .args(&[&(self.settings.app_groups.len() + 1).to_string()]),
                ),
                (a, "") => a.to_owned(),
                ("", b) => b.to_owned(),
                (a, b) => format!("{a} + {b}"),
            };
            let id = opentaskbar_core::settings::unique_group_id(&self.settings, &name);
            self.settings
                .app_groups
                .push(opentaskbar_core::settings::DockAppGroup {
                    id,
                    name,
                    executable_paths: vec![target_path, dragged_path],
                });
        }
        let Some(group_id) = self
            .settings
            .app_groups
            .iter()
            .find(|group| {
                group.executable_paths.iter().any(|path| {
                    group_member_matches_slot(path, &dragged, &self.pins, &self.running_windows)
                }) && group.executable_paths.iter().any(|path| {
                    group_member_matches_slot(path, &target, &self.pins, &self.running_windows)
                })
            })
            .map(|group| group.id.clone())
        else {
            self.settings.app_groups = previous_groups;
            return None;
        };
        if let Err(error) = self.save_settings_change(&settings::settings_path()) {
            self.settings.app_groups = previous_groups;
            opentaskbar_core::log::error(format!("Could not save app group: {error}"));
            return None;
        }
        self.reload_settings_live();
        if self.reload_msg != 0 {
            unsafe { PostMessageW(HWND_BROADCAST, self.reload_msg, self.hwnd, 0) };
        }
        Some(group_id)
    }

    /// Keeps a group's persisted member order in sync when a drag reorders two
    /// slots that belong to the same app group (`MainWindow.Groups`).
    pub(crate) fn reorder_group_members(&mut self, from_idx: usize, to_idx: usize) {
        let Some((from_path, to_path)) = self
            .slots
            .get(from_idx)
            .zip(self.slots.get(to_idx))
            .map(|(a, b)| (a.launch_path.clone(), b.launch_path.clone()))
        else {
            return;
        };
        let Some(group_id) = self
            .settings
            .app_groups
            .iter()
            .find(|group| {
                group
                    .executable_paths
                    .iter()
                    .any(|path| path.eq_ignore_ascii_case(&from_path))
            })
            .map(|group| group.id.clone())
        else {
            return;
        };
        let Some(group) = self
            .settings
            .app_groups
            .iter_mut()
            .find(|group| group.id == group_id)
        else {
            return;
        };
        if !group
            .executable_paths
            .iter()
            .any(|path| path.eq_ignore_ascii_case(&to_path))
        {
            return;
        }
        let from = group
            .executable_paths
            .iter()
            .position(|path| path.eq_ignore_ascii_case(&from_path));
        let to = group
            .executable_paths
            .iter()
            .position(|path| path.eq_ignore_ascii_case(&to_path));
        if let (Some(from), Some(to)) = (from, to) {
            group.executable_paths = group_reorder(&group.executable_paths, from, to);
        }
    }

    pub(crate) fn persist_pin_order(&mut self) {
        let cells = self.live_content_cells();
        let order: Vec<String> = cells
            .iter()
            .filter_map(|cell| {
                if let layout::ContentItem::App(index) = cell.item {
                    self.slots
                        .get(index)
                        .filter(|slot| slot.pinned)
                        .map(|slot| slot.launch_path.clone())
                } else {
                    None
                }
            })
            .collect();
        let previous_order = self.settings.pin_order.clone();
        self.settings.pin_order = Some(order);
        if let Err(error) = self.save_settings_change(&settings::settings_path()) {
            self.settings.pin_order = previous_order;
            opentaskbar_core::log::error(format!("Could not save dock settings: {error}"));
        } else if self.reload_msg != 0 {
            // SAFETY: PostMessageW queues the existing settings-reload notification.
            unsafe { PostMessageW(HWND_BROADCAST, self.reload_msg, self.hwnd, 0) };
        }
    }

    pub(crate) fn finish_drag(&mut self) -> bool {
        let Some(drag) = self.drag else {
            return false;
        };
        self.end_app_drag_ghost();
        unsafe {
            let _ = KillTimer(self.hwnd as HWND, TIMER_DRAG_MERGE);
        }
        if drag.active && !self.edit.active() && self.move_dragged_window_to_dock(drag.idx) {
            self.drag = None;
            self.cancel_content_order_drag();
            return true;
        }
        if drag.ghost_external {
            // Neither a destination dock nor a local reorder. Restore the
            // original order without persisting an edge slot or a stale merge.
            self.drag = None;
            self.cancel_content_order_drag();
            return true;
        }
        if drag.active {
            if let Some(target_idx) = drag.merge_target {
                self.drag = None;
                self.cancel_content_order_drag();
                let _ = self.merge_slots_into_app_group(drag.idx, target_idx);
                return true;
            }
            // A short pass through a merge zone is still an ordinary reorder.
            self.update_content_order_drag(drag.current_x);
            self.drag = None;
            // The ghost stays up and lowers onto the slot (see `Landing`).
            self.finish_content_order_drag();
            return true;
        }
        self.drag = None;
        self.cancel_content_order_drag();
        false
    }

    pub(crate) fn fallback_surface_for(&mut self, label: &str) -> Option<IDCompositionSurface> {
        let ch = label
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string();
        const MAX_FALLBACK_SURFACES: usize = 64;
        // Theme-aware tile: the cached surface is only valid for the theme
        // generation it was painted with, and bounded in size against arbitrary labels.
        let generation = design::theme::ThemeManager::generation();
        if let Some((cached_generation, existing)) = self.fallback_surfaces.get(&ch)
            && *cached_generation == generation
        {
            return Some(existing.clone());
        }
        if self.fallback_surfaces.len() >= MAX_FALLBACK_SURFACES
            || self
                .fallback_surfaces
                .values()
                .next()
                .is_some_and(|(cached_generation, _)| *cached_generation != generation)
        {
            self.fallback_surfaces.clear();
        }
        let created = self
            .dcomp
            .create_fallback_tile_surface(
                &ch,
                icon_cache::ICON_PX,
                &design::active_palette(self.is_dark),
            )
            .ok()?;
        self.fallback_surfaces
            .insert(ch, (generation, created.clone()));
        Some(created)
    }
}
